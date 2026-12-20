//! The stream directory on Twitch's Helix API, asked as the application
//! (an app access token from the client credentials), not as a member.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Mutex;

use super::{DirectoryError, DirectoryFuture, StreamDirectory, TwitchCategory};
use crate::channels::helix::TwitchEndpoints;

/// How many categories one search returns.
const SEARCH_RESULTS: &str = "20";

/// How long before Twitch's expiry an app token is replaced.
const TOKEN_MARGIN: Duration = Duration::from_mins(5);

pub struct HelixDirectory {
    http: reqwest::Client,
    endpoints: TwitchEndpoints,
    client_id: String,
    client_secret: String,
    token: Mutex<Option<AppToken>>,
}

struct AppToken {
    value: String,
    renew_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Categories {
    data: Vec<TwitchCategory>,
}

fn failed(what: &str, error: &reqwest::Error) -> DirectoryError {
    DirectoryError::Failed(format!("{what}: {error}"))
}

impl HelixDirectory {
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: TwitchEndpoints,
        client_id: String,
        client_secret: String,
    ) -> Self {
        Self {
            http,
            endpoints,
            client_id,
            client_secret,
            token: Mutex::new(None),
        }
    }

    /// The app token, asked for anew when there is none or it nears expiry.
    async fn token(&self) -> Result<String, DirectoryError> {
        let mut token = self.token.lock().await;
        if let Some(current) = token.as_ref()
            && Instant::now() < current.renew_at
        {
            return Ok(current.value.clone());
        }
        let granted: TokenResponse = self
            .http
            .post(TwitchEndpoints::join(&self.endpoints.id, "oauth2/token"))
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("grant_type", "client_credentials"),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed("Twitch refused the application's credentials", &error))?
            .json()
            .await
            .map_err(|error| failed("Twitch's token was not readable", &error))?;
        let lifetime = Duration::from_secs(granted.expires_in).saturating_sub(TOKEN_MARGIN);
        *token = Some(AppToken {
            value: granted.access_token.clone(),
            renew_at: Instant::now() + lifetime,
        });
        Ok(granted.access_token)
    }

    async fn forget_token(&self) {
        *self.token.lock().await = None;
    }

    /// GETs a Helix path with the app token, asking for a new token once
    /// when Twitch no longer accepts the one held.
    async fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, DirectoryError> {
        let url = TwitchEndpoints::join(&self.endpoints.api, path);
        for attempt in 0..2 {
            let response = self
                .http
                .get(url.clone())
                .query(query)
                .bearer_auth(self.token().await?)
                .header("Client-Id", &self.client_id)
                .send()
                .await
                .map_err(|error| failed("Twitch could not be reached", &error))?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.forget_token().await;
                continue;
            }
            return response
                .error_for_status()
                .map_err(|error| failed("Twitch refused the request", &error));
        }
        unreachable!("the second attempt returns")
    }
}

impl StreamDirectory for HelixDirectory {
    fn search_categories<'a>(&'a self, query: &'a str) -> DirectoryFuture<'a, Vec<TwitchCategory>> {
        Box::pin(async move {
            let categories: Categories = self
                .get(
                    "helix/search/categories",
                    &[("query", query), ("first", SEARCH_RESULTS)],
                )
                .await?
                .json()
                .await
                .map_err(|error| failed("Twitch's categories were not readable", &error))?;
            Ok(categories.data)
        })
    }
}
