//! The Twitch provider against a fake Twitch on localhost, answering in the
//! shapes Twitch's OAuth and Helix documentation gives.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use campaigen_server::channels::grant::{GrantKey, OAuthClient};
use campaigen_server::channels::helix::{HelixProvider, TwitchEndpoints};
use campaigen_server::channels::twitch::{TwitchProvider, WhisperError};
use serde_json::{Value, json};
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
}

type Shared = Arc<Mutex<Twitch>>;

fn twitch() -> Twitch {
    Twitch {
        scope: vec!["user:manage:whispers"],
        refresh_refusal: None,
        whisper_answer: StatusCode::NO_CONTENT,
        refreshes: 0,
        whispers: Vec::new(),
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

async fn start(twitch: Twitch) -> (Shared, HelixProvider) {
    let shared = Arc::new(Mutex::new(twitch));
    let router = Router::new()
        .route("/oauth2/token", post(token))
        .route("/oauth2/validate", get(validate))
        .route("/helix/users", get(users))
        .route("/helix/whispers", post(whispers))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let provider = HelixProvider::new(
        reqwest::Client::new(),
        TwitchEndpoints {
            id: base.clone(),
            api: base,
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
