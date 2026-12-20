//! Whispers to a contact, sent only when a member approves them.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::channels::twitch::{
    self, ConnectedTwitchAccount, ListenFuture, ReceivedWhisper, TwitchAccount,
    TwitchConnectionFuture, TwitchProvider, WhisperError, WhisperFuture,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};
use tokio::sync::mpsc;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";

/// Twitch whose accounts record the whispers they send. While `failing`
/// holds a reason, every whisper fails with it. Whispers take a moment, so
/// two approvals of one overlap.
#[derive(Default)]
struct RecordingTwitch {
    sent: Mutex<Vec<(String, String)>>,
    failing: Mutex<Option<WhisperError>>,
}

struct Recording(Arc<RecordingTwitch>);

struct RecordingAccount(Arc<RecordingTwitch>);

impl TwitchProvider for Recording {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("the whisper tests connect accounts directly")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> TwitchConnectionFuture<'_> {
        unreachable!("the whisper tests connect accounts directly")
    }

    fn open(&self, user_id: &str, grant: &str) -> Box<dyn TwitchAccount> {
        assert_eq!(user_id, "1001");
        assert_eq!(grant, "grant-for-parabelstudio");
        Box::new(RecordingAccount(Arc::clone(&self.0)))
    }
}

impl TwitchAccount for RecordingAccount {
    fn whisper(&self, to: String, message: String) -> WhisperFuture<'_> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(error) = self.0.failing.lock().unwrap().take() {
                return Err(error);
            }
            self.0.sent.lock().unwrap().push((to, message));
            Ok(())
        })
    }
    fn listen(&self, _received: mpsc::Sender<ReceivedWhisper>) -> ListenFuture<'_> {
        unreachable!("the whisper tests only send")
    }
}

struct Studio {
    member: Member,
    twitch: Arc<RecordingTwitch>,
    parabel: String,
    account_id: Uuid,
    yara: String,
}

async fn studio(db: &PgPool) -> Studio {
    let twitch = Arc::new(RecordingTwitch::default());
    let member =
        Member::with_twitch(db, &[PARABEL], Arc::new(Recording(Arc::clone(&twitch)))).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id: Uuid = parabel.rsplit('/').next().unwrap().parse().unwrap();
    let account = ConnectedTwitchAccount {
        user_id: "1001".to_owned(),
        login: "parabelstudio".to_owned(),
        grant: "grant-for-parabelstudio".to_owned(),
    };
    let account_id = twitch::connect_account(db, organisation_id, &account)
        .await
        .unwrap();
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [
            { "channel": "email", "handle": "yara@example.com" },
            { "channel": "twitch", "handle": "Yara_Plays" }
        ]
    });
    let created = member
        .call("POST", &format!("{parabel}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let yara = created.body["id"].as_str().unwrap().to_owned();
    Studio {
        member,
        twitch,
        parabel,
        account_id,
        yara,
    }
}

impl Studio {
    fn whisper(&self, to: &str, body: &str) -> Value {
        json!({ "account_id": self.account_id, "to": to, "body": body })
    }

    async fn write(&self, input: Value) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/parties/{}/whisper-drafts", self.parabel, self.yara),
                Some(input),
            )
            .await
    }

    /// Writes a whisper to Yara and returns its id.
    async fn written(&self, body: &str) -> String {
        let response = self.write(self.whisper("yara_plays", body)).await;
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
        response.body.as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn send(&self, whisper: &str) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/whisper-drafts/{whisper}/send", self.parabel),
                None,
            )
            .await
    }

    async fn whispers(&self) -> Vec<Value> {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{}/whisper-drafts", self.parabel, self.yara),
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

    fn sent(&self) -> Vec<(String, String)> {
        self.twitch.sent.lock().unwrap().clone()
    }
}

#[sqlx::test]
async fn a_whisper_is_not_sent_until_it_is_approved(db: PgPool) {
    let studio = studio(&db).await;

    studio.written("Hi Yara!").await;

    assert_eq!(studio.sent(), []);
    let whispers = studio.whispers().await;
    assert_eq!(whispers[0]["status"], "awaiting_approval");
    assert_eq!(whispers[0]["from"], "parabelstudio");
    assert_eq!(whispers[0]["to"], "yara_plays");
    assert_eq!(studio.conversation().await, Vec::<Value>::new());
}

