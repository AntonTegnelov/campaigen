//! Stories: what they are made from is looked at and transcribed first.

use crate::cuts::Studio;
use crate::stills::worker;
use crate::support::{Member, Response};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::{CLAIM_PATH, SOURCES_PATH, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const JPEG: [u8; 5] = [0xff, 0xd8, 0xff, 1, 2];

/// A studio with a transcribed video of 40 minutes and one of 9 seconds
/// without sound.
pub struct Footage {
    pub studio: Studio,
    pub short: Uuid,
}

impl Footage {
    pub async fn new(db: &PgPool) -> Self {
        let studio = Studio::new(db).await;
        let short = sqlx::query_scalar(
            "insert into video_sources
                 (organisation_id, brand_id, name, content_hash, duration_ms, width, height,
                  frame_rate_numerator, frame_rate_denominator, has_sound)
             select organisation_id, brand_id, 'Spell', repeat('cd', 32), 9000, 1920, 1080, 25,
                    1, false
             from video_sources returning id",
        )
        .fetch_one(db)
        .await
        .unwrap();
        Self { studio, short }
    }

    pub fn story(&self) -> Value {
        json!({
            "title": "A spell too strong", "account": "We rebalanced it for two days.",
            "length_ms": 60_000, "video_ids": [self.short, self.studio.video]
        })
    }

    pub async fn add(&self, story: Value) -> Response {
        self.studio.call("POST", "/stories", Some(story)).await
    }

    async fn stories(&self) -> Value {
        self.studio.call("GET", "/stories", None).await.body
    }

    async fn claim(&self, token: &str) -> Response {
        self.studio
            .member
            .call_with_token(token, CLAIM_PATH, None)
            .await
    }

    async fn report(&self, token: &str, claim: &Value, report: Value) -> StatusCode {
        let path = report_path(claim["claim_id"].as_str().unwrap().parse().unwrap());
        self.studio
            .member
            .call_with_token(token, &path, Some(report))
            .await
            .status
    }
}

fn frame(at_ms: u64) -> Value {
    json!({ "kind": "part", "part": {
        "kind": "frame", "at_ms": at_ms, "jpeg_base64": STANDARD.encode(JPEG)
    }})
}

fn looked() -> Value {
    json!({ "kind": "done", "outcome": { "kind": "looked" } })
}

#[sqlx::test]
async fn the_videos_of_a_story_are_looked_at_and_then_it_is_ready(db: PgPool) {
    let footage = Footage::new(&db).await;
    let token = worker(&db, &footage.studio, "Editing machine").await;

    let added = footage.add(footage.story()).await;
    // Which is first does not matter; the short one has more frames.
    let mut claims = [
        footage.claim(&token).await.body,
        footage.claim(&token).await.body,
    ];
    claims.sort_by_key(|claim| claim["work"]["every_ms"].as_u64());
    let [first, second] = claims;
    let mut kept = Vec::new();
    for at_ms in [0, 2_000, 4_000, 6_000, 8_000] {
        kept.push(footage.report(&token, &first, frame(at_ms)).await);
    }
    let between = footage.report(&token, &first, frame(1_000)).await;
    let past = footage.report(&token, &first, frame(10_000)).await;
    footage.report(&token, &first, looked()).await;
    let half = footage.stories().await;
    footage.report(&token, &second, frame(0)).await;
    footage.report(&token, &second, looked()).await;

    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
    let videos = &added.body[0]["videos"];
    assert_eq!(videos[0]["id"], json!(footage.short));
    assert_eq!(videos[0]["look"], json!({ "kind": "working" }));
    // It was transcribed before, and is not again.
    assert_eq!(videos[1]["transcript"], json!({ "kind": "finished" }));
    assert_eq!(first["work"]["every_ms"], 2_000);
    assert!(kept.iter().all(|kept| *kept == StatusCode::NO_CONTENT));
    assert_eq!(between, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(past, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(half[0]["ready"], false);
    assert_eq!(second["work"]["every_ms"], 8_000);
    assert_eq!(footage.stories().await[0]["ready"], true);
}

#[sqlx::test]
async fn looking_goes_on_where_it_stopped_once_a_member_asks(db: PgPool) {
    let footage = Footage::new(&db).await;
    let token = worker(&db, &footage.studio, "Editing machine").await;
    let mut story = footage.story();
    story["video_ids"] = json!([footage.short]);
    let id = footage.add(story).await.body[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let claim = footage.claim(&token).await.body;
    footage.report(&token, &claim, frame(0)).await;
    let failed = json!({ "kind": "failed", "reason": "no ffmpeg" });
    footage.report(&token, &claim, failed).await;
    let stopped = footage.stories().await[0]["videos"][0]["look"].clone();

    let path = format!("/stories/{id}/preparation");
    let asked = footage.studio.call("POST", &path, None).await;
    let again = footage.claim(&token).await.body;

    assert_eq!(stopped, json!({ "kind": "stopped", "reason": "no ffmpeg" }));
    assert_eq!(asked.status, StatusCode::OK);
    assert_eq!(again["work"]["from_ms"], 2_000);
}

#[sqlx::test]
async fn a_story_is_changed_and_deleted_and_its_videos_stay(db: PgPool) {
    let footage = Footage::new(&db).await;
    let added = footage.add(footage.story()).await;
    let path = format!("/stories/{}", added.body[0]["id"].as_str().unwrap());

    let mut changed = footage.story();
    changed["title"] = json!("Two days");
    changed["video_ids"] = json!([footage.studio.video]);
    let changed = footage.studio.call("PUT", &path, Some(changed)).await;
    let deleted = footage.studio.call("DELETE", &path, None).await;
    let videos = footage.studio.call("GET", "/video-sources", None).await;

    assert_eq!(changed.body[0]["title"], "Two days");
    assert_eq!(changed.body[0]["videos"].as_array().unwrap().len(), 1);
    // No computer has the video, so looking at it waits.
    assert_eq!(changed.body[0]["videos"][0]["look"], Value::Null);
    assert_eq!(deleted.body, json!([]));
    assert_eq!(videos.body.as_array().unwrap().len(), 2);
}

#[sqlx::test]
async fn a_story_is_as_long_as_stories_are_and_of_videos_there_are(db: PgPool) {
    let footage = Footage::new(&db).await;
    let short = footage.short;
    let mut refused = Vec::new();
    for (field, value) in [
        ("length_ms", json!(19_999)),
        ("length_ms", json!(240_001)),
        ("video_ids", json!([])),
        ("video_ids", json!([short, short])),
        ("video_ids", json!([Uuid::new_v4()])),
    ] {
        let mut story = footage.story();
        story[field] = value;
        refused.push(footage.add(story).await.status);
    }

    assert_eq!(refused, [StatusCode::UNPROCESSABLE_ENTITY; 5]);
}

#[sqlx::test]
async fn another_organisation_reaches_no_story_and_uses_no_video_of_it(db: PgPool) {
    let footage = Footage::new(&db).await;
    let added = footage.add(footage.story()).await;
    let id = added.body[0]["id"].as_str().unwrap();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let listed = stranger
        .call("GET", &format!("{norclin}/stories"), None)
        .await;
    let taken = stranger
        .call("POST", &format!("{norclin}/stories"), Some(footage.story()))
        .await;
    let mut answers = Vec::new();
    for (method, path) in [
        ("DELETE", format!("{norclin}/stories/{id}")),
        ("POST", format!("{norclin}/stories/{id}/preparation")),
    ] {
        answers.push(stranger.call(method, &path, None).await.status);
    }

    assert_eq!(listed.body, json!([]));
    assert_eq!(taken.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answers, [StatusCode::NOT_FOUND; 2]);
}

#[sqlx::test]
async fn a_video_whose_computer_went_away_waits_until_one_adds_it_again(db: PgPool) {
    let footage = Footage::new(&db).await;
    sqlx::query("update video_sources set has_sound = true where id = $1")
        .bind(footage.short)
        .execute(&db)
        .await
        .unwrap();
    worker(&db, &footage.studio, "Old laptop").await;
    let mut story = footage.story();
    story["video_ids"] = json!([footage.short]);
    footage.add(story).await;
    let workers = footage.studio.call("GET", "/workers", None).await.body;
    let path = format!("/workers/{}", workers[0]["id"].as_str().unwrap());
    footage.studio.call("DELETE", &path, None).await;
    let gone = footage.stories().await[0]["videos"][0].clone();

    let input = json!({ "name": "Editing machine" });
    let added = footage.studio.call("POST", "/workers", Some(input)).await;
    let token = added.body["token"].as_str().unwrap();
    let source = json!({
        "brand": "Aeriasong", "name": "Spell", "content_hash": "cd".repeat(32),
        "duration_ms": 9_000, "width": 1920, "height": 1080,
        "frame_rate": { "numerator": 25, "denominator": 1 }, "has_sound": true
    });
    footage
        .studio
        .member
        .call_with_token(token, SOURCES_PATH, Some(source))
        .await;
    let back = footage.stories().await[0]["videos"][0].clone();

    assert_eq!(
        (&gone["look"], &gone["transcript"]),
        (&Value::Null, &Value::Null)
    );
    let working = json!({ "kind": "working" });
    assert_eq!((&back["look"], &back["transcript"]), (&working, &working));
}
