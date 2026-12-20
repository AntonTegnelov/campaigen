//! The Twitch provider against a fake Twitch on localhost, answering in the
//! shapes Twitch's OAuth and Helix documentation gives.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use campaigen_server::channels::grant::{GrantKey, OAuthClient};
use campaigen_server::channels::helix::{HelixProvider, TwitchEndpoints};
use campaigen_server::channels::twitch::{
    ListenError, ReceivedWhisper, TwitchProvider, WhisperError,
};
use serde_json::{Value, json};
use time::macros::datetime;
use url::Url;

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const REFRESH_TOKEN: &str = "refresh-token-from-consent";

/// What the fake Twitch grants, and what it was asked.
struct Twitch {
    scope: Vec<&'static str>,
    /// How Twitch refuses a token refresh, if it does.
    refresh_refusal: Option<(StatusCode, &'static str)>,
    whisper_answer: StatusCode,
    refreshes: usize,
    whispers: Vec<(HashMap<String, String>, Value)>,
    subscriptions: Vec<Value>,
}

type Shared = Arc<Mutex<Twitch>>;

fn twitch() -> Twitch {
    Twitch {
        scope: vec!["user:manage:whispers"],
        refresh_refusal: None,
        whisper_answer: StatusCode::NO_CONTENT,
        refreshes: 0,
        whispers: Vec::new(),
        subscriptions: Vec::new(),
    }
}

async fn token(
    State(twitch): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let mut twitch = twitch.lock().unwrap();
    assert_eq!(form["client_id"], "client-id");
    assert_eq!(form["client_secret"], "client-secret");
    match form["grant_type"].as_str() {
        "authorization_code" => {
            assert_eq!(form["code"], "the-code");
            assert_eq!(
                form["redirect_uri"],
                "https://campaigen.test/twitch/callback"
            );
            Json(json!({
                "access_token": "access-from-consent", "expires_in": 14000,
                "refresh_token": REFRESH_TOKEN, "scope": twitch.scope, "token_type": "bearer"
            }))
            .into_response()
        }
        "refresh_token" => {
            assert_eq!(form["refresh_token"], REFRESH_TOKEN);
            if let Some((status, message)) = twitch.refresh_refusal {
                return (
                    status,
                    Json(json!({ "status": status.as_u16(), "message": message })),
                )
                    .into_response();
            }
            twitch.refreshes += 1;
            Json(json!({
                "access_token": format!("access-{}", twitch.refreshes), "expires_in": 14000,
                "refresh_token": REFRESH_TOKEN, "scope": twitch.scope, "token_type": "bearer"
            }))
            .into_response()
        }
        other => panic!("unexpected grant type {other}"),
    }
}

async fn validate(headers: HeaderMap) -> Json<Value> {
    assert_eq!(headers["authorization"], "OAuth access-from-consent");
    Json(json!({
        "client_id": "client-id", "login": "parabelstudio", "scopes": ["user:manage:whispers"],
        "user_id": "1001", "expires_in": 14000
    }))
}

fn assert_helix_headers(headers: &HeaderMap) {
    assert_eq!(headers["client-id"], "client-id");
    assert!(
        headers["authorization"]
            .to_str()
            .unwrap()
            .starts_with("Bearer access-")
    );
}

async fn users(headers: HeaderMap, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    assert_helix_headers(&headers);
    let data = match query["login"].as_str() {
        "yara_plays" => {
            json!([{ "id": "2002", "login": "yara_plays", "display_name": "Yara_Plays" }])
        }
        _ => json!([]),
    };
    Json(json!({ "data": data }))
}

async fn whispers(
    State(twitch): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    assert_helix_headers(&headers);
    let mut twitch = twitch.lock().unwrap();
    twitch.whispers.push((query, body));
    twitch.whisper_answer.into_response()
}

async fn subscribe(
    State(twitch): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> StatusCode {
    assert_helix_headers(&headers);
    twitch.lock().unwrap().subscriptions.push(body);
    StatusCode::ACCEPTED
}

async fn start(twitch: Twitch) -> (Shared, HelixProvider) {
    start_with_eventsub(twitch, Url::parse("ws://127.0.0.1:9/ws").unwrap()).await
}

async fn start_with_eventsub(twitch: Twitch, eventsub: Url) -> (Shared, HelixProvider) {
    let shared = Arc::new(Mutex::new(twitch));
    let router = Router::new()
        .route("/oauth2/token", post(token))
        .route("/oauth2/validate", get(validate))
        .route("/helix/users", get(users))
        .route("/helix/whispers", post(whispers))
        .route("/helix/eventsub/subscriptions", post(subscribe))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let provider = HelixProvider::new(
        reqwest::Client::new(),
        TwitchEndpoints {
            id: base.clone(),
            api: base,
            eventsub,
        },
        OAuthClient {
            id: "client-id".to_owned(),
            secret: "client-secret".to_owned(),
            redirect_url: Url::parse("https://campaigen.test/twitch/callback").unwrap(),
        },
        GrantKey::from_base64(KEY).unwrap(),
    );
    (shared, provider)
}

/// Connects the account through the fake consent and returns its grant.
async fn connected(provider: &HelixProvider) -> String {
    let consent = provider.start_connection().unwrap();
    provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
        .unwrap()
        .grant
}

#[tokio::test]
async fn the_consent_asks_for_whispers_and_lets_the_member_choose_the_account() {
    let (_, provider) = start(twitch()).await;

    let consent = provider.start_connection().unwrap();

    let query: HashMap<String, String> = consent.redirect_url.query_pairs().into_owned().collect();
    assert_eq!(consent.redirect_url.path(), "/oauth2/authorize");
    assert_eq!(query["scope"], "user:manage:whispers");
    assert_eq!(query["client_id"], "client-id");
    assert_eq!(
        query["redirect_uri"],
        "https://campaigen.test/twitch/callback"
    );
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["force_verify"], "true");
    assert_eq!(query["state"], consent.csrf_state);
}

#[tokio::test]
async fn a_finished_consent_gives_the_account_and_a_sealed_grant() {
    let (_, provider) = start(twitch()).await;
    let consent = provider.start_connection().unwrap();

    let account = provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
        .unwrap();

    assert_eq!(account.user_id, "1001");
    assert_eq!(account.login, "parabelstudio");
    assert!(!account.grant.contains(REFRESH_TOKEN));
}

#[tokio::test]
async fn a_consent_without_the_whisper_scope_connects_nothing() {
    let mut without = twitch();
    without.scope = vec!["user:read:email"];
    let (_, provider) = start(without).await;
    let consent = provider.start_connection().unwrap();

    let refused = provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await;

    assert!(refused.is_err());
}

#[tokio::test]
async fn a_whisper_goes_from_the_account_to_the_named_user_with_one_refresh() {
    let (twitch, provider) = start(twitch()).await;
    let account = provider.open("1001", &connected(&provider).await);

    account
        .whisper("yara_plays".to_owned(), "Hi Yara!".to_owned())
        .await
        .unwrap();
    account
        .whisper("yara_plays".to_owned(), "Your key: ABC-123".to_owned())
        .await
        .unwrap();

    let twitch = twitch.lock().unwrap();
    assert_eq!(twitch.refreshes, 1);
    let (query, body) = &twitch.whispers[1];
    assert_eq!(query["from_user_id"], "1001");
    assert_eq!(query["to_user_id"], "2002");
    assert_eq!(body, &json!({ "message": "Your key: ABC-123" }));
}

#[tokio::test]
async fn a_whisper_to_no_account_or_past_the_limit_is_refused_before_sending() {
    let (twitch, provider) = start(twitch()).await;
    let account = provider.open("1001", &connected(&provider).await);

    let nobody = account
        .whisper("nobody_here".to_owned(), "Hi".to_owned())
        .await;
    let too_long = account
        .whisper("yara_plays".to_owned(), "x".repeat(501))
        .await;

    assert!(
        matches!(nobody, Err(WhisperError::Refused(_))),
        "{nobody:?}"
    );
    assert!(
        matches!(too_long, Err(WhisperError::Refused(_))),
        "{too_long:?}"
    );
    assert_eq!(twitch.lock().unwrap().whispers.len(), 0);
}

#[tokio::test]
async fn a_whisper_twitch_refuses_was_not_sent_and_one_it_failed_on_may_have_been() {
    for (answer, unconfirmed) in [
        (StatusCode::BAD_REQUEST, false),
        (StatusCode::UNAUTHORIZED, false),
        (StatusCode::TOO_MANY_REQUESTS, false),
        (StatusCode::SERVICE_UNAVAILABLE, true),
    ] {
        let mut refusing = twitch();
        refusing.whisper_answer = answer;
        let (_, provider) = start(refusing).await;
        let account = provider.open("1001", &connected(&provider).await);

        let sent = account
            .whisper("yara_plays".to_owned(), "Hi".to_owned())
            .await;

        let was_unconfirmed = matches!(sent, Err(WhisperError::Unconfirmed(_)));
        let was_refused = matches!(sent, Err(WhisperError::Refused(_)));
        assert!(
            was_unconfirmed == unconfirmed && was_refused != unconfirmed,
            "{answer}: {sent:?}"
        );
    }
}

#[tokio::test]
async fn a_grant_twitch_revoked_is_reported_as_revoked() {
    let (twitch, provider) = start(twitch()).await;
    let grant = connected(&provider).await;
    twitch.lock().unwrap().refresh_refusal =
        Some((StatusCode::BAD_REQUEST, "Invalid refresh token"));

    let sent = provider
        .open("1001", &grant)
        .whisper("yara_plays".to_owned(), "Hi".to_owned())
        .await;

    assert!(matches!(sent, Err(WhisperError::Revoked)), "{sent:?}");
}

#[tokio::test]
async fn a_refresh_refused_for_the_application_does_not_revoke_the_account() {
    let (twitch, provider) = start(twitch()).await;
    let grant = connected(&provider).await;
    twitch.lock().unwrap().refresh_refusal = Some((StatusCode::BAD_REQUEST, "invalid client"));

    let sent = provider
        .open("1001", &grant)
        .whisper("yara_plays".to_owned(), "Hi".to_owned())
        .await;

    assert!(matches!(sent, Err(WhisperError::Refused(_))), "{sent:?}");
}

/// What the fake `EventSub` does on one connection, in order.
enum Step {
    Send(Value),
    Close,
}

/// A fake `EventSub`: its URL, and the listener to serve from once the
/// steps, which may name the URL, are known.
async fn eventsub_address() -> (tokio::net::TcpListener, Url) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}/ws", listener.local_addr().unwrap())).unwrap();
    (listener, url)
}

