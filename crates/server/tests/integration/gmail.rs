//! The Gmail mailbox against a fake Gmail API on localhost, which answers in
//! the shapes the Gmail REST API documents and serves the mail in
//! `tests/fixtures/gmail`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use campaigen_server::channels::gmail::{AccessTokens, GmailMailbox, TokenFuture};
use campaigen_server::channels::mail::{MailPage, Mailbox, MailboxError, OutgoingMail};
use mailparse::MailHeaderMap;
use serde_json::{Value, json};
use time::macros::datetime;
use url::Url;

const STUDIO: &str = "studio@parabel.test";
const TOKEN: &str = "test-access-token";

struct FixedToken;

impl AccessTokens for FixedToken {
    fn access_token(&self) -> TokenFuture<'_> {
        Box::pin(async { Ok(TOKEN.to_owned()) })
    }
}

/// What the fake Gmail account holds, and what it was asked.
struct Account {
    /// The history id the profile reports.
    history_id: String,
    /// The pages of the mail list, as message ids.
    list_pages: Vec<Vec<&'static str>>,
    /// Message ids added since the profile's history id, with their labels;
    /// `None` when Gmail no longer keeps that history.
    history: Option<Vec<(&'static str, &'static str)>>,
    /// The history id after the history above.
    latest_history_id: String,
    /// Each message's fixture file and the time Gmail received it.
    messages: HashMap<&'static str, (&'static str, &'static str)>,
    list_queries: Vec<String>,
    history_starts: Vec<String>,
    sent: Vec<String>,
    send_answer: StatusCode,
}

type Shared = Arc<Mutex<Account>>;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("tests/fixtures/gmail/{name}.eml")).unwrap()
}

fn account() -> Account {
    Account {
        history_id: "100".to_owned(),
        list_pages: vec![vec!["m1"], vec!["m2"]],
        history: Some(vec![("m3", "SENT"), ("d1", "DRAFT")]),
        latest_history_id: "105".to_owned(),
        messages: HashMap::from([
            ("m1", ("m1", "1796058240000")),
            ("m2", ("m2", "1796117400000")),
            ("m3", ("m3", "1796205600000")),
            ("m4", ("m4", "1796292000000")),
            ("d1", ("m3", "1796205600000")),
            ("broken", ("m3", "yesterday")),
        ]),
        list_queries: Vec::new(),
        history_starts: Vec::new(),
        sent: Vec::new(),
        send_answer: StatusCode::OK,
    }
}

fn authorised(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {TOKEN}"))
}

async fn profile(State(account): State<Shared>, headers: HeaderMap) -> Response {
    assert!(authorised(&headers));
    let account = account.lock().unwrap();
    Json(json!({
        "emailAddress": STUDIO, "messagesTotal": 3, "threadsTotal": 3,
        "historyId": account.history_id
    }))
    .into_response()
}

async fn list(
    State(account): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    assert!(authorised(&headers));
    let mut account = account.lock().unwrap();
    account.list_queries.push(query["q"].clone());
    let page: usize = query
        .get("pageToken")
        .map_or(0, |token| token.parse().unwrap());
    let messages: Vec<Value> = account.list_pages[page]
        .iter()
        .map(|id| json!({ "id": id, "threadId": format!("t-{id}") }))
        .collect();
    let mut body = json!({ "messages": messages, "resultSizeEstimate": messages.len() });
    if page + 1 < account.list_pages.len() {
        body["nextPageToken"] = json!((page + 1).to_string());
    }
    Json(body).into_response()
}

async fn message(
    State(account): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    assert!(authorised(&headers));
    assert_eq!(query["format"], "raw");
    let account = account.lock().unwrap();
    let Some((file, received)) = account.messages.get(id.as_str()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Json(json!({
        "id": id, "threadId": format!("t-{id}"), "labelIds": ["INBOX"],
        "snippet": "", "historyId": "99", "internalDate": received,
        "sizeEstimate": 1000, "raw": URL_SAFE.encode(fixture(file))
    }))
    .into_response()
}

async fn history(
    State(account): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    assert!(authorised(&headers));
    assert_eq!(query["historyTypes"], "messageAdded");
    let mut account = account.lock().unwrap();
    account.history_starts.push(query["startHistoryId"].clone());
    let Some(added) = account.history.clone() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": { "code": 404, "message": "Requested entity was not found." } })),
        )
            .into_response();
    };
    let records: Vec<Value> = added
        .iter()
        .map(|(id, label)| {
            json!({
                "id": "101",
                "messages": [{ "id": id, "threadId": format!("t-{id}") }],
                "messagesAdded": [{ "message": {
                    "id": id, "threadId": format!("t-{id}"), "labelIds": [label]
                } }]
            })
        })
        .collect();
    Json(json!({ "history": records, "historyId": account.latest_history_id })).into_response()
}

