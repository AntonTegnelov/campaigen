//! Recording a narration: the worker makes a small silent video of the part,
//! and a member's browser sends what it recorded against it.

use crate::guides::{Narrated, script};
use crate::stills::worker;
use crate::support::{Member, Response};
use axum::http::StatusCode;
use campaigen_server::storage::local::LocalDirectory;
use campaigen_server::video::{previews, takes};
use campaigen_worker_api::preview_path;
use serde_json::{Value, json};
use sqlx::PgPool;

pub const MP4: &[u8] = b"\0\0\0\x18ftypisom, the rest of it";
pub const WEBM: &[u8] = b"\x1a\x45\xdf\xa3 recorded";

impl Narrated {
    async fn ask_for_preview(&self) -> Response {
        let path = format!("/narrations/{}/preview", self.narration);
        self.studio.call("POST", &path, None).await
    }

    async fn upload_preview(&self, token: &str, claim: &Value, file: &[u8]) -> StatusCode {
        let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
        self.studio
            .member
            .upload_with_token(token, &preview_path(claim_id), file.to_vec())
            .await
            .status
    }

    pub async fn stored(&self) -> Value {
        let path = format!("/video-sources/{}/narrations", self.studio.video);
        self.studio.call("GET", &path, None).await.body[0].clone()
    }

    pub async fn change(&self, input: Value) -> Response {
        let path = format!("/narrations/{}", self.narration);
        self.studio.call("PUT", &path, Some(input)).await
    }

    pub async fn record(&self, offset_ms: i32, file: &[u8]) -> Response {
        self.record_of("We made Aeriasong.\nIt is out now.", offset_ms, file)
            .await
    }

    async fn record_of(&self, script: &str, offset_ms: i32, file: &[u8]) -> Response {
        let path = format!(
            "{}/narrations/{}/takes?offset_ms={offset_ms}",
            self.studio.parabel, self.narration
        );
        let fields: [(&str, &[u8]); 2] = [("script", script.as_bytes()), ("sound", file)];
        self.studio.member.submit(&path, &fields).await
    }

    pub fn store(&self) -> LocalDirectory {
        LocalDirectory::new(self.studio.store_dir.clone())
    }

    /// How many files of a kind the object store has.
    fn files(&self, kind: &str) -> usize {
        std::fs::read_dir(self.studio.store_dir.join(kind)).map_or(0, Iterator::count)
    }

    /// A worker that has the video and nothing else to do.
    pub async fn worker_with_video(&self, db: &PgPool) -> String {
        let token = worker(db, &self.studio, "Editing machine").await;
        sqlx::query("delete from worker_jobs")
            .execute(db)
            .await
            .unwrap();
        token
    }
}

fn id(value: &Value) -> &str {
    value["id"].as_str().unwrap()
}

#[sqlx::test]
async fn the_part_is_made_small_by_the_worker_that_has_the_video(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;

    let asked = narrated.ask_for_preview().await;
    let twice = narrated.ask_for_preview().await;
    let claim = narrated.claim(&token).await.body;
    let page = narrated.upload_preview(&token, &claim, WEBM).await;
    let made = narrated.upload_preview(&token, &claim, MP4).await;
    let done = json!({ "kind": "done", "outcome": { "kind": "rendered" } });
    let ended = narrated.report(&token, &claim, done).await;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(asked.body[0]["preview"], json!({ "kind": "working" }));
    assert_eq!(asked.body[0]["guide"], Value::Null);
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(
        (&claim["work"]["from_ms"], &claim["work"]["to_ms"]),
        (&json!(0), &json!(10_000))
    );
    assert_eq!(page, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        (made, ended),
        (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT)
    );
    let preview = narrated.stored().await["preview"].clone();
    assert_eq!(preview["kind"], "ready", "{preview}");
    let path = format!("/narration-previews/{}", id(&preview));
    let video = narrated.studio.call("GET", &path, None).await;
    assert_eq!(video.status, StatusCode::OK);
}

#[sqlx::test]
async fn a_part_that_changed_needs_another_preview_and_a_script_does_not(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.ask_for_preview().await;
    let claim = narrated.claim(&token).await.body;
    narrated.upload_preview(&token, &claim, MP4).await;

    let reworded = narrated.change(script("Other words.")).await;
    let mut moved = script("Other words.");
    moved["to_ms"] = json!(8_000);
    let moved = narrated.change(moved).await;
    let deleted = previews::delete_dropped(&db, &narrated.store())
        .await
        .unwrap();

    assert_eq!(reworded.body[0]["preview"]["kind"], "ready");
    assert_eq!(moved.body[0]["preview"], Value::Null);
    assert_eq!((deleted, narrated.files("previews")), (1, 0));
}

