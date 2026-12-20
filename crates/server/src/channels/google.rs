//! Gmail as the [`MailProvider`]: a member grants access at Google's consent
//! screen, the refresh token Google gives back is sealed with the server's
//! grant key, and each opened mailbox gets access tokens from it.

use super::connections::{ConnectionError, ConnectionStart};
use std::sync::Arc;

use openidconnect::{CsrfToken, PkceCodeChallenge};
use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;

use super::gmail::{AccessTokens, GmailMailbox, TokenFuture};
use super::grant::{GrantKey, OAuthClient, RefreshError, RefreshedTokens};
use super::mail::{ConnectedMailbox, ConnectionFuture, MailProvider, Mailbox, MailboxError};
use crate::accounts::Email;

const READ_SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
const SEND_SCOPE: &str = "https://www.googleapis.com/auth/gmail.send";

/// Where Google's OAuth and Gmail live; other places only in tests.
#[derive(Debug, Clone)]
pub struct GoogleEndpoints {
    pub authorization: Url,
    pub token: Url,
    pub gmail_api: Url,
}

impl GoogleEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn google() -> Self {
        Self {
            authorization: Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
                .expect("a constant URL"),
            token: Url::parse("https://oauth2.googleapis.com/token").expect("a constant URL"),
            gmail_api: Url::parse("https://gmail.googleapis.com/").expect("a constant URL"),
        }
    }
}

pub struct GmailProvider {
    http: reqwest::Client,
    endpoints: GoogleEndpoints,
    client: Arc<OAuthClient>,
    key: Arc<GrantKey>,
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    email_address: String,
}

impl GmailProvider {
    /// `http` should carry a request timeout and follow no redirects.
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: GoogleEndpoints,
        client: OAuthClient,
        key: GrantKey,
    ) -> Self {
        Self {
            http,
            endpoints,
            client: Arc::new(client),
            key: Arc::new(key),
        }
    }

    async fn finish(
        &self,
        code: String,
        verifier: String,
    ) -> Result<ConnectedMailbox, ConnectionError> {
        let failed =
            |what: &str, error: &dyn std::fmt::Display| ConnectionError(format!("{what}: {error}"));
        let response = self
            .http
            .post(self.endpoints.token.clone())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &verifier),
                ("client_id", &self.client.id),
                ("client_secret", &self.client.secret),
                ("redirect_uri", self.client.redirect_url.as_str()),
            ])
            .send()
            .await
            .map_err(|error| failed("the code exchange did not reach Google", &error))?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            return Err(ConnectionError(format!(
                "Google refused the code exchange with {status}: {detail}"
            )));
        }
        let tokens: TokenResponse = response
            .json()
            .await
            .map_err(|error| failed("Google's token answer is unreadable", &error))?;
        let granted: Vec<&str> = tokens.scope.split_whitespace().collect();
        if !granted.contains(&READ_SCOPE) || !granted.contains(&SEND_SCOPE) {
            return Err(ConnectionError(format!(
                "reading and sending mail were not both granted; granted: {}",
                tokens.scope
            )));
        }
        let refresh_token = tokens.refresh_token.ok_or_else(|| {
            ConnectionError("Google gave no refresh token with the grant".to_owned())
        })?;
        let profile_url = self
            .endpoints
            .gmail_api
            .join("gmail/v1/users/me/profile")
            .expect("a constant path");
        let profile: Profile = self
            .http
            .get(profile_url)
            .bearer_auth(&tokens.access_token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed("the Gmail profile could not be read", &error))?
            .json()
            .await
            .map_err(|error| failed("the Gmail profile is unreadable", &error))?;
        let address = Email::parse(&profile.email_address)
            .map_err(|error| failed("the Gmail address is not an email address", &error))?;
        Ok(ConnectedMailbox {
            address,
            grant: self.key.seal(&refresh_token),
        })
    }
}

impl MailProvider for GmailProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let csrf_state = CsrfToken::new_random().secret().clone();
        let mut redirect_url = self.endpoints.authorization.clone();
        redirect_url
            .query_pairs_mut()
            .append_pair("client_id", &self.client.id)
            .append_pair("redirect_uri", self.client.redirect_url.as_str())
            .append_pair("response_type", "code")
            .append_pair("scope", &format!("{READ_SCOPE} {SEND_SCOPE}"))
            // A refresh token, given anew on every consent, so connecting
            // again always replaces a revoked one.
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &csrf_state)
            .append_pair("code_challenge", challenge.as_str())
            .append_pair("code_challenge_method", "S256");
        Ok(ConnectionStart {
            redirect_url,
            csrf_state,
            secret: verifier.secret().clone(),
        })
    }

    fn finish_connection(&self, code: String, secret: String) -> ConnectionFuture<'_> {
        Box::pin(self.finish(code, secret))
    }

    fn open(&self, address: &str, grant: &str) -> Box<dyn Mailbox> {
        let tokens = MailboxTokens(RefreshedTokens::new(
            self.http.clone(),
            self.endpoints.token.clone(),
            Arc::clone(&self.client),
            Arc::clone(&self.key),
            grant.to_owned(),
            google_revoked,
        ));
        Box::new(GmailMailbox::new(
            self.http.clone(),
            self.endpoints.gmail_api.clone(),
            address.to_owned(),
            Arc::new(tokens),
        ))
    }
}

/// Access tokens for one mailbox.
struct MailboxTokens(RefreshedTokens);

impl AccessTokens for MailboxTokens {
    fn access_token(&self) -> TokenFuture<'_> {
        Box::pin(async {
            self.0.token().await.map_err(|error| match error {
                RefreshError::Revoked => MailboxError::Revoked,
                RefreshError::Failed(reason) => MailboxError::Provider(reason),
            })
        })
    }
}

/// Whether Google's answer to a token refresh says the grant is gone.
fn google_revoked(_status: StatusCode, body: &str) -> bool {
    serde_json::from_str::<TokenErrorResponse>(body)
        .is_ok_and(|refused| refused.error == "invalid_grant")
}
