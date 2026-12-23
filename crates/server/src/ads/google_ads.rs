//! Google Ads as the [`AdPlatform`], through the Google Ads API's REST
//! interface. Access belongs to the Google Cloud project of the OAuth
//! client, so requests carry no developer token.

use reqwest::{RequestBuilder, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use time::Date;
use time::macros::format_description;
use url::Url;

use super::{
    AdConnectionFuture, AdPlatform, AdPlatformError, ConnectedAdAccount, DailyCost,
    DailyCostsFuture,
};
use crate::channels::connections::{ConnectionError, ConnectionStart};
use crate::channels::google_consent::{ConsentEndpoints, GoogleConsent};
use crate::channels::grant::{GrantKey, OAuthClient, RefreshError};
use crate::money::Currency;

const SCOPES: &[&str] = &["https://www.googleapis.com/auth/adwords"];

/// Names the manager account a client account is reached through.
const LOGIN_CUSTOMER_HEADER: &str = "login-customer-id";

/// Where Google's OAuth and the Google Ads API live; other places only in
/// tests.
#[derive(Debug, Clone)]
pub struct GoogleAdsEndpoints {
    pub consent: ConsentEndpoints,
    /// With the API's version, ending in a slash.
    pub api: Url,
}

impl GoogleAdsEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn google() -> Self {
        Self {
            consent: ConsentEndpoints::google(),
            api: Url::parse("https://googleads.googleapis.com/v26/").expect("a constant URL"),
        }
    }
}

pub struct GoogleAds {
    http: reqwest::Client,
    api: Url,
    consent: GoogleConsent,
}

/// How an account is reached: the sealed refresh token, and the manager
/// account the member's access goes through, if any. Kept as
/// `<manager>:<sealed>`, with an empty manager for direct access.
struct Access<'a> {
    manager: Option<&'a str>,
    sealed: &'a str,
}

impl<'a> Access<'a> {
    fn to_grant(&self) -> String {
        format!("{}:{}", self.manager.unwrap_or_default(), self.sealed)
    }

    fn from_grant(grant: &'a str) -> Self {
        let (manager, sealed) = grant
            .split_once(':')
            .expect("every grant of an ad account was made by to_grant");
        Self {
            manager: Some(manager).filter(|manager| !manager.is_empty()),
            sealed,
        }
    }
}

/// Why a request to the API gave nothing.
#[derive(Debug, thiserror::Error)]
enum ApiError {
    /// The API refused, with the error codes of its answer.
    #[error("Google Ads answered {status} ({}): {body}", codes.join(", "))]
    Refused {
        status: StatusCode,
        codes: Vec<String>,
        body: String,
    },
    #[error("{0}")]
    Failed(String),
}

