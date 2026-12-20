//! Twitch as the [`TwitchProvider`], through Twitch's OAuth and the Helix
//! API: a member grants the whisper scope at Twitch's consent screen, the
//! refresh token is sealed with the server's grant key, and each opened
//! account gets access tokens from it.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use time::OffsetDateTime;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use openidconnect::CsrfToken;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use url::Url;

use super::connections::{ConnectionError, ConnectionStart};
use super::grant::{GrantKey, OAuthClient, RefreshError, RefreshedTokens};
use super::twitch::{
    ConnectedTwitchAccount, ListenError, ListenFuture, MAX_WHISPER_CHARS, ReceivedWhisper,
    TwitchAccount, TwitchConnectionFuture, TwitchProvider, WhisperError, WhisperFuture,
};

const WHISPER_SCOPE: &str = "user:manage:whispers";

/// Where Twitch's OAuth and Helix live; other places only in tests.
#[derive(Debug, Clone)]
pub struct TwitchEndpoints {
    /// `https://id.twitch.tv/`.
    pub id: Url,
    /// `https://api.twitch.tv/`.
    pub api: Url,
    /// `wss://eventsub.wss.twitch.tv/ws`, where received whispers arrive.
    pub eventsub: Url,
}

impl TwitchEndpoints {
    /// # Panics
    /// Never: the URLs are constants.
    #[must_use]
    pub fn twitch() -> Self {
        Self {
            id: Url::parse("https://id.twitch.tv/").expect("a constant URL"),
            api: Url::parse("https://api.twitch.tv/").expect("a constant URL"),
            eventsub: Url::parse("wss://eventsub.wss.twitch.tv/ws").expect("a constant URL"),
        }
    }

    pub(crate) fn join(base: &Url, path: &str) -> Url {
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
            eventsub: self.endpoints.eventsub.clone(),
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
    eventsub: Url,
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

    fn listen(&self, received: mpsc::Sender<ReceivedWhisper>) -> ListenFuture<'_> {
        Box::pin(async move {
            let Err(ended) = self.receive(received).await;
            ended
        })
    }
}

/// The silence, in seconds, after which `EventSub` sends a keepalive.
const KEEPALIVE_SECONDS: &str = "30";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A frame of an `EventSub` websocket, as far as listening reads it.
#[derive(Deserialize)]
struct Frame {
    metadata: FrameMetadata,
    payload: serde_json::Value,
}

#[derive(Deserialize)]
struct FrameMetadata {
    message_type: String,
    #[serde(with = "time::serde::rfc3339")]
    message_timestamp: OffsetDateTime,
    subscription_type: Option<String>,
}

#[derive(Deserialize)]
struct SessionPayload {
    session: Session,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    keepalive_timeout_seconds: Option<u64>,
    reconnect_url: Option<String>,
}

#[derive(Deserialize)]
struct WhisperNotification {
    event: WhisperEvent,
}

#[derive(Deserialize)]
struct WhisperEvent {
    whisper_id: String,
    from_user_id: String,
    from_user_login: String,
    whisper: WhisperText,
}

#[derive(Deserialize)]
struct WhisperText {
    text: String,
}

#[derive(Deserialize)]
struct Revocation {
    subscription: RevokedSubscription,
}

#[derive(Deserialize)]
struct RevokedSubscription {
    status: String,
}

fn lost(what: &str, error: &dyn std::fmt::Display) -> ListenError {
    ListenError::Lost(format!("{what}: {error}"))
}

/// How long to wait for a frame before taking the connection as lost: the
/// keepalive Twitch promised, and half again for the network.
fn silence_allowed(session: &Session) -> Duration {
    let seconds = session.keepalive_timeout_seconds.unwrap_or(10);
    Duration::from_millis(seconds * 1500)
}

/// The next frame of the socket: text frames are read, the rest skipped.
async fn next_frame(socket: &mut Socket, silence: Duration) -> Result<Frame, ListenError> {
    loop {
        let message = tokio::time::timeout(silence, socket.next())
            .await
            .map_err(|_| ListenError::Lost("Twitch sent nothing for too long".to_owned()))?
            .ok_or_else(|| ListenError::Lost("Twitch closed the connection".to_owned()))?
            .map_err(|error| lost("reading from Twitch", &error))?;
        match message {
            Message::Text(text) => {
                return serde_json::from_str(text.as_str())
                    .map_err(|error| lost("an unreadable frame from Twitch", &error));
            }
            Message::Close(frame) => {
                return Err(ListenError::Lost(format!(
                    "Twitch closed the connection: {frame:?}"
                )));
            }
            Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
        }
    }
}

/// How long the old connection is read after a reconnect, for what Twitch
/// delivered to it before the new one was welcomed; Twitch closes it
/// sooner.
const OLD_CONNECTION_GRACE: Duration = Duration::from_secs(5);

