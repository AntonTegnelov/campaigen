//! Going through a kept clip: any worker of the organisation fetches it,
//! and tells what is said and shown in it.

use crate::checks::FakeReviewer;
use crate::clips::{Confirmed, FakeClipper};
use crate::support::{Member, Providers, Response};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_server::clips::checks::work_on_checks;
use campaigen_server::video::readings;
use campaigen_worker_api::{CLAIM_PATH, clip_path, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;

pub const JPEG: [u8; 5] = [0xff, 0xd8, 0xff, 1, 2];

/// A confirmed deliverable with one kept clip.
pub struct Kept {
    pub db: PgPool,
    pub confirmed: Confirmed,
    pub clip: String,
}

impl Kept {
    pub async fn new(db: &PgPool) -> Self {
        let confirmed = Confirmed::new(db, true).await;
        confirmed.clip_round(db, &FakeClipper::default()).await;
        let clip = confirmed.clips().await[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        Self {
            db: db.clone(),
            confirmed,
            clip,
        }
    }

    pub fn member(&self) -> &Member {
        &self.confirmed.deal.studio.member
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Response {
        let organisation = &self.confirmed.deal.studio.organisation;
        self.member()
            .call(method, &format!("{organisation}{path}"), body)
            .await
    }

    /// Adds a worker with nothing to do; returns its token.
    pub async fn worker(&self) -> String {
        let input = json!({ "name": "Editing machine" });
        let added = self.call("POST", "/workers", Some(input)).await;
        sqlx::query("delete from worker_jobs")
            .execute(&self.db)
            .await
            .unwrap();
        added.body["token"].as_str().unwrap().to_owned()
    }

    pub async fn ask(&self) -> Response {
        self.call("POST", &format!("/clips/{}/check", self.clip), None)
            .await
    }

    pub async fn check(&self) -> Value {
        self.confirmed.clips().await[0]["check"].clone()
    }

    pub async fn claim(&self, token: &str) -> Response {
        self.member().call_with_token(token, CLAIM_PATH, None).await
    }

    pub async fn report(&self, token: &str, claim: &Value, report: Value) -> StatusCode {
        let path = report_path(claim_id(claim));
        self.member()
            .call_with_token(token, &path, Some(report))
            .await
            .status
    }
}

fn claim_id(claim: &Value) -> uuid::Uuid {
    claim["claim_id"].as_str().unwrap().parse().unwrap()
}

pub fn frame(at_ms: u64, picture: &[u8]) -> Value {
    json!({ "kind": "part", "part": {
        "kind": "frame", "at_ms": at_ms, "jpeg_base64": STANDARD.encode(picture)
    }})
}

pub fn said(from_ms: u64, to_ms: u64, text: &str) -> Value {
    json!({ "kind": "part", "part": {
        "kind": "said", "from_ms": from_ms, "to_ms": to_ms, "language": "en",
        "words": [{ "text": text, "from_ms": from_ms, "to_ms": from_ms + 500 }]
    }})
}

#[sqlx::test]
async fn a_worker_fetches_a_kept_clip_and_tells_what_is_in_it(db: PgPool) {
    let kept = Kept::new(&db).await;
    let token = kept.worker().await;

    let asked = kept.ask().await;
    let twice = kept.ask().await;
    let claim = kept.claim(&token).await.body;
    let clip = kept
        .member()
        .fetch_with_token(&token, &clip_path(claim_id(&claim)))
        .await;
    kept.report(&token, &claim, frame(0, &JPEG)).await;
    kept.report(&token, &claim, said(0, 60_000, "Hello")).await;
    let done = json!({ "kind": "done", "outcome": { "kind": "clip_read" } });
    let ended = kept.report(&token, &claim, done).await;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(
        asked.body[0]["check"]["state"],
        json!({ "kind": "watching" })
    );
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(claim["work"]["kind"], "read_clip");
    assert_eq!(claim["work"]["language"], "auto");
    assert_ne!(claim["work"]["brand"], "");
    assert!(
        clip.body.as_str().unwrap().starts_with("clip of"),
        "{}",
        clip.body
    );
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(kept.check().await["state"], json!({ "kind": "comparing" }));
    let found: (String, i64) =
        sqlx::query_as("select (select text from clip_lines), (select at_ms from clip_frames)")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(found, ("Hello".to_owned(), 0));
}

#[sqlx::test]
async fn a_clip_that_was_stopped_goes_on_and_one_that_was_finished_starts_over(db: PgPool) {
    let kept = Kept::new(&db).await;
    let token = kept.worker().await;
    kept.ask().await;
    let first = kept.claim(&token).await.body;
    kept.report(&token, &first, said(0, 60_000, "Hello")).await;
    let failed = json!({ "kind": "failed", "reason": "no ffmpeg" });
    kept.report(&token, &first, failed).await;
    let stopped = kept.check().await["state"].clone();

    kept.ask().await;
    let second = kept.claim(&token).await.body;
    let done = json!({ "kind": "done", "outcome": { "kind": "clip_read" } });
    kept.report(&token, &second, done).await;
    let while_compared = kept.ask().await;
    work_on_checks(&db, &FakeReviewer::default()).await.unwrap();
    kept.ask().await;
    let third = kept.claim(&token).await.body;

    assert_eq!(stopped, json!({ "kind": "stopped", "reason": "no ffmpeg" }));
    assert_eq!(
        (&second["work"]["from_ms"], &second["work"]["language"]),
        (&json!(60_000), &json!("en"))
    );
    assert_eq!(while_compared.status, StatusCode::CONFLICT);
    assert_eq!(third["work"]["from_ms"], 0);
}

#[sqlx::test]
async fn what_is_no_part_of_the_clip_is_refused(db: PgPool) {
    let kept = Kept::new(&db).await;
    let token = kept.worker().await;
    kept.ask().await;
    let claim = kept.claim(&token).await.body;

    let page = kept.report(&token, &claim, frame(0, b"<script>")).await;
    let gap = kept
        .report(&token, &claim, said(1_000, 60_000, "Hello"))
        .await;

    assert_eq!(page, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(gap, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_clip_is_gone_through_only_with_a_worker_and_by_its_organisation(db: PgPool) {
    let kept = Kept::new(&db).await;

    let without = kept.ask().await;
    kept.worker().await;
    let providers = Providers {
        has_language_model: true,
        ..Providers::default()
    };
    let stranger = Member::with_providers(&db, &["Norclin"], providers).await;
    let norclin = stranger.organisation("Norclin").await;
    let path = format!("{norclin}/clips/{}/check", kept.clip);
    let strange = stranger.call("POST", &path, None).await;

    assert_eq!(without.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(strange.status, StatusCode::NOT_FOUND);
    assert_eq!(kept.check().await, Value::Null);
}

#[sqlx::test]
async fn deleting_the_deliverable_ends_the_work_on_its_clip(db: PgPool) {
    let kept = Kept::new(&db).await;
    let token = kept.worker().await;
    kept.ask().await;
    let path = format!("/deliverables/{}", kept.confirmed.deliverable);
    kept.call("DELETE", &path, None).await;

    let before = kept.claim(&token).await;
    kept.confirmed
        .clip_round(&db, &FakeClipper::default())
        .await;
    let after = kept.report(&token, &before.body, frame(0, &JPEG)).await;

    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(after, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn a_clip_is_left_to_a_worker_that_has_every_program(db: PgPool) {
    let kept = Kept::new(&db).await;
    let input = json!({ "name": "Old laptop" });
    let added = kept.call("POST", "/workers", Some(input)).await;
    let lacking = added.body["token"].as_str().unwrap().to_owned();
    let check = kept.claim(&lacking).await.body;
    let tools = json!([
        { "name": "ffmpeg", "version": "ffmpeg version 7.1" },
        { "name": "speech model", "version": null }
    ]);
    let done = json!({ "kind": "done", "outcome": { "kind": "tools", "tools": tools } });
    kept.report(&lacking, &check, done).await;

    let without = kept.ask().await;
    let input = json!({ "name": "Editing machine" });
    let added = kept.call("POST", "/workers", Some(input)).await;
    let equipped = added.body["token"].as_str().unwrap().to_owned();
    kept.claim(&equipped).await;
    let asked = kept.ask().await;
    let passed_over = kept.claim(&lacking).await;
    let given = kept.claim(&equipped).await;

    assert_eq!(check["work"]["kind"], "check_tools");
    assert_eq!(without.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(passed_over.status, StatusCode::NO_CONTENT);
    assert_eq!(given.body["work"]["kind"], "read_clip");
}

#[sqlx::test]
async fn of_two_requests_at_once_one_has_the_clip_gone_through(db: PgPool) {
    let kept = Kept::new(&db).await;
    kept.worker().await;
    let organisation: uuid::Uuid = sqlx::query_scalar("select organisation_id from evidence_clips")
        .fetch_one(&db)
        .await
        .unwrap();
    let clip = kept.clip.parse().unwrap();

    let mut held = db.begin().await.unwrap();
    sqlx::query("select id from evidence_clips for update")
        .execute(&mut *held)
        .await
        .unwrap();
    let ((), first, second) = tokio::join!(
        async {
            wait_for_lock_waiters(&db, 2).await;
            held.commit().await.unwrap();
        },
        readings::ask(&db, organisation, clip),
        readings::ask(&db, organisation, clip),
    );

    assert_eq!(
        [first.is_ok(), second.is_ok()]
            .iter()
            .filter(|asked| **asked)
            .count(),
        1
    );
}

/// Returns once `count` statements on this database wait for a lock.
async fn wait_for_lock_waiters(db: &PgPool, count: i64) {
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity
             where datname = current_database() and wait_event_type = 'Lock'",
        )
        .fetch_one(db)
        .await
        .unwrap();
        if waiting == count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}
