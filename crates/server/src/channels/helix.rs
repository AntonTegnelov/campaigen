//! Twitch as the [`TwitchProvider`], through Twitch's OAuth and the Helix
//! API: a member grants the whisper scope at Twitch's consent screen, the
//! refresh token is sealed with the server's grant key, and each opened
//! account gets access tokens from it.

use std::sync::Arc;

use openidconnect::CsrfToken;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use url::Url;

use super::connections::{ConnectionError, ConnectionStart};
use super::grant::{GrantKey, OAuthClient, RefreshError, RefreshedTokens};
use super::twitch::{
    ConnectedTwitchAccount, MAX_WHISPER_CHARS, TwitchAccount, TwitchConnectionFuture,
    TwitchProvider, WhisperError, WhisperFuture,
};

const WHISPER_SCOPE: &str = "user:manage:whispers";

/// Where Twitch's OAuth and Helix live; other places only in tests.
#[derive(Debug, Clone)]
pub struct TwitchEndpoints {
    /// `https://id.twitch.tv/`.
    pub id: Url,
    /// `https://api.twitch.tv/`.
    pub api: Url,
}

impl TwitchEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn twitch() -> Self {
        Self {
            id: Url::parse("https://id.twitch.tv/").expect("a constant URL"),
            api: Url::parse("https://api.twitch.tv/").expect("a constant URL"),
        }
    }

    fn join(base: &Url, path: &str) -> Url {
        base.join(path).expect("the paths are constants")
    }
}

pub struct HelixProvider {
    http: reqwest::Client,
    endpoints: TwitchEndpoints,
    client: Arc<OAuthClient>,
    key: Arc<GrantKey>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    scope: Vec<String>,
}

#[derive(Deserialize)]
struct Validation {
    login: String,
    user_id: String,
}

#[derive(Deserialize)]
struct Users {
    data: Vec<User>,
}

#[derive(Deserialize)]
struct User {
    id: String,
}

#[derive(Serialize)]
struct Whisper<'a> {
    message: &'a str,
}

impl HelixProvider {
    /// `http` should carry a request timeout and follow no redirects.
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: TwitchEndpoints,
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

    async fn finish(&self, code: String) -> Result<ConnectedTwitchAccount, ConnectionError> {
        let failed =
            |what: &str, error: &dyn std::fmt::Display| ConnectionError(format!("{what}: {error}"));
        let response = self
            .http
            .post(TwitchEndpoints::join(&self.endpoints.id, "oauth2/token"))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &self.client.id),
                ("client_secret", &self.client.secret),
                ("redirect_uri", self.client.redirect_url.as_str()),
            ])
            .send()
            .await
            .map_err(|error| failed("the code exchange did not reach Twitch", &error))?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            return Err(ConnectionError(format!(
                "Twitch refused the code exchange with {status}: {detail}"
            )));
        }
        let tokens: TokenResponse = response
            .json()
            .await
            .map_err(|error| failed("Twitch's token answer is unreadable", &error))?;
        if !tokens.scope.iter().any(|scope| scope == WHISPER_SCOPE) {
            return Err(ConnectionError(format!(
                "sending whispers was not granted; granted: {:?}",
                tokens.scope
            )));
        }
        let validation: Validation = self
            .http
            .get(TwitchEndpoints::join(&self.endpoints.id, "oauth2/validate"))
            .header("Authorization", format!("OAuth {}", tokens.access_token))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed("the Twitch account could not be read", &error))?
            .json()
            .await
            .map_err(|error| failed("the Twitch account is unreadable", &error))?;
        Ok(ConnectedTwitchAccount {
            user_id: validation.user_id,
            login: validation.login,
            grant: self.key.seal(&tokens.refresh_token),
        })
    }
}