/// Serves one connection after another, each taking the next steps; a
/// connection whose steps do not close it stays open. Returns the paths
/// the connections asked for.
fn serve_eventsub(
    listener: tokio::net::TcpListener,
    connections: Vec<Vec<Step>>,
) -> Arc<Mutex<Vec<String>>> {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let asked = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&asked);
    tokio::spawn(async move {
        for steps in connections {
            let (stream, _) = listener.accept().await.unwrap();
            let record = Arc::clone(&record);
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_hdr_async(
                    stream,
                    |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                     response| {
                        record.lock().unwrap().push(request.uri().to_string());
                        Ok(response)
                    },
                )
                .await
                .unwrap();
                for step in steps {
                    match step {
                        Step::Send(frame) => {
                            socket.send(Message::text(frame.to_string())).await.unwrap();
                        }
                        Step::Close => {
                            socket.close(None).await.unwrap();
                            return;
                        }
                    }
                }
                std::future::pending::<()>().await;
            });
        }
    });
    asked
}

/// A frame of `message_type`, with `subscription` naming the
/// subscription for notifications and revocations.
fn frame(message_type: &str, subscription: Option<&str>, payload: Value) -> Value {
    let mut metadata = json!({
        "message_id": format!("{message_type}-id"),
        "message_type": message_type,
        "message_timestamp": "2026-12-20T10:15:30.123456789Z"
    });
    if let Some(subscription) = subscription {
        metadata["subscription_type"] = json!(subscription);
        metadata["subscription_version"] = json!("1");
    }
    let mut frame = json!({ "metadata": metadata });
    frame["payload"] = payload;
    frame
}