async fn send(
    State(account): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    assert!(authorised(&headers));
    let mut account = account.lock().unwrap();
    account.sent.push(body["raw"].as_str().unwrap().to_owned());
    if account.send_answer == StatusCode::OK {
        Json(json!({ "id": "sent-1", "threadId": "t-sent", "labelIds": ["SENT"] })).into_response()
    } else {
        (
            account.send_answer,
            Json(json!({ "error": { "code": account.send_answer.as_u16(), "message": "no" } })),
        )
            .into_response()
    }
}

/// Starts the fake Gmail and returns the account it serves and a mailbox
/// on it.
async fn gmail(account: Account) -> (Shared, GmailMailbox) {
    let shared = Arc::new(Mutex::new(account));
    let router = Router::new()
        .route("/gmail/v1/users/me/profile", get(profile))
        .route("/gmail/v1/users/me/messages", get(list))
        .route("/gmail/v1/users/me/messages/{id}", get(message))
        .route("/gmail/v1/users/me/history", get(history))
        .route("/gmail/v1/users/me/messages/send", post(send))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mailbox = GmailMailbox::new(
        reqwest::Client::new(),
        Url::parse(&format!("http://{address}/")).unwrap(),
        STUDIO.to_owned(),
        Arc::new(FixedToken),
    );
    (shared, mailbox)
}

fn ids(page: &MailPage) -> Vec<&str> {
    page.mail
        .iter()
        .map(|mail| mail.provider_id.as_str())
        .collect()
}

#[tokio::test]
async fn the_first_fetches_import_the_last_year_page_by_page_then_follow_the_history() {
    let (account, mailbox) = gmail(account()).await;

    let first = mailbox.fetch(None).await.unwrap();
    let second = mailbox
        .fetch(Some(first.next_cursor.clone()))
        .await
        .unwrap();
    let third = mailbox
        .fetch(Some(second.next_cursor.clone()))
        .await
        .unwrap();
    mailbox
        .fetch(Some(third.next_cursor.clone()))
        .await
        .unwrap();

    assert_eq!((ids(&first), first.more), (vec!["m1"], true));
    assert_eq!((ids(&second), second.more), (vec!["m2"], true));
    assert_eq!((ids(&third), third.more), (vec!["m3"], false));
    let account = account.lock().unwrap();
    assert!(
        account.list_queries[0].contains("newer_than:365d"),
        "{:?}",
        account.list_queries
    );
    assert_eq!(account.history_starts, ["100", "105"]);
}

#[tokio::test]
async fn a_mail_is_read_from_its_headers_and_its_plain_text() {
    let (_, mailbox) = gmail(account()).await;

    let page = mailbox.fetch(None).await.unwrap();

    let mail = &page.mail[0];
    assert_eq!(mail.from, "Yara@Example.com");
    assert_eq!(
        mail.to,
        [
            "studio@parabel.test",
            "alva@example.com",
            "agent@agency.example"
        ]
    );
    assert_eq!(mail.subject, "Demo key för my stream");
    assert_eq!(
        mail.body,
        "Hi! Could I get a key for the demo? I stream roguelikes three nights a week.\n\nYara"
    );
    assert_eq!(mail.sent_at, datetime!(2026-11-30 17:04 UTC));
}

#[tokio::test]
async fn a_mail_with_only_html_is_read_as_its_text() {
    let mut only_html = account();
    only_html.list_pages = vec![vec!["m2"]];
    let (_, mailbox) = gmail(only_html).await;

    let page = mailbox.fetch(None).await.unwrap();

    let lines: Vec<&str> = page.mail[0]
        .body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines, ["Streaming on Friday & Saturday.", "Alva"]);
}

