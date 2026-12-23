//! The Gmail provider against a fake Google on localhost: its OAuth token
//! endpoint, answering in the documented shapes, and Gmail's profile and
//! send endpoints.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use campaigen_server::channels::google::{GmailProvider, GoogleEndpoints};
use campaigen_server::channels::google_consent::ConsentEndpoints;
use campaigen_server::channels::grant::{GrantKey, OAuthClient};
use campaigen_server::channels::mail::{MailProvider, MailboxError, OutgoingMail};
use serde_json::json;
use url::Url;

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const OTHER_KEY: &str = "HxwdHh8AAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRo=";
const REFRESH_TOKEN: &str = "1//refresh-token-from-consent";
const BOTH_SCOPES: &str =
    "https://www.googleapis.com/auth/gmail.send https://www.googleapis.com/auth/gmail.readonly";

/// What the fake Google grants, and what it was asked.
struct Google {
    scope: &'static str,
    revoked: bool,
    exchanges: Vec<HashMap<String, String>>,
    refreshes: usize,
    bearers: Vec<String>,
}

type Shared = Arc<Mutex<Google>>;

fn google(scope: &'static str) -> Google {
    Google {
        scope,
        revoked: false,
        exchanges: Vec::new(),
        refreshes: 0,
        bearers: Vec::new(),
    }
}

async fn token(
    State(google): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let mut google = google.lock().unwrap();
    assert_eq!(form["client_id"], "client-id");
    assert_eq!(form["client_secret"], "client-secret");
    match form["grant_type"].as_str() {
        "authorization_code" => {
            google.exchanges.push(form);
            Json(json!({
                "access_token": "access-from-consent", "expires_in": 3599,
                "refresh_token": REFRESH_TOKEN, "scope": google.scope, "token_type": "Bearer"
            }))
            .into_response()
        }
        "refresh_token" => {
            assert_eq!(form["refresh_token"], REFRESH_TOKEN);
            if google.revoked {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_grant", "error_description": "Token has been expired or revoked." })),
                )
                    .into_response();
            }
            google.refreshes += 1;
            Json(json!({
                "access_token": format!("access-{}", google.refreshes), "expires_in": 3599,
                "scope": google.scope, "token_type": "Bearer"
            }))
            .into_response()
        }
        other => panic!("unexpected grant type {other}"),
    }
}

fn bearer(headers: &HeaderMap) -> String {
    headers["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned()
}

async fn profile(headers: HeaderMap) -> Json<serde_json::Value> {
    assert_eq!(bearer(&headers), "access-from-consent");
    Json(json!({ "emailAddress": "Studio@Parabel.test", "historyId": "1" }))
}

async fn send(State(google): State<Shared>, headers: HeaderMap) -> Json<serde_json::Value> {
    google.lock().unwrap().bearers.push(bearer(&headers));
    Json(json!({ "id": "sent-1", "threadId": "t", "labelIds": ["SENT"] }))
}

async fn start(google: Google, key: &str) -> (Shared, GmailProvider) {
    let shared = Arc::new(Mutex::new(google));
    let router = Router::new()
        .route("/token", post(token))
        .route("/gmail/v1/users/me/profile", get(profile))
        .route("/gmail/v1/users/me/messages/send", post(send))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let provider = GmailProvider::new(
        reqwest::Client::new(),
        GoogleEndpoints {
            consent: ConsentEndpoints {
                authorization: Url::parse("https://accounts.test/auth").unwrap(),
                token: base.join("token").unwrap(),
            },
            gmail_api: base,
        },
        OAuthClient {
            id: "client-id".to_owned(),
            secret: "client-secret".to_owned(),
            redirect_url: Url::parse("https://campaigen.test/mail/callback").unwrap(),
        },
        GrantKey::from_base64(key).unwrap(),
    );
    (shared, provider)
}

fn outgoing() -> OutgoingMail {
    OutgoingMail {
        to: "yara@example.com".to_owned(),
        subject: "Hi".to_owned(),
        body: "Hello".to_owned(),
    }
}

#[tokio::test]
async fn the_consent_asks_for_reading_and_sending_mail_offline_with_pkce() {
    let (_, provider) = start(google(BOTH_SCOPES), KEY).await;

    let consent = provider.start_connection().unwrap();

    let query: HashMap<String, String> = consent.redirect_url.query_pairs().into_owned().collect();
    assert!(
        consent
            .redirect_url
            .as_str()
            .starts_with("https://accounts.test/auth?")
    );
    let mut scopes: Vec<&str> = query["scope"].split(' ').collect();
    scopes.sort_unstable();
    assert_eq!(
        scopes,
        [
            "https://www.googleapis.com/auth/gmail.readonly",
            "https://www.googleapis.com/auth/gmail.send"
        ]
    );
    assert_eq!(query["client_id"], "client-id");
    assert_eq!(
        query["redirect_uri"],
        "https://campaigen.test/mail/callback"
    );
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["access_type"], "offline");
    assert_eq!(query["prompt"], "consent");
    assert_eq!(query["state"], consent.csrf_state);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["code_challenge"].len(),
        43,
        "a base64url SHA-256 digest"
    );
}