fn welcome(session: &str, keepalive: u64) -> Step {
    Step::Send(frame(
        "session_welcome",
        None,
        json!({ "session": {
            "id": session, "status": "connected", "connected_at": "2026-12-20T10:15:00Z",
            "keepalive_timeout_seconds": keepalive, "reconnect_url": null
        }}),
    ))
}

fn whispered(whisper_id: &str, text: &str) -> Step {
    Step::Send(frame(
        "notification",
        Some("user.whisper.message"),
        json!({
            "subscription": {
                "id": "sub-1", "status": "enabled", "type": "user.whisper.message",
                "version": "1", "cost": 0, "condition": { "user_id": "1001" },
                "transport": { "method": "websocket", "session_id": "session-1" },
                "created_at": "2026-12-20T10:15:00Z"
            },
            "event": {
                "from_user_id": "2002", "from_user_login": "yara_plays",
                "from_user_name": "Yara_Plays", "to_user_id": "1001",
                "to_user_login": "parabelstudio", "to_user_name": "ParabelStudio",
                "whisper_id": whisper_id, "whisper": { "text": text }
            }
        }),
    ))
}

/// Listens on a connected account until it ends; returns the whispers
/// handed over and why it ended.
async fn listened(provider: &HelixProvider) -> (Vec<ReceivedWhisper>, ListenError) {
    let account = provider.open("1001", &connected(provider).await);
    let (sender, mut received) = tokio::sync::mpsc::channel(8);
    let ended = tokio::time::timeout(Duration::from_secs(10), account.listen(sender))
        .await
        .expect("listening ends within the test");
    let mut whispers = Vec::new();
    while let Ok(whisper) = received.try_recv() {
        whispers.push(whisper);
    }
    (whispers, ended)
}