#[sqlx::test]
async fn an_approved_whisper_is_sent_and_joins_the_conversation(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;

    let response = studio.send(&whisper).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(
        studio.sent(),
        [("yara_plays".to_owned(), "Hi Yara!".to_owned())]
    );
    assert_eq!(response.body["whispers"], json!([]));
    let messages = response.body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["channel"], "twitch");
    assert_eq!(messages[0]["direction"], "outbound");
    assert_eq!(messages[0]["body"], "Hi Yara!");
}

#[sqlx::test]
async fn a_whisper_approved_twice_at_once_is_sent_once(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Only once, please.").await;

    let (first, second) = tokio::join!(studio.send(&whisper), studio.send(&whisper));

    let mut statuses = [first.status, second.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(studio.send(&whisper).await.status, StatusCode::CONFLICT);
    assert_eq!(studio.sent().len(), 1);
}

#[sqlx::test]
async fn a_refused_whisper_is_kept_with_the_reason_until_it_is_sent_again(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;
    *studio.twitch.failing.lock().unwrap() =
        Some(WhisperError::Refused("the user blocks whispers".to_owned()));

    let failed = studio.send(&whisper).await;

    assert_eq!(failed.status, StatusCode::BAD_GATEWAY, "{}", failed.body);
    let whispers = studio.whispers().await;
    assert_eq!(whispers[0]["status"], "failed");
    assert!(
        whispers[0]["failure"]
            .as_str()
            .unwrap()
            .contains("blocks whispers"),
        "{whispers:?}"
    );
    assert_eq!(studio.send(&whisper).await.status, StatusCode::OK);
    assert_eq!(studio.sent().len(), 1);
}

#[sqlx::test]
async fn a_whisper_twitch_did_not_confirm_is_left_unconfirmed(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;
    *studio.twitch.failing.lock().unwrap() = Some(WhisperError::Unconfirmed("timeout".to_owned()));

    studio.send(&whisper).await;

    assert_eq!(studio.whispers().await[0]["status"], "unconfirmed");
}

#[sqlx::test]
async fn a_whisper_from_a_revoked_account_marks_it_to_connect_again(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;
    *studio.twitch.failing.lock().unwrap() = Some(WhisperError::Revoked);

    studio.send(&whisper).await;

    let accounts = studio
        .member
        .call("GET", &format!("{}/twitch-accounts", studio.parabel), None)
        .await;
    assert_eq!(
        accounts.body[0]["needs_reconnect"], true,
        "{}",
        accounts.body
    );
    assert_eq!(studio.whispers().await[0]["status"], "failed");
}

#[sqlx::test]
async fn a_whisper_goes_only_to_a_twitch_login_of_its_contact_and_fits_in_a_whisper(db: PgPool) {
    let studio = studio(&db).await;

    let stranger = studio.write(studio.whisper("someone_else", "Hi")).await;
    let email = studio.write(studio.whisper("yara@example.com", "Hi")).await;
    let too_long = studio
        .write(studio.whisper("yara_plays", &"x".repeat(501)))
        .await;

    assert_eq!(stranger.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(email.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(too_long.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(studio.whispers().await, Vec::<Value>::new());
}

#[sqlx::test]
async fn a_whisper_is_not_sent_to_a_login_the_contact_no_longer_has(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [{ "channel": "twitch", "handle": "yara_new" }]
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

    let response = studio.send(&whisper).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(studio.sent(), []);
}

#[sqlx::test]
async fn a_whisper_can_be_rewritten_or_deleted_until_it_is_sent(db: PgPool) {
    let studio = studio(&db).await;
    let whisper = studio.written("Hi Yara!").await;
    let path = format!("{}/whisper-drafts/{whisper}", studio.parabel);

    let rewritten = studio
        .member
        .call(
            "PUT",
            &path,
            Some(studio.whisper("yara_plays", "Hello Yara!")),
        )
        .await;

    assert_eq!(rewritten.status, StatusCode::OK, "{}", rewritten.body);
    assert_eq!(rewritten.body[0]["body"], "Hello Yara!");

    studio.send(&whisper).await;
    let after_sending = studio
        .member
        .call("PUT", &path, Some(studio.whisper("yara_plays", "Too late")))
        .await;
    let deleted_after_sending = studio.member.call("DELETE", &path, None).await;

    assert_eq!(after_sending.status, StatusCode::CONFLICT);
    assert_eq!(deleted_after_sending.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn a_whisper_from_an_account_of_another_organisation_is_not_found(db: PgPool) {
    let studio = studio(&db).await;

    let response = studio
        .write(json!({ "account_id": Uuid::new_v4(), "to": "yara_plays", "body": "Hi" }))
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