#[sqlx::test]
async fn takes_are_kept_heard_and_one_of_them_used(db: PgPool) {
    let narrated = Narrated::new(&db).await;

    let first = narrated.record(120, WEBM).await;
    let second = narrated.record(80, MP4).await;
    let latest = second.body[0]["takes"][0].clone();
    let choice = format!("/narration-takes/{}/choice", id(&latest));
    let chosen = narrated.studio.call("PUT", &choice, None).await;
    let path = format!("/narration-takes/{}", id(&first.body[0]["takes"][0]));
    let heard = narrated.studio.call("GET", &path, None).await;

    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    let take = &first.body[0]["takes"][0];
    assert_eq!(
        (&take["offset_ms"], &take["chosen"], &take["outdated"]),
        (&json!(120), &json!(true), &json!(false))
    );
    assert!(take["recorded_by"].as_str().unwrap().contains('@'));
    assert_eq!(latest["chosen"], false);
    let used: Vec<&Value> = chosen.body[0]["takes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|take| &take["chosen"])
        .collect();
    assert_eq!(used, [&json!(true), &json!(false)]);
    assert_eq!(heard.status, StatusCode::OK);
}

#[sqlx::test]
async fn a_take_of_a_script_that_changed_says_so(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    narrated.record(0, WEBM).await;

    let spaced = narrated
        .change(script("We  made Aeriasong.\n\nIt is out now."))
        .await;
    let changed = narrated.change(script("We made a game.")).await;

    assert_eq!(spaced.body[0]["takes"][0]["outdated"], false);
    assert_eq!(changed.body[0]["takes"][0]["outdated"], true);
}

#[sqlx::test]
async fn a_take_is_of_the_script_it_was_read_from_even_if_that_changed_meanwhile(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    narrated.change(script("We made a game.")).await;

    let late = narrated.record(0, WEBM).await;
    let now = narrated.record_of("We made a game.", 0, WEBM).await;

    assert_eq!(late.body[0]["takes"][0]["outdated"], true);
    assert_eq!(now.body[0]["takes"][0]["outdated"], false);
}

#[sqlx::test]
async fn a_take_of_two_megabytes_and_more_is_kept(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let mut long = WEBM.to_vec();
    long.resize(5_000_000, 7);

    let kept = narrated.record(0, &long).await;

    assert_eq!(kept.status, StatusCode::CREATED, "{}", kept.body);
}

#[sqlx::test]
async fn a_deleted_take_goes_with_its_file_and_so_do_those_of_a_narration(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let first = narrated.record(0, WEBM).await;
    narrated.record(0, WEBM).await;

    let path = format!("/narration-takes/{}", id(&first.body[0]["takes"][0]));
    let left = narrated.studio.call("DELETE", &path, None).await;
    let after_one = takes::delete_dropped(&db, &narrated.store()).await.unwrap();
    let path = format!("/narrations/{}", narrated.narration);
    narrated.studio.call("DELETE", &path, None).await;
    let after_all = takes::delete_dropped(&db, &narrated.store()).await.unwrap();

    assert_eq!(left.body[0]["takes"].as_array().unwrap().len(), 1);
    assert_eq!(left.body[0]["takes"][0]["chosen"], false);
    assert_eq!((after_one, after_all), (1, 1));
    assert_eq!(narrated.files("takes"), 0);
}

#[sqlx::test]
async fn what_no_browser_recorded_is_refused(db: PgPool) {
    let narrated = Narrated::new(&db).await;

    let page = narrated.record(0, b"<script>alert(1)</script>").await;
    let empty = narrated.record(0, b"").await;
    let late = narrated.record(10_001, WEBM).await;

    let path = format!(
        "{}/narrations/{}/takes?offset_ms=0",
        narrated.studio.parabel, narrated.narration
    );
    let unsaid = narrated.studio.member.submit(&path, &[("sound", WEBM)]);
    let unsaid = unsaid.await;

    for refused in [page, empty, late, unsaid] {
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(narrated.files("takes"), 0);
}

#[sqlx::test]
async fn another_organisation_reaches_no_take_or_preview(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let take = narrated.record(0, WEBM).await.body[0]["takes"][0].clone();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let narration = format!("{norclin}/narrations/{}", narrated.narration);
    let one = format!("{norclin}/narration-takes/{}", id(&take));

    let recorded = stranger
        .submit(
            &format!("{narration}/takes?offset_ms=0"),
            &[("script", b"Mine."), ("sound", WEBM)],
        )
        .await;
    let mut answers = vec![recorded];
    for (method, path) in [
        ("POST", format!("{narration}/preview")),
        ("GET", one.clone()),
        ("PUT", format!("{one}/choice")),
        ("DELETE", one),
    ] {
        answers.push(stranger.call(method, &path, None).await);
    }

    for answer in answers {
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    }
}
