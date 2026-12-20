//! Whispers the organisation's Twitch accounts receive, and the
//! conversations they join.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::channels::twitch::{
    self, ConnectedTwitchAccount, ListenError, ListenFuture, ListenedAccount, ReceivedWhisper,
    TwitchAccount, TwitchConnectionFuture, TwitchProvider, WhisperFuture,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::Member;
use time::macros::datetime;
use tokio::sync::mpsc;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";

/// Twitch whose accounts each receive `whispers`, then lose the
/// connection, or find it revoked when `revoked` holds the account's user
/// id. Records which accounts listened.
#[derive(Default)]
struct WhisperingTwitch {
    whispers: Vec<ReceivedWhisper>,
    revoked: Option<String>,
    listened: Mutex<Vec<String>>,
}

struct Whispering(Arc<WhisperingTwitch>);

struct WhisperingAccount {
    twitch: Arc<WhisperingTwitch>,
    user_id: String,
}

impl TwitchProvider for Whispering {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("the tests connect accounts directly")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> TwitchConnectionFuture<'_> {
        unreachable!("the tests connect accounts directly")
    }

    fn open(&self, user_id: &str, _grant: &str) -> Box<dyn TwitchAccount> {
        Box::new(WhisperingAccount {
            twitch: Arc::clone(&self.0),
            user_id: user_id.to_owned(),
        })
    }
}

impl TwitchAccount for WhisperingAccount {
    fn whisper(&self, _to: String, _message: String) -> WhisperFuture<'_> {
        unreachable!("the tests only receive")
    }

    fn listen(&self, received: mpsc::Sender<ReceivedWhisper>) -> ListenFuture<'_> {
        Box::pin(async move {
            self.twitch
                .listened
                .lock()
                .unwrap()
                .push(self.user_id.clone());
            for whisper in &self.twitch.whispers {
                received.send(whisper.clone()).await.unwrap();
            }
            if self.twitch.revoked.as_deref() == Some(self.user_id.as_str()) {
                ListenError::Revoked
            } else {
                ListenError::Lost("the connection dropped".to_owned())
            }
        })
    }
}

fn whisper(whisper_id: &str, from_login: &str, body: &str) -> ReceivedWhisper {
    ReceivedWhisper {
        whisper_id: whisper_id.to_owned(),
        from_user_id: format!("id-of-{from_login}"),
        from_login: from_login.to_owned(),
        body: body.to_owned(),
        sent_at: datetime!(2026-12-20 10:15 UTC),
    }
}

struct Studio {
    member: Member,
    parabel: String,
    organisation_id: Uuid,
}

async fn studio(db: &PgPool, twitch: Arc<WhisperingTwitch>) -> Studio {
    let member = Member::with_twitch(db, &[PARABEL], Arc::new(Whispering(twitch))).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap().parse().unwrap();
    Studio {
        member,
        parabel,
        organisation_id,
    }
}

impl Studio {
    async fn connect(&self, db: &PgPool, user_id: &str, login: &str) -> ListenedAccount {
        let account = ConnectedTwitchAccount {
            user_id: user_id.to_owned(),
            login: login.to_owned(),
            grant: format!("grant-for-{login}"),
        };
        let id = twitch::connect_account(db, self.organisation_id, &account)
            .await
            .unwrap();
        ListenedAccount {
            id,
            organisation_id: self.organisation_id,
            user_id: account.user_id,
            grant: account.grant,
        }
    }

    /// Adds a contact with the Twitch login `login` and returns its path.
    async fn contact(&self, login: &str) -> String {
        let input = json!({
            "kind": "person", "name": login, "notes": "", "pipeline_stage": null,
            "identities": [{ "channel": "twitch", "handle": login }]
        });
        let created = self
            .member
            .call("POST", &format!("{}/parties", self.parabel), Some(input))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
        format!(
            "{}/parties/{}",
            self.parabel,
            created.body["id"].as_str().unwrap()
        )
    }

    async fn conversation(&self, contact: &str) -> Vec<Value> {
        let response = self
            .member
            .call("GET", &format!("{contact}/messages"), None)
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body.as_array().unwrap().clone()
    }

    async fn needs_reconnect(&self) -> Vec<bool> {
        let accounts = self
            .member
            .call("GET", &format!("{}/twitch-accounts", self.parabel), None)
            .await;
        accounts
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|account| account["needs_reconnect"].as_bool().unwrap())
            .collect()
    }
}