#[tokio::test]
async fn history_gmail_no_longer_keeps_starts_the_import_again() {
    let mut forgotten = account();
    forgotten.history = None;
    let (account, mailbox) = gmail(forgotten).await;
    let import_done = mailbox
        .fetch(Some(
            r#"{"phase":"history","history_id":"7","page":null}"#.to_owned(),
        ))
        .await
        .unwrap();

    let restarted = mailbox
        .fetch(Some(import_done.next_cursor.clone()))
        .await
        .unwrap();

    assert!(import_done.mail.is_empty() && import_done.more);
    assert_eq!(ids(&restarted), ["m1"]);
    assert_eq!(account.lock().unwrap().history_starts, ["7"]);
}

#[tokio::test]
async fn a_sent_mail_reaches_gmail_as_plain_text_from_the_mailbox() {
    let (account, mailbox) = gmail(account()).await;
    let outgoing = OutgoingMail {
        to: "yara@example.com".to_owned(),
        subject: "Din nyckel".to_owned(),
        body: "Hej Yara,\nhär är nyckeln: ABC-123.".to_owned(),
    };

    let id = mailbox.send(outgoing.clone()).await.unwrap();

    assert_eq!(id, "sent-1");
    let sent = account.lock().unwrap().sent[0].clone();
    let raw = URL_SAFE_NO_PAD.decode(sent).unwrap();
    let parsed = mailparse::parse_mail(&raw).unwrap();
    let header = |name: &str| parsed.headers.get_first_value(name).unwrap();
    assert_eq!(header("From"), STUDIO);
    assert_eq!(header("To"), outgoing.to);
    assert_eq!(header("Subject"), outgoing.subject);
    assert_eq!(parsed.get_body().unwrap(), outgoing.body);
}

#[tokio::test]
async fn a_send_gmail_refuses_was_not_sent_and_one_it_failed_on_may_have_been() {
    let cases = [
        (StatusCode::BAD_REQUEST, "provider"),
        (StatusCode::UNAUTHORIZED, "provider"),
        (StatusCode::INTERNAL_SERVER_ERROR, "unconfirmed"),
        (StatusCode::SERVICE_UNAVAILABLE, "unconfirmed"),
    ];
    for (answer, expected) in cases {
        let mut refusing = account();
        refusing.send_answer = answer;
        let (_, mailbox) = gmail(refusing).await;
        let outgoing = OutgoingMail {
            to: "yara@example.com".to_owned(),
            subject: "Hi".to_owned(),
            body: "Hello".to_owned(),
        };

        let error = mailbox.send(outgoing).await.unwrap_err();

        let kind = match error {
            MailboxError::Provider(_) => "provider",
            MailboxError::Revoked => "revoked",
            MailboxError::Unconfirmed(_) => "unconfirmed",
        };
        assert_eq!(kind, expected, "{answer}");
    }
}

#[tokio::test]
async fn a_sender_is_read_correctly_when_their_encoded_name_holds_a_comma() {
    let mut encoded = account();
    encoded.list_pages = vec![vec!["m4"]];
    let (_, mailbox) = gmail(encoded).await;

    let page = mailbox.fetch(None).await.unwrap();

    assert_eq!(page.mail[0].from, "yara@example.com");
}

#[tokio::test]
async fn a_message_that_cannot_be_read_is_skipped_so_the_sync_moves_on() {
    let mut broken = account();
    broken.list_pages = vec![vec!["broken", "m1"]];
    let (_, mailbox) = gmail(broken).await;

    let page = mailbox.fetch(None).await.unwrap();

    assert_eq!(ids(&page), ["m1"]);
}

#[tokio::test]
async fn a_mail_to_anything_but_one_address_is_not_sent() {
    let (account, mailbox) = gmail(account()).await;
    let outgoing = OutgoingMail {
        to: String::new(),
        subject: "Hi".to_owned(),
        body: "Hello".to_owned(),
    };

    for to in [
        "yara@example.com, someone@else.test",
        "yara@example.com\r\nBcc: someone@else.test",
        "Yara <yara@example.com>",
    ] {
        let error = mailbox
            .send(OutgoingMail {
                to: to.to_owned(),
                ..outgoing.clone()
            })
            .await
            .unwrap_err();

        assert!(
            matches!(error, MailboxError::Provider(_)),
            "{to}: {error:?}"
        );
    }
    assert_eq!(account.lock().unwrap().sent, Vec::<String>::new());
}
