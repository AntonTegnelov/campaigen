//! Still frames of cuts: taken by the worker that has the video, for each
//! cut where its middle is.

use crate::cuts::{Studio, cut};
use crate::support::{Member, Response};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::{CLAIM_PATH, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;

const JPEG: [u8; 5] = [0xff, 0xd8, 0xff, 1, 2];

/// A studio with two proposed cuts, from 30 to 60 and from 100 to 140
/// seconds, and a worker that has the video.
struct Pictured {
    studio: Studio,
    token: String,
}

impl Pictured {
    async fn new(db: &PgPool) -> Self {
        let studio = Studio::new(db).await;
        let token = worker(db, &studio, "Editing machine").await;
        studio
            .find(vec![Ok(vec![cut(3, 5, "First"), cut(10, 13, "Second")])])
            .await;
        Self { studio, token }
    }

    async fn claim(&self) -> Response {
        self.studio
            .member
            .call_with_token(&self.token, CLAIM_PATH, None)
            .await
    }

    async fn report(&self, claim: &Value, report: Value) -> StatusCode {
        let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
        self.studio
            .member
            .call_with_token(&self.token, &report_path(claim_id), Some(report))
            .await
            .status
    }

    /// Sends a picture for every still of the claimed job, and ends it.
    async fn take_all(&self, claim: &Value) {
        for still in claim["work"]["stills"].as_array().unwrap() {
            let sent = self.report(claim, part(still, &JPEG)).await;
            assert_eq!(sent, StatusCode::NO_CONTENT);
        }
        let done = json!({ "kind": "done", "outcome": { "kind": "stills_taken" } });
        assert_eq!(self.report(claim, done).await, StatusCode::NO_CONTENT);
    }

    /// Where the still of each cut is from.
    async fn stills(&self) -> Vec<Value> {
        self.studio.board().await["cuts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cut| cut["still_at_ms"].clone())
            .collect()
    }

    async fn cut_id(&self, place: usize) -> String {
        self.studio.board().await["cuts"][place]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn move_cut(&self, id: &str, from_ms: i64, to_ms: i64) {
        let input = json!({ "title": "Moved", "from_ms": from_ms, "to_ms": to_ms });
        let moved = self
            .studio
            .call("PUT", &format!("/video-cuts/{id}"), Some(input))
            .await;
        assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    }
}

/// Adds a worker with nothing to check that has the video; returns its
/// token.
pub async fn worker(db: &PgPool, studio: &Studio, name: &str) -> String {
    let added = studio
        .call("POST", "/workers", Some(json!({ "name": name })))
        .await;
    sqlx::query("delete from worker_jobs where work->>'kind' = 'check_tools'")
        .execute(db)
        .await
        .unwrap();
    sqlx::query("update video_sources set worker_id = (select id from workers where name = $1)")
        .bind(name)
        .execute(db)
        .await
        .unwrap();
    added.body["token"].as_str().unwrap().to_owned()
}

fn part(still: &Value, picture: &[u8]) -> Value {
    json!({ "kind": "part", "part": {
        "kind": "still", "still": still, "jpeg_base64": STANDARD.encode(picture)
    }})
}

#[sqlx::test]
async fn every_cut_gets_a_still_of_its_middle(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let before = pictured.stills().await;

    let claim = pictured.claim().await.body;
    pictured.take_all(&claim).await;
    let nothing_left = pictured.claim().await;

    assert_eq!(before, [Value::Null, Value::Null]);
    let moments: Vec<&Value> = claim["work"]["stills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|still| &still["at_ms"])
        .collect();
    assert_eq!(moments, [45_000, 120_000]);
    assert_eq!(pictured.stills().await, [45_000, 120_000]);
    assert_eq!(nothing_left.status, StatusCode::NO_CONTENT);
    let path = format!("/video-cuts/{}/still", pictured.cut_id(0).await);
    let picture = pictured
        .studio
        .call("GET", &format!("{path}?at=45000"), None)
        .await;
    let of_another_moment = pictured
        .studio
        .call("GET", &format!("{path}?at=35000"), None)
        .await;
    assert_eq!(picture.status, StatusCode::OK);
    assert_eq!(of_another_moment.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn changes_before_the_job_is_claimed_make_one_job_of_how_things_are_then(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let first = pictured.cut_id(0).await;
    let second = pictured.cut_id(1).await;

    pictured.move_cut(&first, 20_000, 60_000).await;
    pictured.move_cut(&first, 10_000, 60_000).await;
    pictured.studio.decide(&second, "declined").await;
    let claim = pictured.claim().await.body;
    pictured.take_all(&claim).await;
    let nothing_left = pictured.claim().await;

    assert_eq!(
        claim["work"]["stills"],
        json!([{ "cut_id": first, "at_ms": 35_000 }])
    );
    assert_eq!(nothing_left.status, StatusCode::NO_CONTENT);
    assert_eq!(pictured.stills().await, [json!(35_000), Value::Null]);
}

#[sqlx::test]
async fn a_still_of_where_the_middle_was_is_not_kept_and_a_new_one_is_taken(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let first = pictured.cut_id(0).await;
    let claim = pictured.claim().await.body;

    pictured.move_cut(&first, 10_000, 60_000).await;
    pictured.take_all(&claim).await;
    let meanwhile = pictured.stills().await;
    let again = pictured.claim().await.body;
    pictured.take_all(&again).await;

    assert_eq!(meanwhile, [Value::Null, json!(120_000)]);
    assert_eq!(again["work"]["stills"][0]["at_ms"], 35_000);
    assert_eq!(pictured.stills().await, [35_000, 120_000]);
}

#[sqlx::test]
async fn only_a_small_jpeg_of_one_of_the_videos_cuts_is_kept(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let claim = pictured.claim().await.body;
    let still = &claim["work"]["stills"][0];
    let mut large = vec![0; 300_001];
    large[..3].copy_from_slice(&JPEG[..3]);

    let page = pictured.report(&claim, part(still, b"<script>")).await;
    let large = pictured.report(&claim, part(still, &large)).await;
    let elsewhere = json!({ "cut_id": uuid::Uuid::new_v4(), "at_ms": 45_000 });
    pictured.report(&claim, part(&elsewhere, &JPEG)).await;

    assert_eq!(page, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(large, StatusCode::UNPROCESSABLE_ENTITY);
    let kept: i64 = sqlx::query_scalar("select count(*) from cut_stills")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(kept, 0);
}

#[sqlx::test]
async fn a_failure_is_shown_until_the_stills_are_taken_after_all(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let claim = pictured.claim().await.body;
    let failed = json!({ "kind": "failed", "reason": "no ffmpeg" });
    pictured.report(&claim, failed).await;
    let failure = pictured.studio.board().await["stills_failure"].clone();

    let path = format!("/video-sources/{}/stills", pictured.studio.video);
    let asked = pictured.studio.call("POST", &path, None).await;
    let claim = pictured.claim().await.body;
    pictured.take_all(&claim).await;

    assert_eq!(failure, "no ffmpeg");
    assert_eq!(asked.body["stills_failure"], Value::Null);
    let board = pictured.studio.board().await;
    assert_eq!(board["stills_failure"], Value::Null);
    assert_eq!(pictured.stills().await, [45_000, 120_000]);
}

#[sqlx::test]
async fn another_organisation_sees_no_still_and_asks_for_none(db: PgPool) {
    let pictured = Pictured::new(&db).await;
    let claim = pictured.claim().await.body;
    pictured.take_all(&claim).await;
    let cut = pictured.cut_id(0).await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let seen = stranger
        .call(
            "GET",
            &format!("{norclin}/video-cuts/{cut}/still?at=45000"),
            None,
        )
        .await;
    let path = format!("{norclin}/video-sources/{}/stills", pictured.studio.video);
    let asked = stranger.call("POST", &path, None).await;

    assert_eq!(seen.status, StatusCode::NOT_FOUND);
    assert_eq!(asked.status, StatusCode::NOT_FOUND);
}