impl TwitchProvider for HelixProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        let csrf_state = CsrfToken::new_random().secret().clone();
        let mut redirect_url = TwitchEndpoints::join(&self.endpoints.id, "oauth2/authorize");
        redirect_url
            .query_pairs_mut()
            .append_pair("client_id", &self.client.id)
            .append_pair("redirect_uri", self.client.redirect_url.as_str())
            .append_pair("response_type", "code")
            .append_pair("scope", WHISPER_SCOPE)
            // The member chooses the account each time, so the studio's
            // account is connected rather than whichever one is signed in.
            .append_pair("force_verify", "true")
            .append_pair("state", &csrf_state);
        Ok(ConnectionStart {
            redirect_url,
            csrf_state,
            secret: String::new(),
        })
    }

    fn finish_connection(&self, code: String, _secret: String) -> TwitchConnectionFuture<'_> {
        Box::pin(self.finish(code))
    }

    fn open(&self, user_id: &str, grant: &str) -> Box<dyn TwitchAccount> {
        Box::new(HelixAccount {
            http: self.http.clone(),
            api: self.endpoints.api.clone(),
            client_id: self.client.id.clone(),
            user_id: user_id.to_owned(),
            tokens: RefreshedTokens::new(
                self.http.clone(),
                TwitchEndpoints::join(&self.endpoints.id, "oauth2/token"),
                Arc::clone(&self.client),
                Arc::clone(&self.key),
                grant.to_owned(),
                twitch_revoked,
            ),
        })
    }
}

/// Whether Twitch's answer to a token refresh says the grant is gone. It
/// says "Invalid refresh token" then; other refusals, such as one for a
/// wrong client id, are not the account's to fix by connecting again.
fn twitch_revoked(_status: StatusCode, body: &str) -> bool {
    serde_json::from_str::<RefreshRefusal>(body).is_ok_and(|refusal| {
        refusal
            .message
            .eq_ignore_ascii_case("invalid refresh token")
    })
}

#[derive(Deserialize)]
struct RefreshRefusal {
    message: String,
}

struct HelixAccount {
    http: reqwest::Client,
    api: Url,
    client_id: String,
    user_id: String,
    tokens: RefreshedTokens,
}

impl HelixAccount {
    async fn token(&self) -> Result<String, WhisperError> {
        self.tokens.token().await.map_err(|error| match error {
            RefreshError::Revoked => WhisperError::Revoked,
            RefreshError::Failed(reason) => WhisperError::Refused(reason),
        })
    }

    /// Twitch's id for the account with `login`.
    async fn user_id_of(&self, token: &str, login: &str) -> Result<String, WhisperError> {
        let users: Users = self
            .http
            .get(TwitchEndpoints::join(&self.api, "helix/users"))
            .query(&[("login", login)])
            .bearer_auth(token)
            .header("Client-Id", &self.client_id)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| WhisperError::Refused(format!("looking up {login}: {error}")))?
            .json()
            .await
            .map_err(|error| WhisperError::Refused(format!("looking up {login}: {error}")))?;
        users
            .data
            .into_iter()
            .next()
            .map(|user| user.id)
            .ok_or_else(|| WhisperError::Refused(format!("Twitch has no account named {login}")))
    }

    async fn send(&self, to: String, message: String) -> Result<(), WhisperError> {
        // Twitch cuts longer whispers to someone who has not whispered the
        // account first, without saying so.
        if message.chars().count() > MAX_WHISPER_CHARS {
            return Err(WhisperError::Refused(format!(
                "a whisper can be at most {MAX_WHISPER_CHARS} characters"
            )));
        }
        let token = self.token().await?;
        let to_user_id = self.user_id_of(&token, &to).await?;
        let response = self
            .http
            .post(TwitchEndpoints::join(&self.api, "helix/whispers"))
            .query(&[("from_user_id", &self.user_id), ("to_user_id", &to_user_id)])
            .bearer_auth(&token)
            .header("Client-Id", &self.client_id)
            .json(&Whisper { message: &message })
            .send()
            .await
            .map_err(|error| {
                if error.is_connect() || error.is_builder() {
                    WhisperError::Refused(error.to_string())
                } else {
                    WhisperError::Unconfirmed(error.to_string())
                }
            })?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else if status.is_server_error() {
            Err(WhisperError::Unconfirmed(format!(
                "Twitch answered {status}"
            )))
        } else {
            let detail = response.text().await.unwrap_or_default();
            Err(WhisperError::Refused(format!(
                "Twitch answered {status}: {detail}"
            )))
        }
    }
}

impl TwitchAccount for HelixAccount {
    fn whisper(&self, to: String, message: String) -> WhisperFuture<'_> {
        Box::pin(self.send(to, message))
    }
}