impl ApiError {
    fn has_code(&self, wanted: &str) -> bool {
        matches!(self, Self::Refused { codes, .. } if codes.iter().any(|code| code == wanted))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessibleCustomers {
    #[serde(default)]
    resource_names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchPage<T> {
    #[serde(default = "Vec::new")]
    results: Vec<T>,
    #[serde(default)]
    next_page_token: String,
}

/// An account, as `customer` and `customer_client` describe it. Fields at
/// their default are left out of the API's JSON.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Customer {
    id: String,
    #[serde(default)]
    descriptive_name: String,
    currency_code: String,
    #[serde(default)]
    manager: bool,
}

#[derive(Deserialize)]
struct CustomerRow {
    customer: Customer,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientRow {
    customer_client: Customer,
}

#[derive(Deserialize)]
struct CostRow {
    campaign: Campaign,
    segments: Segments,
    metrics: Metrics,
}

#[derive(Deserialize)]
struct Campaign {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Segments {
    date: String,
}

/// The API writes 64-bit numbers as JSON strings.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    cost_micros: String,
}

impl GoogleAds {
    /// `http` should carry a request timeout and follow no redirects.
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: GoogleAdsEndpoints,
        client: OAuthClient,
        key: GrantKey,
    ) -> Self {
        Self {
            consent: GoogleConsent::new(http.clone(), endpoints.consent, client, key, SCOPES),
            http,
            api: endpoints.api,
        }
    }

    /// Every row of a query about `customer`, read through `manager` when
    /// access goes through one.
    async fn search<T: DeserializeOwned>(
        &self,
        token: &str,
        customer: &str,
        manager: Option<&str>,
        query: &str,
    ) -> Result<Vec<T>, ApiError> {
        let url = self
            .api
            .join(&format!("customers/{customer}/googleAds:search"))
            .map_err(|error| ApiError::Failed(format!("account id {customer}: {error}")))?;
        let mut rows = Vec::new();
        let mut page_token = String::new();
        loop {
            let mut body = json!({ "query": query });
            if !page_token.is_empty() {
                body["pageToken"] = Value::String(page_token);
            }
            let mut request = self.http.post(url.clone()).bearer_auth(token).json(&body);
            if let Some(manager) = manager {
                request = request.header(LOGIN_CUSTOMER_HEADER, manager);
            }
            let page: SearchPage<T> = answer(request).await?;
            rows.extend(page.results);
            if page.next_page_token.is_empty() {
                return Ok(rows);
            }
            page_token = page.next_page_token;
        }
    }

    /// The accounts with spend the member's access reaches: those it opens
    /// directly, and the clients of the manager accounts among them. An
    /// account reached both ways is kept as reached directly.
    async fn reachable(
        &self,
        token: &str,
        sealed: &str,
    ) -> Result<Vec<ConnectedAdAccount>, ConnectionError> {
        let failed = |error: ApiError| ConnectionError(error.to_string());
        // Without the dot, `customers:` would be read as a URL's scheme.
        let url = self
            .api
            .join("./customers:listAccessibleCustomers")
            .expect("a constant path");
        let accessible: AccessibleCustomers = answer(self.http.get(url).bearer_auth(token))
            .await
            .map_err(failed)?;
        let mut found: Vec<ConnectedAdAccount> = Vec::new();
        let mut managers: Vec<String> = Vec::new();
        for resource in &accessible.resource_names {
            let id = resource.strip_prefix("customers/").ok_or_else(|| {
                ConnectionError(format!("{resource} is not the name of an account"))
            })?;
            let rows: Vec<CustomerRow> = match self
                .search(
                    token,
                    id,
                    None,
                    "SELECT customer.id, customer.descriptive_name, customer.currency_code, \
                     customer.manager FROM customer",
                )
                .await
            {
                // The list names cancelled accounts too.
                Err(error) if error.has_code("CUSTOMER_NOT_ENABLED") => continue,
                answered => answered.map_err(failed)?,
            };
            for CustomerRow { customer } in rows {
                if customer.manager {
                    managers.push(customer.id);
                } else {
                    found.push(connected(customer, None, sealed)?);
                }
            }
        }
        for manager in &managers {
            let clients: Vec<ClientRow> = self
                .search(
                    token,
                    manager,
                    Some(manager),
                    "SELECT customer_client.id, customer_client.descriptive_name, \
                     customer_client.currency_code, customer_client.manager \
                     FROM customer_client WHERE customer_client.status = 'ENABLED'",
                )
                .await
                .map_err(failed)?;
            for ClientRow { customer_client } in clients {
                let known = found
                    .iter()
                    .any(|account| account.external_id == customer_client.id);
                if !customer_client.manager && !known {
                    found.push(connected(customer_client, Some(manager), sealed)?);
                }
            }
        }
        if found.is_empty() {
            return Err(ConnectionError(
                "the Google account reaches no active Google Ads account".to_owned(),
            ));
        }
        Ok(found)
    }

    async fn costs(
        &self,
        external_id: &str,
        grant: &str,
        from: Date,
        until: Date,
    ) -> Result<Vec<DailyCost>, AdPlatformError> {
        let access = Access::from_grant(grant);
        let token =
            self.consent
                .tokens(access.sealed)
                .token()
                .await
                .map_err(|error| match error {
                    RefreshError::Revoked => AdPlatformError::Revoked,
                    RefreshError::Failed(reason) => AdPlatformError::Failed(reason),
                })?;
        // Dates are written year first, as the query language reads them.
        let query = format!(
            "SELECT campaign.id, campaign.name, segments.date, metrics.cost_micros \
             FROM campaign WHERE segments.date BETWEEN '{from}' AND '{until}'"
        );
        let rows: Vec<CostRow> = self
            .search(&token, external_id, access.manager, &query)
            .await
            .map_err(|error| {
                if error.has_code("OAUTH_TOKEN_REVOKED") {
                    AdPlatformError::Revoked
                } else {
                    AdPlatformError::Failed(error.to_string())
                }
            })?;
        rows.into_iter().map(daily_cost).collect()
    }
}

fn connected(
    customer: Customer,
    manager: Option<&str>,
    sealed: &str,
) -> Result<ConnectedAdAccount, ConnectionError> {
    let currency = Currency::parse(&customer.currency_code).map_err(|error| {
        ConnectionError(format!(
            "account {} is billed in {:?}: {error}",
            customer.id, customer.currency_code
        ))
    })?;
    // An account may have no name.
    let name = if customer.descriptive_name.trim().is_empty() {
        format!("Account {}", customer.id)
    } else {
        customer.descriptive_name
    };
    Ok(ConnectedAdAccount {
        external_id: customer.id,
        name,
        currency,
        grant: Access { manager, sealed }.to_grant(),
    })
}

fn daily_cost(row: CostRow) -> Result<DailyCost, AdPlatformError> {
    let unreadable = |what: &str, value: &str| {
        AdPlatformError::Failed(format!("{what} {value:?} is unreadable"))
    };
    Ok(DailyCost {
        day: Date::parse(
            &row.segments.date,
            format_description!("[year]-[month]-[day]"),
        )
        .map_err(|_| unreadable("the date", &row.segments.date))?,
        cost_micros: row
            .metrics
            .cost_micros
            .parse()
            .map_err(|_| unreadable("the cost", &row.metrics.cost_micros))?,
        campaign_id: row.campaign.id,
        campaign_name: row.campaign.name,
    })
}

async fn answer<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ApiError> {
    let response = request
        .send()
        .await
        .map_err(|error| ApiError::Failed(format!("Google Ads was not reached: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(ApiError::Refused {
            status,
            codes: error_codes(&body),
            body,
        });
    }
    response
        .json()
        .await
        .map_err(|error| ApiError::Failed(format!("Google Ads' answer is unreadable: {error}")))
}

/// The error codes in a refusal, such as `CUSTOMER_NOT_ENABLED`. Google's
/// documentation shows the status object without the `error` envelope other
/// Google APIs put it in, so both are read.
fn error_codes(body: &str) -> Vec<String> {
    let Ok(body) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let status = body.get("error").unwrap_or(&body);
    let list = |value: &Value, key: &str| -> Vec<Value> {
        value[key].as_array().cloned().unwrap_or_default()
    };
    list(status, "details")
        .iter()
        .flat_map(|detail| list(detail, "errors"))
        .filter_map(|error| error["errorCode"].as_object().cloned())
        .flat_map(|code| code.into_iter().map(|(_, value)| value))
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

impl AdPlatform for GoogleAds {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Ok(self.consent.start())
    }

    fn finish_connection(&self, code: String, secret: String) -> AdConnectionFuture<'_> {
        Box::pin(async move {
            let granted = self.consent.finish(&code, &secret).await?;
            self.reachable(&granted.access_token, &granted.grant).await
        })
    }

    fn daily_costs<'a>(
        &'a self,
        external_id: &'a str,
        grant: &'a str,
        from: Date,
        until: Date,
    ) -> DailyCostsFuture<'a> {
        Box::pin(self.costs(external_id, grant, from, until))
    }
}