#[tokio::test]
async fn a_finished_consent_gives_the_gmail_address_and_a_sealed_grant() {
    let (google, provider) = start(google(BOTH_SCOPES), KEY).await;
    let consent = provider.start_connection().unwrap();

    let connected = provider
        .finish_connection("the-code".to_owned(), consent.secret.clone())
        .await
        .unwrap();

    assert_eq!(connected.address.as_str(), "studio@parabel.test");
    assert!(!connected.grant.contains(REFRESH_TOKEN));
    let google = google.lock().unwrap();
    let exchange = &google.exchanges[0];
    assert_eq!(exchange["code"], "the-code");
    assert_eq!(exchange["code_verifier"], consent.secret);
    assert_eq!(
        exchange["redirect_uri"],
        "https://campaigen.test/mail/callback"
    );
}

#[tokio::test]
async fn a_consent_without_both_scopes_connects_nothing() {
    let (_, provider) = start(
        google("https://www.googleapis.com/auth/gmail.readonly"),
        KEY,
    )
    .await;
    let consent = provider.start_connection().unwrap();

    let refused = provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await;

    assert!(refused.is_err());
}

#[tokio::test]
async fn an_opened_mailbox_refreshes_its_access_once_and_uses_it() {
    let (google, provider) = start(google(BOTH_SCOPES), KEY).await;
    let consent = provider.start_connection().unwrap();
    let connected = provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
        .unwrap();
    let mailbox = provider.open(connected.address.as_str(), &connected.grant);

    mailbox.send(outgoing()).await.unwrap();
    mailbox.send(outgoing()).await.unwrap();

    let google = google.lock().unwrap();
    assert_eq!(google.refreshes, 1);
    assert_eq!(google.bearers, ["access-1", "access-1"]);
}

#[tokio::test]
async fn a_grant_google_revoked_is_reported_as_revoked() {
    let (google, provider) = start(google(BOTH_SCOPES), KEY).await;
    let consent = provider.start_connection().unwrap();
    let connected = provider
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
        .unwrap();
    google.lock().unwrap().revoked = true;

    let sent = provider
        .open(connected.address.as_str(), &connected.grant)
        .send(outgoing())
        .await;

    assert!(matches!(sent, Err(MailboxError::Revoked)), "{sent:?}");
    assert_eq!(google.lock().unwrap().bearers, Vec::<String>::new());
}

#[tokio::test]
async fn a_grant_sealed_with_another_key_is_reported_as_revoked() {
    let (_, sealing) = start(google(BOTH_SCOPES), OTHER_KEY).await;
    let consent = sealing.start_connection().unwrap();
    let connected = sealing
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
        .unwrap();
    let (google, provider) = start(google(BOTH_SCOPES), KEY).await;

    let sent = provider
        .open(connected.address.as_str(), &connected.grant)
        .send(outgoing())
        .await;

    assert!(matches!(sent, Err(MailboxError::Revoked)), "{sent:?}");
    assert_eq!(google.lock().unwrap().refreshes, 0);
}
