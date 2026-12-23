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
    AdCampaign, AdCampaignsFuture, AdConnectionFuture, AdPlatform, AdPlatformError, BudgetChange,
    BudgetChangeError, BudgetChangeFuture, ConnectedAdAccount, DailyCost, DailyCostsFuture,
    PlatformBudget,
};
use crate::channels::connections::{ConnectionError, ConnectionStart};
use crate::channels::google_consent::{ConsentEndpoints, GoogleConsent};
use crate::channels::grant::{GrantKey, OAuthClient, RefreshError};
use crate::money::Currency;

const SCOPES: &[&str] = &["https://www.googleapis.com/auth/adwords"];

/// Names the manager account a client account is reached through.
const LOGIN_CUSTOMER_HEADER: &str = "login-customer-id";

/// The refusals only connecting the account again can end: the member's
/// grant, Google account or permission for the account is gone.
const LOST_ACCESS: &[&str] = &[
    "authenticationError.OAUTH_TOKEN_REVOKED",
    "authenticationError.GOOGLE_ACCOUNT_DELETED",
    "authorizationError.USER_PERMISSION_DENIED",
];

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
    /// The request never reached the API.
    #[error("Google Ads was not reached: {0}")]
    NotSent(String),
    /// The API may have received the request, but gave no readable answer.
    #[error("{0}")]
    Failed(String),
}

impl ApiError {
    /// The error codes of a refusal; none when there was no answer.
    fn codes(&self) -> &[String] {
        match self {
            Self::Refused { codes, .. } => codes,
            Self::NotSent(_) | Self::Failed(_) => &[],
        }
    }

    /// Whether the member or the project may not read this account, which
    /// says nothing about the others.
    fn is_about_the_account(&self) -> bool {
        self.codes()
            .iter()
            .any(|code| code.starts_with("authorizationError."))
    }