#[tokio::test]
async fn a_listening_account_subscribes_its_session_and_hands_over_whispers() {
    let (listener, url) = eventsub_address().await;
    let asked = serve_eventsub(
        listener,
        vec![vec![
            welcome("session-1", 10),
            Step::Send(frame("session_keepalive", None, json!({}))),
            whispered("w-1", "Sure, send a key!"),
            Step::Close,
        ]],
    );
    let (twitch, provider) = start_with_eventsub(twitch(), url).await;

    let (whispers, ended) = listened(&provider).await;

    assert_eq!(
        whispers,
        [ReceivedWhisper {
            whisper_id: "w-1".to_owned(),
            from_user_id: "2002".to_owned(),
            from_login: "yara_plays".to_owned(),
            body: "Sure, send a key!".to_owned(),
            sent_at: datetime!(2026-12-20 10:15:30.123456789 UTC),
        }]
    );
    assert!(matches!(ended, ListenError::Lost(_)), "{ended:?}");
    assert_eq!(
        twitch.lock().unwrap().subscriptions,
        [json!({
            "type": "user.whisper.message", "version": "1",
            "condition": { "user_id": "1001" },
            "transport": { "method": "websocket", "session_id": "session-1" }
        })]
    );
    assert_eq!(asked.lock().unwrap()[0], "/ws?keepalive_timeout_seconds=30");
}

#[tokio::test]
async fn a_reconnect_moves_to_the_new_connection_without_subscribing_again() {
    let (listener, url) = eventsub_address().await;
    let moved = Step::Send(frame(
        "session_reconnect",
        None,
        json!({ "session": {
            "id": "session-1", "status": "reconnecting", "connected_at": "2026-12-20T10:15:00Z",
            "keepalive_timeout_seconds": null, "reconnect_url": format!("{url}?moved=1")
        }}),
    ));
    let asked = serve_eventsub(
        listener,
        vec![
            vec![welcome("session-1", 10), moved],
            vec![
                welcome("session-2", 10),
                whispered("w-2", "Hello again"),
                Step::Close,
            ],
        ],
    );
    let (twitch, provider) = start_with_eventsub(twitch(), url).await;

    let (whispers, _) = listened(&provider).await;

    assert_eq!(whispers.len(), 1);
    assert_eq!(whispers[0].body, "Hello again");
    assert_eq!(twitch.lock().unwrap().subscriptions.len(), 1);
    assert_eq!(asked.lock().unwrap()[1], "/ws?moved=1");
}

#[tokio::test]
async fn a_subscription_twitch_revoked_ends_listening_as_revoked() {
    let (listener, url) = eventsub_address().await;
    serve_eventsub(
        listener,
        vec![vec![
            welcome("session-1", 10),
            Step::Send(frame(
                "revocation",
                Some("user.whisper.message"),
                json!({ "subscription": {
                    "id": "sub-1", "status": "authorization_revoked",
                    "type": "user.whisper.message", "version": "1", "cost": 0,
                    "condition": { "user_id": "1001" },
                    "transport": { "method": "websocket", "session_id": "session-1" },
                    "created_at": "2026-12-20T10:15:00Z"
                }}),
            )),
        ]],
    );
    let (_, provider) = start_with_eventsub(twitch(), url).await;

    let (_, ended) = listened(&provider).await;

    assert!(matches!(ended, ListenError::Revoked), "{ended:?}");
}

#[tokio::test]
async fn a_connection_silent_past_its_keepalive_is_taken_as_lost() {
    let (listener, url) = eventsub_address().await;
    serve_eventsub(listener, vec![vec![welcome("session-1", 1)]]);
    let (_, provider) = start_with_eventsub(twitch(), url).await;

    let (_, ended) = listened(&provider).await;

    assert!(matches!(ended, ListenError::Lost(_)), "{ended:?}");
}

#[tokio::test]
async fn whispers_the_old_connection_delivers_during_a_reconnect_are_kept() {
    let (listener, url) = eventsub_address().await;
    let moved = Step::Send(frame(
        "session_reconnect",
        None,
        json!({ "session": {
            "id": "session-1", "status": "reconnecting", "connected_at": "2026-12-20T10:15:00Z",
            "keepalive_timeout_seconds": null, "reconnect_url": url.to_string()
        }}),
    ));
    serve_eventsub(
        listener,
        vec![
            vec![
                welcome("session-1", 10),
                moved,
                whispered("w-1", "Still here"),
                Step::Close,
            ],
            vec![
                welcome("session-2", 10),
                whispered("w-2", "Moved"),
                Step::Close,
            ],
        ],
    );
    let (_, provider) = start_with_eventsub(twitch(), url).await;

    let (whispers, _) = listened(&provider).await;

    let bodies: Vec<&str> = whispers
        .iter()
        .map(|whisper| whisper.body.as_str())
        .collect();
    assert_eq!(bodies, ["Still here", "Moved"]);
}
