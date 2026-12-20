//! Sealing the tokens that give access to an organisation's accounts at
//! other services, so a copy of the database gives no access to them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::StatusCode;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use tokio::sync::Mutex;
use url::Url;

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
    pub(crate) fn seal(&self, secret: &str) -> String {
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
            .expect("sealing a token fits AES-GCM's limits");
        STANDARD.encode([nonce.as_slice(), &sealed].concat())
    }

    /// The secret in `sealed`, or `None` when it was not sealed with this key.
    pub(crate) fn open(&self, sealed: &str) -> Option<String> {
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

/// The OAuth client the server is registered as at a service.
pub struct OAuthClient {
    pub id: String,
    pub secret: String,
    /// Where the service sends the member back, as registered with the
    /// client.
    pub redirect_url: Url,
}

/// Why no access token could be had.
#[derive(Debug)]
pub(crate) enum RefreshError {
    /// The service no longer accepts the grant, or it is sealed with another
    /// key: only connecting the account again gives access.
    Revoked,
    Failed(String),
}

#[derive(Deserialize)]
struct RefreshResponse {
    access_token: String,
    expires_in: u64,
}

/// How long before its expiry an access token is replaced, so it does not
/// expire on the way to the service.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

/// Access tokens for one account, refreshed from its sealed grant at the
/// service's token endpoint and kept until shortly before they expire.
pub(crate) struct RefreshedTokens {
    http: reqwest::Client,
    token_url: Url,
    client: Arc<OAuthClient>,
    key: Arc<GrantKey>,
    grant: String,
    /// Whether the service's refusal of a refresh, its status and body,
    /// means the grant is gone.
    revoked: fn(StatusCode, &str) -> bool,
    current: Mutex<Option<(String, Instant)>>,
}

impl RefreshedTokens {
    pub(crate) fn new(
        http: reqwest::Client,
        token_url: Url,
        client: Arc<OAuthClient>,
        key: Arc<GrantKey>,
        grant: String,
        revoked: fn(StatusCode, &str) -> bool,
    ) -> Self {
        Self {
            http,
            token_url,
            client,
            key,
            grant,
            revoked,
            current: Mutex::new(None),
        }
    }

    pub(crate) async fn token(&self) -> Result<String, RefreshError> {
        let mut current = self.current.lock().await;
        if let Some((token, expires)) = current.as_ref()
            && Instant::now() + EXPIRY_MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let Some(refresh_token) = self.key.open(&self.grant) else {
            tracing::warn!("a grant does not open with the configured grant key");
            return Err(RefreshError::Revoked);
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
            .map_err(|error| RefreshError::Failed(format!("token refresh: {error}")))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(if (self.revoked)(status, &body) {
                RefreshError::Revoked
            } else {
                RefreshError::Failed(format!("token refresh answered {status}: {body}"))
            });
        }
        let tokens: RefreshResponse = response
            .json()
            .await
            .map_err(|error| RefreshError::Failed(format!("token refresh: {error}")))?;
        let expires = Instant::now() + Duration::from_secs(tokens.expires_in);
        *current = Some((tokens.access_token.clone(), expires));
        Ok(tokens.access_token)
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
