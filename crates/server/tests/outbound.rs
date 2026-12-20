mod support;

use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use campaigen_server::accounts::Email;
use campaigen_server::channels::mail::{
    self, ConnectedMailbox, ConnectionFuture, FetchedMail, MailPage, MailProvider, Mailbox,
    MailboxError, MailboxFuture, OutgoingMail, SendFuture,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const STUDIO: &str = "studio@parabel.test";

/// A provider whose mailboxes record what they send. While `failing` holds
/// a reason, every send fails with it. Sends take a moment, so two
/// approvals of one draft overlap.
#[derive(Default)]
struct RecordingProvider {
    sent: Mutex<Vec<OutgoingMail>>,
    failing: Mutex<Option<MailboxError>>,
}

/// The provider as the server holds it, sharing the record with the test.
struct Recording(Arc<RecordingProvider>);

struct RecordingMailbox(Arc<RecordingProvider>);

impl MailProvider for Recording {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("the outbound tests connect mailboxes directly")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> ConnectionFuture<'_> {
        unreachable!("the outbound tests connect mailboxes directly")
    }

    fn open(&self, address: &str, grant: &str) -> Box<dyn Mailbox> {
        assert_eq!(address, STUDIO);
        assert_eq!(grant, connected(STUDIO).grant);
        Box::new(RecordingMailbox(Arc::clone(&self.0)))
    }
}

impl Mailbox for RecordingMailbox {
    fn fetch(&self, _cursor: Option<String>) -> MailboxFuture<'_> {
        unreachable!("the outbound tests fetch through FetchOnce")
    }

    fn send(&self, outgoing: OutgoingMail) -> SendFuture<'_> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(error) = self.0.failing.lock().unwrap().take() {
                return Err(error);
            }
            let mut sent = self.0.sent.lock().unwrap();
            sent.push(outgoing);
            Ok(format!("sent-{}", sent.len()))
        })
    }
}

/// A mailbox that fetches one fixed page.
struct FetchOnce(Vec<FetchedMail>);

impl Mailbox for FetchOnce {
    fn fetch(&self, _cursor: Option<String>) -> MailboxFuture<'_> {
        let page = MailPage {
            mail: self.0.clone(),
            next_cursor: "1".to_owned(),
            more: false,
        };
        Box::pin(async move { Ok(page) })
    }

    fn send(&self, _mail: OutgoingMail) -> SendFuture<'_> {
        unreachable!("only fetches")
    }
}

struct Studio {
    member: Member,
    provider: Arc<RecordingProvider>,
    parabel: String,
    organisation_id: Uuid,
    mailbox_id: Uuid,
    yara: String,
}

async fn studio(db: &PgPool) -> Studio {
    let provider = Arc::new(RecordingProvider::default());
    let member =
        Member::with_mail(db, &[PARABEL], Arc::new(Recording(Arc::clone(&provider)))).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id: Uuid = parabel.rsplit('/').next().unwrap().parse().unwrap();
    let mailbox_id = mail::connect_mailbox(db, organisation_id, &connected(STUDIO))
        .await
        .unwrap();
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [
            { "channel": "email", "handle": "yara@example.com" },
            { "channel": "twitch", "handle": "yara_plays" }
        ]
    });
    let created = member
        .call("POST", &format!("{parabel}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let yara = created.body["id"].as_str().unwrap().to_owned();
    Studio {
        member,
        provider,
        parabel,
        organisation_id,
        mailbox_id,
        yara,
    }
}

impl Studio {
    fn draft(&self, to: &str, body: &str) -> Value {
        json!({ "mailbox_id": self.mailbox_id, "to": to, "subject": "Demo keys", "body": body })
    }

    async fn write(&self, input: Value) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/parties/{}/mail-drafts", self.parabel, self.yara),
                Some(input),
            )
            .await
    }

    /// Writes a draft to Yara and returns its id.
    async fn written(&self, body: &str) -> String {
        let response = self.write(self.draft("Yara@Example.com", body)).await;
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
        response.body.as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn send(&self, draft: &str) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/mail-drafts/{draft}/send", self.parabel),
                None,
            )
            .await
    }

    async fn drafts(&self) -> Vec<Value> {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{}/mail-drafts", self.parabel, self.yara),
                None,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body.as_array().unwrap().clone()
    }

    async fn conversation(&self) -> Vec<Value> {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{}/messages", self.parabel, self.yara),
                None,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body.as_array().unwrap().clone()
    }

    fn sent(&self) -> Vec<OutgoingMail> {
        self.provider.sent.lock().unwrap().clone()
    }
}

