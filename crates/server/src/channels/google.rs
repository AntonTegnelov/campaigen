//! Gmail as the [`MailProvider`]: a member grants access at Google's consent
//! screen, the refresh token Google gives back is sealed with the server's
//! grant key, and each opened mailbox gets access tokens from it.

use std::sync::Arc;

use serde::Deserialize;
use url::Url;

use super::connections::{ConnectionError, ConnectionStart};
use super::gmail::{AccessTokens, GmailMailbox, TokenFuture};
use super::google_consent::{ConsentEndpoints, GoogleConsent};
use super::grant::{GrantKey, OAuthClient, RefreshError, RefreshedTokens};
use super::mail::{ConnectedMailbox, ConnectionFuture, MailProvider, Mailbox, MailboxError};
use crate::accounts::Email;

const SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/gmail.readonly",
    "https://www.googleapis.com/auth/gmail.send",
];

/// Where Google's OAuth and Gmail live; other places only in tests.
#[derive(Debug, Clone)]
pub struct GoogleEndpoints {
    pub consent: ConsentEndpoints,
    pub gmail_api: Url,
}

impl GoogleEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn google() -> Self {
        Self {
            consent: ConsentEndpoints::google(),
            gmail_api: Url::parse("https://gmail.googleapis.com/").expect("a constant URL"),
        }
    }
}

pub struct GmailProvider {
    http: reqwest::Client,
    gmail_api: Url,
    consent: GoogleConsent,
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
            consent: GoogleConsent::new(http.clone(), endpoints.consent, client, key, SCOPES),
            http,
            gmail_api: endpoints.gmail_api,
        }
    }

    async fn finish(
        &self,
        code: String,
        verifier: String,
    ) -> Result<ConnectedMailbox, ConnectionError> {
        let failed =
            |what: &str, error: &dyn std::fmt::Display| ConnectionError(format!("{what}: {error}"));
        let granted = self.consent.finish(&code, &verifier).await?;
        let profile_url = self
            .gmail_api
            .join("gmail/v1/users/me/profile")
            .expect("a constant path");
        let profile: Profile = self
            .http
            .get(profile_url)
            .bearer_auth(&granted.access_token)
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
            grant: granted.grant,
        })
    }
}

impl MailProvider for GmailProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Ok(self.consent.start())
    }

    fn finish_connection(&self, code: String, secret: String) -> ConnectionFuture<'_> {
        Box::pin(self.finish(code, secret))
    }

    fn open(&self, address: &str, grant: &str) -> Box<dyn Mailbox> {
        Box::new(GmailMailbox::new(
            self.http.clone(),
            self.gmail_api.clone(),
            address.to_owned(),
            Arc::new(MailboxTokens(self.consent.tokens(grant))),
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
