//! Connecting a mailbox through the mail provider's consent screen.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use campaigen_server::accounts::{self, Email};
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::channels::mail::{ConnectedMailbox, ConnectionFuture, MailProvider, Mailbox};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response, cookie_value};
use url::Url;

const PARABEL: &str = "Parabel Game Studio";
const COOKIE: &str = "campaigen_mail_connection";

/// A provider whose consent grants the mailbox named by the code; the code
/// `refuse` stands for a consent the provider does not accept.
#[derive(Default)]
struct ConsentingProvider {
    started: AtomicUsize,
}

impl MailProvider for ConsentingProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        let n = self.started.fetch_add(1, Ordering::SeqCst);
        let csrf_state = format!("state-{n}");
        Ok(ConnectionStart {
            redirect_url: Url::parse(&format!("https://consent.test/?state={csrf_state}")).unwrap(),
            secret: format!("verifier-{n}"),
            csrf_state,
        })
    }

    fn finish_connection(&self, code: String, secret: String) -> ConnectionFuture<'_> {
        Box::pin(async move {
            assert!(secret.starts_with("verifier-"), "{secret}");
            if code == "refuse" {
                return Err(ConnectionError("the consent was refused".to_owned()));
            }
            Ok(ConnectedMailbox {
                address: Email::parse(&code).unwrap(),
                grant: format!("grant-from-{secret}"),
            })
        })
    }

    fn open(&self, _address: &str, _grant: &str) -> Box<dyn Mailbox> {
        unreachable!("connecting opens no mailbox")
    }
}

struct Studio {
    member: Member,
    parabel: String,
    organisation_id: String,
}

async fn studio(db: &PgPool) -> Studio {
    let member = Member::with_mail(db, &[PARABEL], Arc::new(ConsentingProvider::default())).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap().to_owned();
    Studio {
        member,
        parabel,
        organisation_id,
    }
}

impl Studio {
    async fn start(&self) -> Response {
        self.member
            .navigate(&format!("/mail/connect/{}", self.organisation_id), &[])
            .await
    }

    /// Starts a connection and returns the state the provider sends back.
    async fn started(&self) -> String {
        cookie_value(&self.start().await, COOKIE).unwrap()
    }

    async fn come_back(&self, state: &str, code: Option<&str>, cookie: Option<&str>) -> Response {
        let uri = match code {
            Some(code) => format!("/mail/callback?state={state}&code={code}"),
            None => format!("/mail/callback?state={state}"),
        };
        let cookies: Vec<(&str, &str)> = cookie.map(|value| (COOKIE, value)).into_iter().collect();
        self.member.navigate(&uri, &cookies).await
    }

    async fn mailboxes(&self) -> Value {
        self.member
            .call("GET", &format!("{}/mailboxes", self.parabel), None)
            .await
            .body
    }

    fn page(&self, outcome: &str) -> String {
        format!("/o/{}/contacts?mailbox={outcome}", self.organisation_id)
    }
}

#[sqlx::test]
async fn a_member_connects_a_mailbox_through_the_providers_consent(db: PgPool) {
    let studio = studio(&db).await;

    let start = studio.start().await;
    let state = cookie_value(&start, COOKIE).unwrap();
    let back = studio
        .come_back(&state, Some("studio@parabel.test"), Some(&state))
        .await;

    assert_eq!(start.status, StatusCode::SEE_OTHER);
    assert_eq!(
        start.location.as_deref(),
        Some(format!("https://consent.test/?state={state}").as_str())
    );
    assert_eq!(back.location, Some(studio.page("connected")));
    let mailboxes = studio.mailboxes().await;
    assert_eq!(mailboxes[0]["address"], "studio@parabel.test");
    assert_eq!(mailboxes[0]["needs_reconnect"], false);
    let grant: String = sqlx::query_scalar("select access_grant from mailboxes")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(grant, "grant-from-verifier-0");
}

#[sqlx::test]
async fn a_return_to_another_browser_than_the_one_that_started_connects_nothing(db: PgPool) {
    let studio = studio(&db).await;
    let state = studio.started().await;

    let without_cookie = studio
        .come_back(&state, Some("studio@parabel.test"), None)
        .await;
    let other_cookie = studio
        .come_back(&state, Some("studio@parabel.test"), Some("state-other"))
        .await;

    assert_eq!(without_cookie.location.as_deref(), Some("/?mailbox=failed"));
    assert_eq!(other_cookie.location.as_deref(), Some("/?mailbox=failed"));
    assert_eq!(studio.mailboxes().await, json!([]));
}

#[sqlx::test]
async fn a_started_connection_finishes_once(db: PgPool) {
    let studio = studio(&db).await;
    let state = studio.started().await;
    studio
        .come_back(&state, Some("studio@parabel.test"), Some(&state))
        .await;

    let replayed = studio
        .come_back(&state, Some("other@parabel.test"), Some(&state))
        .await;

    assert_eq!(replayed.location.as_deref(), Some("/?mailbox=failed"));
    assert_eq!(studio.mailboxes().await.as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn a_cancelled_or_refused_consent_connects_nothing_and_says_so(db: PgPool) {
    let studio = studio(&db).await;
    let cancelled_state = studio.started().await;
    let refused_state = studio.started().await;

    let cancelled = studio
        .come_back(&cancelled_state, None, Some(&cancelled_state))
        .await;
    let refused = studio
        .come_back(&refused_state, Some("refuse"), Some(&refused_state))
        .await;

    assert_eq!(cancelled.location, Some(studio.page("cancelled")));
    assert_eq!(refused.location, Some(studio.page("failed")));
    assert_eq!(studio.mailboxes().await, json!([]));
}

#[sqlx::test]
async fn connecting_a_mailbox_again_replaces_its_access(db: PgPool) {
    let studio = studio(&db).await;
    for _ in 0..2 {
        let state = studio.started().await;
        studio
            .come_back(&state, Some("studio@parabel.test"), Some(&state))
            .await;
    }

    let grants: Vec<String> = sqlx::query_scalar("select access_grant from mailboxes")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(grants, ["grant-from-verifier-1"]);
}

#[sqlx::test]
async fn a_mailbox_cannot_be_connected_to_an_organisation_the_member_is_not_in(db: PgPool) {
    let studio = studio(&db).await;
    let norclin = accounts::create_organisation(&db, "Norclin").await.unwrap();

    let start = studio
        .member
        .navigate(&format!("/mail/connect/{}", norclin.id), &[])
        .await;

    assert_eq!(start.status, StatusCode::NOT_FOUND);
    assert_eq!(cookie_value(&start, COOKIE), None);
}

#[sqlx::test]
async fn a_server_without_a_mail_provider_says_connecting_is_unavailable(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();

    let start = member
        .navigate(&format!("/mail/connect/{organisation_id}"), &[])
        .await;

    assert_eq!(
        start.location,
        Some(format!("/o/{organisation_id}/contacts?mailbox=unavailable"))
    );
}