    fn is_lost_access(&self) -> bool {
        self.codes()
            .iter()
            .any(|code| LOST_ACCESS.contains(&code.as_str()))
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
/// their default may be left out of the API's JSON.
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
    #[serde(default)]
    metrics: Metrics,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CampaignRow {
    campaign: NamedCampaign,
    campaign_budget: CampaignBudget,
}

/// The parts of a budget [`BUDGET_FIELDS`] asks for. Fields at their
/// default may be left out.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CampaignBudget {
    resource_name: String,
    /// Set for a daily budget.
    #[serde(default = "zero")]
    amount_micros: String,
    #[serde(default)]
    explicitly_shared: bool,
    period: String,
}

const CAMPAIGN_FIELDS: &str =
    "campaign.id, campaign.name, campaign.status, campaign.primary_status";

const BUDGET_FIELDS: &str = "campaign_budget.resource_name, campaign_budget.amount_micros, \
                             campaign_budget.explicitly_shared, campaign_budget.period";

fn zero() -> String {
    "0".to_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NamedCampaign {
    id: String,
    name: String,
    /// What a member set it to.
    status: String,
    /// Why it does or does not serve ads now.
    primary_status: String,
}

impl NamedCampaign {
    /// A campaign stays enabled before it starts and after it ends.
    fn is_running(&self) -> bool {
        self.status == "ENABLED" && !matches!(self.primary_status.as_str(), "PENDING" | "ENDED")
    }
}

#[derive(Deserialize)]
struct Campaign {
    id: String,
}

#[derive(Deserialize)]
struct Segments {
    date: String,
}

/// The API writes 64-bit numbers as JSON strings, and may leave out zero.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Metrics {
    cost_micros: String,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            cost_micros: zero(),
        }
    }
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
    /// account reached both ways is kept as reached directly. An account
    /// the API refuses to read is left out: the list names cancelled ones
    /// too, and a project may be limited to test accounts.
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
        let mut refusals: Vec<String> = Vec::new();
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
                Err(error) if error.is_about_the_account() => {
                    tracing::warn!(account = id, %error, "an ad account could not be read");
                    refusals.push(format!("{id}: {}", error.codes().join(", ")));
                    continue;
                }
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
            let clients: Vec<ClientRow> = match self
                .search(
                    token,
                    manager,
                    Some(manager),
                    "SELECT customer_client.id, customer_client.descriptive_name, \
                     customer_client.currency_code, customer_client.manager \
                     FROM customer_client WHERE customer_client.status = 'ENABLED'",
                )
                .await
            {
                Err(error) if error.is_about_the_account() => {
                    tracing::warn!(account = manager, %error, "a manager's clients could not be read");
                    refusals.push(format!("{manager}: {}", error.codes().join(", ")));
                    continue;
                }
                answered => answered.map_err(failed)?,
            };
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
            return Err(ConnectionError(format!(
                "the Google account reaches no Google Ads account that can be read; refused: [{}]",
                refusals.join("; ")
            )));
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
        // Dates are written year first, as the query language reads them.
        let query = format!(
            "SELECT campaign.id, segments.date, metrics.cost_micros \
             FROM campaign WHERE segments.date BETWEEN '{from}' AND '{until}'"
        );
        let rows: Vec<CostRow> = self.read(external_id, grant, &query).await?;
        rows.into_iter().map(daily_cost).collect()
    }

    /// Reads the ad campaign's budget as it is now, and changes it if it is
    /// the one the change was proposed from.
    async fn change_budget(
        &self,
        external_id: &str,
        grant: &str,
        change: BudgetChange<'_>,
    ) -> Result<(), BudgetChangeError> {
        // Nothing has been asked for yet, so a failure here changed nothing.
        let not_read = |error| match error {
            AdPlatformError::Revoked => BudgetChangeError::Revoked,
            AdPlatformError::Failed(reason) => BudgetChangeError::Refused(reason),
        };
        let query = format!(
            "SELECT {CAMPAIGN_FIELDS}, {BUDGET_FIELDS} \
             FROM campaign WHERE campaign.id = {} AND campaign.status != 'REMOVED'",
            change.campaign_id
        );
        let rows: Vec<CampaignRow> = self
            .read(external_id, grant, &query)
            .await
            .map_err(not_read)?;
        let Some(CampaignRow {
            campaign_budget: budget,
            ..
        }) = rows.into_iter().next()
        else {
            return Err(BudgetChangeError::Refused(
                "the ad campaign no longer exists".to_owned(),
            ));
        };
        let PlatformBudget::Daily { micros } = platform_budget(&budget).map_err(not_read)? else {
            return Err(BudgetChangeError::Refused(
                "the ad campaign has no daily budget of its own any more".to_owned(),
            ));
        };
        let now_minor = change.currency.minor_from_micros(micros);
        if now_minor == change.to_minor {
            return Ok(());
        }
        if now_minor != change.from_minor {
            return Err(BudgetChangeError::Outdated);
        }
        let access = Access::from_grant(grant);
        let token = self.token(&access).await.map_err(not_read)?;
        let url = self
            .api
            .join(&format!("customers/{external_id}/campaignBudgets:mutate"))
            .map_err(|error| BudgetChangeError::Refused(error.to_string()))?;
        let mut request = self.http.post(url).bearer_auth(token).json(&json!({
            "operations": [{
                "updateMask": "amount_micros",
                "update": {
                    "resourceName": budget.resource_name,
                    "amountMicros": change.currency.micros_from_minor(change.to_minor).to_string()
                }
            }]
        }));
        if let Some(manager) = access.manager {
            request = request.header(LOGIN_CUSTOMER_HEADER, manager);
        }
        match answer::<Value>(request).await {
            Ok(_) => Ok(()),
            Err(error) if error.is_lost_access() => Err(BudgetChangeError::Revoked),
            Err(error @ ApiError::NotSent(_)) => Err(BudgetChangeError::Refused(error.to_string())),
            Err(error @ ApiError::Refused { status, .. }) if !status.is_server_error() => {
                Err(BudgetChangeError::Refused(error.to_string()))
            }
            Err(error) => Err(BudgetChangeError::Unconfirmed(error.to_string())),
        }
    }

    async fn token(&self, access: &Access<'_>) -> Result<String, AdPlatformError> {
        self.consent
            .tokens(access.sealed)
            .token()
            .await
            .map_err(|error| match error {
                RefreshError::Revoked => AdPlatformError::Revoked,
                RefreshError::Failed(reason) => AdPlatformError::Failed(reason),
            })
    }

    /// Every row of a query about a connected account.
    async fn read<T: DeserializeOwned>(
        &self,
        external_id: &str,
        grant: &str,
        query: &str,
    ) -> Result<Vec<T>, AdPlatformError> {
        let access = Access::from_grant(grant);
        let token = self.token(&access).await?;
        self.search(&token, external_id, access.manager, query)
            .await
            .map_err(|error| {
                if error.is_lost_access() {
                    AdPlatformError::Revoked
                } else {
                    AdPlatformError::Failed(error.to_string())
                }
            })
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

fn unreadable(what: &str, value: &str) -> AdPlatformError {
    AdPlatformError::Failed(format!("{what} {value:?} is unreadable"))
}

/// A budget marked as shared can be given to other ad campaigns at any
/// time, so it counts as shared also while only one uses it.
fn platform_budget(budget: &CampaignBudget) -> Result<PlatformBudget, AdPlatformError> {
    Ok(if budget.explicitly_shared {
        PlatformBudget::Shared
    } else if budget.period == "DAILY" {
        PlatformBudget::Daily {
            micros: budget
                .amount_micros
                .parse()
                .map_err(|_| unreadable("the budget", &budget.amount_micros))?,
        }
    } else {
        PlatformBudget::Total
    })
}

fn daily_cost(row: CostRow) -> Result<DailyCost, AdPlatformError> {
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
    })
}

async fn answer<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ApiError> {
    let response = request.send().await.map_err(|error| {
        if error.is_connect() || error.is_builder() {
            ApiError::NotSent(error.to_string())
        } else {
            ApiError::Failed(format!("Google Ads did not answer: {error}"))
        }
    })?;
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

/// The error codes in a refusal, each after its kind, such as
/// `authorizationError.CUSTOMER_NOT_ENABLED`. Google's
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
        .flatten()
        .filter_map(|(kind, code)| code.as_str().map(|code| format!("{kind}.{code}")))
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

    fn campaigns<'a>(&'a self, external_id: &'a str, grant: &'a str) -> AdCampaignsFuture<'a> {
        Box::pin(async move {
            let rows: Vec<CampaignRow> = self
                .read(
                    external_id,
                    grant,
                    &format!(
                        "SELECT {CAMPAIGN_FIELDS}, {BUDGET_FIELDS} \
                         FROM campaign WHERE campaign.status != 'REMOVED'"
                    ),
                )
                .await?;
            rows.into_iter()
                .map(|row| {
                    Ok(AdCampaign {
                        running: row.campaign.is_running(),
                        campaign_id: row.campaign.id,
                        name: row.campaign.name,
                        budget: platform_budget(&row.campaign_budget)?,
                    })
                })
                .collect()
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

    fn change_daily_budget<'a>(
        &'a self,
        external_id: &'a str,
        grant: &'a str,
        change: BudgetChange<'a>,
    ) -> BudgetChangeFuture<'a> {
        Box::pin(self.change_budget(external_id, grant, change))
    }
}