/// Hands the whisper in a notification to `received`; notifications of
/// other subscriptions are skipped.
async fn hand_over(
    frame: Frame,
    received: &mpsc::Sender<ReceivedWhisper>,
) -> Result<(), ListenError> {
    if frame.metadata.subscription_type.as_deref() != Some("user.whisper.message") {
        return Ok(());
    }
    let notification: WhisperNotification = serde_json::from_value(frame.payload)
        .map_err(|error| lost("an unreadable whisper", &error))?;
    let event = notification.event;
    let whisper = ReceivedWhisper {
        whisper_id: event.whisper_id,
        from_user_id: event.from_user_id,
        from_login: event.from_user_login,
        body: event.whisper.text,
        sent_at: frame.metadata.message_timestamp,
    };
    received
        .send(whisper)
        .await
        .map_err(|_| ListenError::Lost("nothing keeps received whispers any more".to_owned()))
}

/// Connects to `url` and reads the session from Twitch's welcome.
async fn welcomed(url: &str) -> Result<(Socket, Session), ListenError> {
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| lost("connecting to EventSub", &error))?;
    let frame = next_frame(&mut socket, Duration::from_secs(30)).await?;
    if frame.metadata.message_type != "session_welcome" {
        return Err(ListenError::Lost(format!(
            "EventSub began with {} instead of a welcome",
            frame.metadata.message_type
        )));
    }
    let welcome: SessionPayload = serde_json::from_value(frame.payload)
        .map_err(|error| lost("an unreadable welcome from EventSub", &error))?;
    Ok((socket, welcome.session))
}

impl HelixAccount {
    /// Subscribes the session to the account's whispers.
    async fn subscribe(&self, session_id: &str) -> Result<(), ListenError> {
        let token = self.tokens.token().await.map_err(|error| match error {
            RefreshError::Revoked => ListenError::Revoked,
            RefreshError::Failed(reason) => ListenError::Lost(reason),
        })?;
        let subscription = serde_json::json!({
            "type": "user.whisper.message",
            "version": "1",
            "condition": { "user_id": self.user_id },
            "transport": { "method": "websocket", "session_id": session_id },
        });
        let response = self
            .http
            .post(TwitchEndpoints::join(
                &self.api,
                "helix/eventsub/subscriptions",
            ))
            .bearer_auth(&token)
            .header("Client-Id", &self.client_id)
            .json(&subscription)
            .send()
            .await
            .map_err(|error| lost("subscribing to whispers", &error))?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            return Err(ListenError::Lost(format!(
                "Twitch refused the whisper subscription with {status}: {detail}"
            )));
        }
        Ok(())
    }

    /// Hands the whispers `EventSub` delivers to `received` until the
    /// connection ends; it never ends well.
    async fn receive(
        &self,
        received: mpsc::Sender<ReceivedWhisper>,
    ) -> Result<std::convert::Infallible, ListenError> {
        let mut url = self.eventsub.clone();
        url.query_pairs_mut()
            .append_pair("keepalive_timeout_seconds", KEEPALIVE_SECONDS);
        let (mut socket, session) = welcomed(url.as_str()).await?;
        self.subscribe(&session.id).await?;
        let mut silence = silence_allowed(&session);
        loop {
            let frame = next_frame(&mut socket, silence).await?;
            match frame.metadata.message_type.as_str() {
                "notification" => hand_over(frame, &received).await?,
                "session_reconnect" => {
                    // Twitch moves the subscriptions to the new connection;
                    // the old one closes once the new one is welcomed.
                    let moved: SessionPayload = serde_json::from_value(frame.payload)
                        .map_err(|error| lost("an unreadable reconnect", &error))?;
                    let reconnect_url = moved
                        .session
                        .reconnect_url
                        .ok_or_else(|| ListenError::Lost("a reconnect without a URL".to_owned()))?;
                    let (new_socket, new_session) = welcomed(&reconnect_url).await?;
                    // Whispers delivered to the old connection meanwhile.
                    tokio::time::timeout(OLD_CONNECTION_GRACE, async {
                        while let Ok(frame) = next_frame(&mut socket, OLD_CONNECTION_GRACE).await {
                            if frame.metadata.message_type == "notification" {
                                hand_over(frame, &received).await?;
                            }
                        }
                        Ok::<(), ListenError>(())
                    })
                    .await
                    .unwrap_or(Ok(()))?;
                    socket = new_socket;
                    silence = silence_allowed(&new_session);
                }
                "revocation" => {
                    let revocation: Revocation = serde_json::from_value(frame.payload)
                        .map_err(|error| lost("an unreadable revocation", &error))?;
                    let status = revocation.subscription.status;
                    return Err(match status.as_str() {
                        "authorization_revoked" | "user_removed" => ListenError::Revoked,
                        _ => ListenError::Lost(format!("Twitch ended the subscription: {status}")),
                    });
                }
                _ => {}
            }
        }
    }
}