#[sqlx::test]
async fn a_draft_is_not_sent_until_it_is_approved(db: PgPool) {
    let studio = studio(&db).await;

    studio.written("Here is your key.").await;

    assert_eq!(studio.sent(), Vec::<OutgoingMail>::new());
    let drafts = studio.drafts().await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0]["status"], "awaiting_approval");
    assert_eq!(drafts[0]["to"], "yara@example.com");
    assert_eq!(drafts[0]["from"], STUDIO);
    assert_eq!(studio.conversation().await, Vec::<Value>::new());
}

#[sqlx::test]
async fn an_approved_draft_is_sent_and_joins_the_conversation(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;

    let response = studio.send(&draft).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(
        studio.sent(),
        [OutgoingMail {
            to: "yara@example.com".to_owned(),
            subject: "Demo keys".to_owned(),
            body: "Here is your key.".to_owned(),
        }]
    );
    assert_eq!(response.body["drafts"], json!([]));
    let messages = response.body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["direction"], "outbound");
    assert_eq!(messages[0]["body"], "Here is your key.");
    assert_eq!(
        messages[0]["source"],
        json!({ "kind": "mail", "subject": "Demo keys" })
    );
}

#[sqlx::test]
async fn a_draft_approved_twice_at_once_is_sent_once(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Only once, please.").await;

    let (first, second) = tokio::join!(studio.send(&draft), studio.send(&draft));

    let mut statuses = [first.status, second.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(studio.sent().len(), 1);
    assert_eq!(studio.send(&draft).await.status, StatusCode::CONFLICT);
    assert_eq!(studio.sent().len(), 1);
}

#[sqlx::test]
async fn a_failed_send_keeps_the_draft_with_the_reason_until_it_is_sent_again(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    *studio.provider.failing.lock().unwrap() =
        Some(MailboxError::Provider("quota exceeded".to_owned()));

    let failed = studio.send(&draft).await;

    assert_eq!(failed.status, StatusCode::BAD_GATEWAY, "{}", failed.body);
    let drafts = studio.drafts().await;
    assert_eq!(drafts[0]["status"], "failed");
    assert!(
        drafts[0]["failure"]
            .as_str()
            .unwrap()
            .contains("quota exceeded"),
        "{drafts:?}"
    );
    assert_eq!(studio.conversation().await, Vec::<Value>::new());

    let retried = studio.send(&draft).await;

    assert_eq!(retried.status, StatusCode::OK, "{}", retried.body);
    assert_eq!(studio.sent().len(), 1);
}

#[sqlx::test]
async fn a_send_the_provider_says_was_revoked_marks_the_mailbox_to_connect_again(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    *studio.provider.failing.lock().unwrap() = Some(MailboxError::Revoked);

    studio.send(&draft).await;

    let mailboxes = studio
        .member
        .call("GET", &format!("{}/mailboxes", studio.parabel), None)
        .await;
    assert_eq!(
        mailboxes.body[0]["needs_reconnect"], true,
        "{}",
        mailboxes.body
    );
    assert_eq!(studio.drafts().await[0]["status"], "failed");
}

#[sqlx::test]
async fn a_draft_goes_only_to_an_email_address_of_its_contact(db: PgPool) {
    let studio = studio(&db).await;

    for to in ["someone@else.test", "yara_plays"] {
        let response = studio.write(studio.draft(to, "Hello")).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{to}: {}",
            response.body
        );
    }
}

