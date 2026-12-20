//! Gmail as the [`MailProvider`]: a member grants access at Google's consent
//! screen, the refresh token Google gives back is sealed with the server's
//! grant key, and each opened mailbox gets access tokens from it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use openidconnect::{CsrfToken, PkceCodeChallenge};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use tokio::sync::Mutex;
use url::Url;

use super::gmail::{AccessTokens, GmailMailbox, TokenFuture};
use super::mail::{
    ConnectedMailbox, ConnectionError, ConnectionFuture, ConnectionStart, MailProvider, Mailbox,
    MailboxError,
};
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

/// The key refresh tokens are sealed with before they are stored.
pub struct GrantKey(LessSafeKey);

#[derive(Debug, thiserror::Error)]
#[error("the grant key must be 32 bytes in standard base64")]
pub struct InvalidGrantKey;

impl GrantKey {
    /// Reads a key written as 32 bytes in standard base64.
    pub fn from_base64(encoded: &str) -> Result<Self, InvalidGrantKey> {
        let bytes = STANDARD
            .decode(encoded.trim())
            .map_err(|_| InvalidGrantKey)?;
        let key = UnboundKey::new(&AES_256_GCM, &bytes).map_err(|_| InvalidGrantKey)?;
        Ok(Self(LessSafeKey::new(key)))
    }

    /// The secret sealed: a random nonce, then the ciphertext and its tag,
    /// in base64.
    fn seal(&self, secret: &str) -> String {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .expect("the system's random source works");
        let mut sealed = secret.as_bytes().to_vec();
        self.0
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut sealed,
            )
            .expect("sealing a refresh token fits AES-GCM's limits");
        STANDARD.encode([nonce.as_slice(), &sealed].concat())
    }

    /// The secret in `sealed`, or `None` when it was not sealed with this key.
    fn open(&self, sealed: &str) -> Option<String> {
        let bytes = STANDARD.decode(sealed).ok()?;
        if bytes.len() < NONCE_LEN {
            return None;
        }
        let (nonce, ciphertext) = bytes.split_at(NONCE_LEN);
        let mut ciphertext = ciphertext.to_vec();
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let secret = self
            .0
            .open_in_place(nonce, Aad::empty(), &mut ciphertext)
            .ok()?;
        String::from_utf8(secret.to_vec()).ok()
    }
}

/// The OAuth client the server is registered as at Google.
pub struct OAuthClient {
    pub id: String,
    pub secret: String,
    /// This server's `/mail/callback`, as registered with the client.
    pub redirect_url: Url,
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
    expires_in: u64,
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
        let tokens = RefreshedTokens {
            http: self.http.clone(),
            token_url: self.endpoints.token.clone(),
            client: Arc::clone(&self.client),
            key: Arc::clone(&self.key),
            grant: grant.to_owned(),
            current: Mutex::new(None),
        };
        Box::new(GmailMailbox::new(
            self.http.clone(),
            self.endpoints.gmail_api.clone(),
            address.to_owned(),
            Arc::new(tokens),
        ))
    }
}

/// Access tokens for one mailbox, refreshed from its sealed grant and kept
/// until shortly before they expire.
struct RefreshedTokens {
    http: reqwest::Client,
    token_url: Url,
    client: Arc<OAuthClient>,
    key: Arc<GrantKey>,
    grant: String,
    current: Mutex<Option<(String, Instant)>>,
}

/// How long before its expiry an access token is replaced, so it does not
/// expire on the way to Gmail.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

impl RefreshedTokens {
    async fn token(&self) -> Result<String, MailboxError> {
        let mut current = self.current.lock().await;
        if let Some((token, expires)) = current.as_ref()
            && Instant::now() + EXPIRY_MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let Some(refresh_token) = self.key.open(&self.grant) else {
            // Sealed with another key: only connecting again gives access.
            tracing::warn!("a mailbox grant does not open with the configured grant key");
            return Err(MailboxError::Revoked);
        };
        let response = self
            .http
            .post(self.token_url.clone())
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh_token),
                ("client_id", &self.client.id),
                ("client_secret", &self.client.secret),
            ])
            .send()
            .await
            .map_err(|error| MailboxError::Provider(format!("token refresh: {error}")))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let revoked = serde_json::from_str::<TokenErrorResponse>(&body)
                .is_ok_and(|refused| refused.error == "invalid_grant");
            return Err(if revoked {
                MailboxError::Revoked
            } else {
                MailboxError::Provider(format!("token refresh answered {status}: {body}"))
            });
        }
        let tokens: TokenResponse = response
            .json()
            .await
            .map_err(|error| MailboxError::Provider(format!("token refresh: {error}")))?;
        let expires = Instant::now() + Duration::from_secs(tokens.expires_in);
        *current = Some((tokens.access_token.clone(), expires));
        Ok(tokens.access_token)
    }
}

impl AccessTokens for RefreshedTokens {
    fn access_token(&self) -> TokenFuture<'_> {
        Box::pin(self.token())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const OTHER_KEY: &str = "HxwdHh8AAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRo=";

    #[test]
    fn a_sealed_grant_opens_with_its_key_and_not_with_another() {
        let key = GrantKey::from_base64(KEY).unwrap();
        let other = GrantKey::from_base64(OTHER_KEY).unwrap();

        let sealed = key.seal("1//refresh-token");

        assert!(!sealed.contains("refresh-token"));
        assert_eq!(key.open(&sealed).as_deref(), Some("1//refresh-token"));
        assert_eq!(other.open(&sealed), None);
    }

    #[test]
    fn a_grant_changed_after_sealing_does_not_open() {
        let key = GrantKey::from_base64(KEY).unwrap();
        let mut sealed = STANDARD.decode(key.seal("1//refresh-token")).unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;

        assert_eq!(key.open(&STANDARD.encode(sealed)), None);
    }

    #[test]
    fn a_key_that_is_not_32_bytes_is_refused() {
        assert!(GrantKey::from_base64("c2hvcnQ=").is_err());
        assert!(GrantKey::from_base64("not base64!").is_err());
    }
}