#[sqlx::test]
async fn a_received_whisper_joins_the_conversation_of_the_contact_with_its_login(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        whispers: vec![
            whisper("w-1", "Yara_Plays", "Sure, send a key!"),
            whisper("w-2", "someone_else", "Hi"),
        ],
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let account = studio.connect(&db, "1001", "parabelstudio").await;
    let yara = studio.contact("yara_plays").await;

    twitch::receive_whispers(&db, &Whispering(twitch), &account)
        .await
        .unwrap();

    let conversation = studio.conversation(&yara).await;
    assert_eq!(conversation.len(), 1, "{conversation:?}");
    assert_eq!(conversation[0]["body"], "Sure, send a key!");
    assert_eq!(conversation[0]["channel"], "twitch");
    assert_eq!(conversation[0]["direction"], "inbound");
    assert_eq!(conversation[0]["source"], json!({ "kind": "whisper" }));
}

#[sqlx::test]
async fn a_whisper_from_a_login_no_contact_has_joins_a_contact_that_gets_it(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        whispers: vec![whisper("w-1", "new_creator", "Saw your game!")],
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let account = studio.connect(&db, "1001", "parabelstudio").await;
    twitch::receive_whispers(&db, &Whispering(twitch), &account)
        .await
        .unwrap();

    let contact = studio.contact("New_Creator").await;

    assert_eq!(studio.conversation(&contact).await.len(), 1);
}

#[sqlx::test]
async fn a_whisper_delivered_twice_is_kept_once(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        whispers: vec![
            whisper("w-1", "yara_plays", "Hi"),
            whisper("w-1", "yara_plays", "Hi"),
        ],
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let account = studio.connect(&db, "1001", "parabelstudio").await;
    let yara = studio.contact("yara_plays").await;

    twitch::receive_whispers(&db, &Whispering(Arc::clone(&twitch)), &account)
        .await
        .unwrap();
    twitch::receive_whispers(&db, &Whispering(twitch), &account)
        .await
        .unwrap();

    assert_eq!(studio.conversation(&yara).await.len(), 1);
}

#[sqlx::test]
async fn listening_that_ends_revoked_marks_the_account_to_connect_again(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        revoked: Some("1001".to_owned()),
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let account = studio.connect(&db, "1001", "parabelstudio").await;

    let ended = twitch::receive_whispers(&db, &Whispering(twitch), &account)
        .await
        .unwrap();

    assert!(matches!(ended, ListenError::Revoked), "{ended:?}");
    assert_eq!(studio.needs_reconnect().await, [true]);
}

#[sqlx::test]
async fn the_server_listens_on_every_account_twitch_accepts_and_again_after_a_loss(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        revoked: Some("2002".to_owned()),
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    studio.connect(&db, "1001", "parabelstudio").await;
    studio.connect(&db, "2002", "parabelpress").await;

    let job = tokio::spawn(twitch::keep_whispers_received(
        db.clone(),
        Arc::new(Whispering(Arc::clone(&twitch))),
        Duration::from_millis(100),
    ));
    tokio::time::sleep(Duration::from_millis(1000)).await;
    job.abort();

    let listened = twitch.listened.lock().unwrap().clone();
    let studio_listens = listened.iter().filter(|id| *id == "1001").count();
    let press_listens = listened.iter().filter(|id| *id == "2002").count();
    assert!(studio_listens >= 2, "{listened:?}");
    assert_eq!(press_listens, 1, "{listened:?}");
}

#[sqlx::test]
async fn a_search_finds_a_received_whisper_under_the_contact_with_its_login(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        whispers: vec![
            whisper("w-1", "yara_plays", "Which weekend works for the stream?"),
            whisper("w-2", "a_stranger", "Any weekend keys?"),
        ],
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let account = studio.connect(&db, "1001", "parabelstudio").await;
    let yara = studio.contact("Yara_Plays").await;
    twitch::receive_whispers(&db, &Whispering(twitch), &account)
        .await
        .unwrap();

    let found = studio
        .member
        .call(
            "POST",
            &format!("{}/contacts/search", studio.parabel),
            Some(json!({ "text": "weekend" })),
        )
        .await;

    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    let hits = found.body.as_array().unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(yara.ends_with(hits[0]["party_id"].as_str().unwrap()));
    assert_eq!(hits[0]["found_in"]["channel"], "twitch");
}

#[sqlx::test]
async fn a_listener_on_a_replaced_grant_does_not_mark_the_reconnected_account(db: PgPool) {
    let twitch = Arc::new(WhisperingTwitch {
        revoked: Some("1001".to_owned()),
        ..WhisperingTwitch::default()
    });
    let studio = studio(&db, Arc::clone(&twitch)).await;
    let before = studio.connect(&db, "1001", "parabelstudio").await;
    studio.connect(&db, "1001", "parabel_studio").await;

    twitch::receive_whispers(&db, &Whispering(twitch), &before)
        .await
        .unwrap();

    assert_eq!(studio.needs_reconnect().await, [false]);
}
