//! Google's consent screen, which every Google service an organisation
//! connects goes through: a member grants the scopes asked for, and the
//! code Google sends back is exchanged for a refresh token.

use std::sync::Arc;

use openidconnect::{CsrfToken, PkceCodeChallenge};
use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;

use super::connections::{ConnectionError, ConnectionStart};
use super::grant::{GrantKey, OAuthClient, RefreshedTokens};

/// Where Google's OAuth lives; another place only in tests.
#[derive(Debug, Clone)]
pub struct ConsentEndpoints {
    pub authorization: Url,
    pub token: Url,
}

impl ConsentEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn google() -> Self {
        Self {
            authorization: Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
                .expect("a constant URL"),
            token: Url::parse("https://oauth2.googleapis.com/token").expect("a constant URL"),
        }
    }
}

/// The consent screen, asking for a fixed set of scopes.
pub(crate) struct GoogleConsent {
    http: reqwest::Client,
    endpoints: ConsentEndpoints,
    client: Arc<OAuthClient>,
    key: Arc<GrantKey>,
    scopes: &'static [&'static str],
}

/// What a member granted.
pub(crate) struct Granted {
    pub(crate) access_token: String,
    /// The refresh token, sealed with the server's grant key.
    pub(crate) grant: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize)]
struct TokenErrorResponse {
    error: String,
}

impl GoogleConsent {
    pub(crate) fn new(
        http: reqwest::Client,
        endpoints: ConsentEndpoints,
        client: OAuthClient,
        key: GrantKey,
        scopes: &'static [&'static str],
    ) -> Self {
        Self {
            http,
            endpoints,
            client: Arc::new(client),
            key: Arc::new(key),
            scopes,
        }
    }

    pub(crate) fn start(&self) -> ConnectionStart {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let csrf_state = CsrfToken::new_random().secret().clone();
        let mut redirect_url = self.endpoints.authorization.clone();
        redirect_url
            .query_pairs_mut()
            .append_pair("client_id", &self.client.id)
            .append_pair("redirect_uri", self.client.redirect_url.as_str())
            .append_pair("response_type", "code")
            .append_pair("scope", &self.scopes.join(" "))
            // A refresh token, given anew on every consent, so connecting
            // again always replaces a revoked one.
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &csrf_state)
            .append_pair("code_challenge", challenge.as_str())
            .append_pair("code_challenge_method", "S256");
        ConnectionStart {
            redirect_url,
            csrf_state,
            secret: verifier.secret().clone(),
        }
    }

    /// Exchanges the code Google sent back; fails unless every scope was
    /// granted.
    pub(crate) async fn finish(
        &self,
        code: &str,
        verifier: &str,
    ) -> Result<Granted, ConnectionError> {
        let response = self
            .http
            .post(self.endpoints.token.clone())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", verifier),
                ("client_id", &self.client.id),
                ("client_secret", &self.client.secret),
                ("redirect_uri", self.client.redirect_url.as_str()),
            ])
            .send()
            .await
            .map_err(|error| {
                ConnectionError(format!("the code exchange did not reach Google: {error}"))
            })?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            return Err(ConnectionError(format!(
                "Google refused the code exchange with {status}: {detail}"
            )));
        }
        let tokens: TokenResponse = response.json().await.map_err(|error| {
            ConnectionError(format!("Google's token answer is unreadable: {error}"))
        })?;
        let granted: Vec<&str> = tokens.scope.split_whitespace().collect();
        if !self.scopes.iter().all(|scope| granted.contains(scope)) {
            return Err(ConnectionError(format!(
                "not everything asked for was granted; asked for: {}; granted: {}",
                self.scopes.join(" "),
                tokens.scope
            )));
        }
        let refresh_token = tokens.refresh_token.ok_or_else(|| {
            ConnectionError("Google gave no refresh token with the grant".to_owned())
        })?;
        Ok(Granted {
            access_token: tokens.access_token,
            grant: self.key.seal(&refresh_token),
        })
    }

    /// Access tokens from a grant [`GoogleConsent::finish`] gave.
    pub(crate) fn tokens(&self, grant: &str) -> RefreshedTokens {
        RefreshedTokens::new(
            self.http.clone(),
            self.endpoints.token.clone(),
            Arc::clone(&self.client),
            Arc::clone(&self.key),
            grant.to_owned(),
            google_revoked,
        )
    }
}

/// Whether Google's answer to a token refresh says the grant is gone.
fn google_revoked(_status: StatusCode, body: &str) -> bool {
    serde_json::from_str::<TokenErrorResponse>(body)
        .is_ok_and(|refused| refused.error == "invalid_grant")
}