#[sqlx::test]
async fn a_draft_can_be_rewritten_or_deleted_until_it_is_sent(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("First try").await;
    let path = format!("{}/mail-drafts/{draft}", studio.parabel);

    let rewritten = studio
        .member
        .call(
            "PUT",
            &path,
            Some(studio.draft("yara@example.com", "Second try")),
        )
        .await;
    assert_eq!(rewritten.status, StatusCode::OK, "{}", rewritten.body);
    assert_eq!(rewritten.body[0]["body"], "Second try");
    studio.send(&draft).await;

    let late_edit = studio
        .member
        .call(
            "PUT",
            &path,
            Some(studio.draft("yara@example.com", "Third try")),
        )
        .await;
    let late_delete = studio.member.call("DELETE", &path, None).await;

    assert_eq!(late_edit.status, StatusCode::CONFLICT);
    assert_eq!(late_delete.status, StatusCode::CONFLICT);
    assert_eq!(studio.sent()[0].body, "Second try");
}

#[sqlx::test]
async fn a_sent_mail_fetched_by_the_next_sync_shows_once(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    studio.send(&draft).await;
    let fetched = FetchOnce(vec![FetchedMail {
        provider_id: "sent-1".to_owned(),
        from: STUDIO.to_owned(),
        to: vec!["yara@example.com".to_owned()],
        subject: "Demo keys".to_owned(),
        body: "Here is your key.".to_owned(),
        sent_at: time::OffsetDateTime::now_utc(),
    }]);

    mail::sync(&db, studio.organisation_id, studio.mailbox_id, &fetched)
        .await
        .unwrap();

    assert_eq!(studio.conversation().await.len(), 1);
}

#[sqlx::test]
async fn a_draft_from_a_mailbox_of_another_organisation_is_not_found(db: PgPool) {
    let studio = studio(&db).await;
    let norclin = campaigen_server::accounts::create_organisation(&db, "Norclin")
        .await
        .unwrap();
    let foreign = mail::connect_mailbox(&db, norclin.id, &connected("n@norclin.test"))
        .await
        .unwrap();

    let response = studio
        .write(json!({
            "mailbox_id": foreign, "to": "yara@example.com", "subject": "Hi", "body": "Hello"
        }))
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND, "{}", response.body);
}

#[sqlx::test]
async fn a_send_whose_outcome_is_unknown_is_not_offered_as_failed(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    *studio.provider.failing.lock().unwrap() = Some(MailboxError::Unconfirmed(
        "the provider did not answer".to_owned(),
    ));

    let response = studio.send(&draft).await;

    assert_eq!(
        response.status,
        StatusCode::BAD_GATEWAY,
        "{}",
        response.body
    );
    let drafts = studio.drafts().await;
    assert_eq!(drafts[0]["status"], "unconfirmed");
    assert_eq!(studio.send(&draft).await.status, StatusCode::OK);
}

#[sqlx::test]
async fn a_draft_is_not_sent_to_an_address_the_contact_no_longer_has(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [{ "channel": "email", "handle": "yara@new.example" }]
    });
    let edited = studio
        .member
        .call(
            "PUT",
            &format!("{}/parties/{}", studio.parabel, studio.yara),
            Some(input),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);

    let response = studio.send(&draft).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(studio.sent(), Vec::<OutgoingMail>::new());
    assert_eq!(studio.drafts().await[0]["status"], "awaiting_approval");
}

#[sqlx::test]
async fn a_draft_left_sending_can_still_be_deleted(db: PgPool) {
    let studio = studio(&db).await;
    let draft = studio.written("Here is your key.").await;
    sqlx::query("update mail_drafts set status = 'sending'")
        .execute(&db)
        .await
        .unwrap();

    let response = studio
        .member
        .call(
            "DELETE",
            &format!("{}/mail-drafts/{draft}", studio.parabel),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(studio.drafts().await, Vec::<Value>::new());
}

/// A mailbox at `address` as a connection gives it.
fn connected(address: &str) -> ConnectedMailbox {
    ConnectedMailbox {
        address: Email::parse(address).unwrap(),
        grant: format!("grant-for-{address}"),
    }
}
