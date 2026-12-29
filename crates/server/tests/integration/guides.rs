//! The guide voice: a worker with a voice reads a narration's script aloud,
//! and the words of the script get their times.

use crate::cuts::Studio;
use crate::support::{Member, Response};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::{CLAIM_PATH, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;

const SOUND: &[u8] = b"\0\0\0\x18ftypM4A sound";

/// A studio whose video has a narration of two lines over ten seconds.
pub struct Narrated {
    pub studio: Studio,
    pub narration: String,
}

pub fn script(text: &str) -> Value {
    json!({ "title": "A spell", "from_ms": 0, "to_ms": 10_000, "script": text })
}

impl Narrated {
    pub async fn new(db: &PgPool) -> Self {
        let studio = Studio::new(db).await;
        let path = format!("/video-sources/{}/narrations", studio.video);
        let added = studio
            .call(
                "POST",
                &path,
                Some(script("We made Aeriasong.\nIt is out now.")),
            )
            .await;
        let narration = added.body[0]["id"].as_str().unwrap().to_owned();
        Self { studio, narration }
    }

    /// Adds a worker whose check finds a guide voice of this `version`;
    /// returns its token.
    async fn worker(&self, version: Option<&str>) -> String {
        let input = json!({ "name": "Editing machine" });
        let added = self.studio.call("POST", "/workers", Some(input)).await;
        let token = added.body["token"].as_str().unwrap().to_owned();
        let check = self.claim(&token).await.body;
        let tools = json!([
            { "name": "ffmpeg", "version": "ffmpeg version 7.1" },
            { "name": "sherpa-onnx", "version": "runs", "optional": true },
            { "name": "guide voice", "version": version, "optional": true }
        ]);
        let done = json!({ "kind": "done", "outcome": { "kind": "tools", "tools": tools } });
        assert_eq!(
            self.report(&token, &check, done).await,
            StatusCode::NO_CONTENT
        );
        token
    }

    async fn ask(&self, language: &str) -> Response {
        let path = format!("/narrations/{}/guide", self.narration);
        self.studio
            .call("POST", &path, Some(json!({ "language": language })))
            .await
    }

    async fn guide(&self) -> Value {
        let path = format!("/video-sources/{}/narrations", self.studio.video);
        self.studio.call("GET", &path, None).await.body[0]["guide"].clone()
    }

    pub async fn claim(&self, token: &str) -> Response {
        self.studio
            .member
            .call_with_token(token, CLAIM_PATH, None)
            .await
    }

    pub async fn report(&self, token: &str, claim: &Value, report: Value) -> StatusCode {
        let path = report_path(claim["claim_id"].as_str().unwrap().parse().unwrap());
        self.studio
            .member
            .call_with_token(token, &path, Some(report))
            .await
            .status
    }
}

fn spoken(sound: &[u8], lines: &Value) -> Value {
    json!({ "kind": "part", "part": {
        "kind": "spoken", "sound_base64": STANDARD.encode(sound), "lines": lines,
        "words": [
            { "text": "We", "from_ms": 0, "to_ms": 300 },
            { "text": "made", "from_ms": 300, "to_ms": 700 },
            { "text": "area", "from_ms": 700, "to_ms": 1_200 },
            { "text": "song.", "from_ms": 1_200, "to_ms": 1_900 }
        ]
    }})
}

fn both_lines() -> Value {
    json!([{ "from_ms": 0, "to_ms": 2_000 }, { "from_ms": 2_400, "to_ms": 4_000 }])
}

fn done() -> Value {
    json!({ "kind": "done", "outcome": { "kind": "spoken" } })
}

#[sqlx::test]
async fn a_script_is_read_aloud_and_its_words_get_their_times(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker(Some("supertonic")).await;

    let asked = narrated.ask("en").await;
    let twice = narrated.ask("en").await;
    let claim = narrated.claim(&token).await.body;
    let kept = narrated
        .report(&token, &claim, spoken(SOUND, &both_lines()))
        .await;
    narrated.report(&token, &claim, done()).await;
    let path = format!("/narrations/{}/guide", narrated.narration);
    let sound = narrated.studio.call("GET", &path, None).await;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(asked.body[0]["guide"], json!({ "kind": "working" }));
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(
        claim["work"]["lines"],
        json!(["We made Aeriasong.", "It is out now."])
    );
    assert_eq!(kept, StatusCode::NO_CONTENT);
    let guide = narrated.guide().await;
    assert_eq!(guide["kind"], "ready", "{guide}");
    assert_eq!(
        (&guide["spoken_ms"], &guide["spare_ms"]),
        (&json!(4_000), &json!(6_000))
    );
    assert_eq!(
        guide["lines"][0]["words"][2],
        json!({ "text": "Aeriasong.", "from_ms": 700, "to_ms": 2_000 })
    );
    assert_eq!(sound.status, StatusCode::OK);
    assert_eq!(sound.body.as_str().unwrap().as_bytes(), SOUND);
}

#[sqlx::test]
async fn only_a_script_that_changed_has_to_be_read_again(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker(Some("supertonic")).await;
    narrated.ask("en").await;
    let claim = narrated.claim(&token).await.body;
    narrated
        .report(&token, &claim, spoken(SOUND, &both_lines()))
        .await;
    narrated.report(&token, &claim, done()).await;
    let path = format!("/narrations/{}", narrated.narration);

    let moved = json!({
        "title": "Moved", "from_ms": 0, "to_ms": 3_000,
        "script": "We made Aeriasong.\n\nIt is out now."
    });
    let moved = narrated.studio.call("PUT", &path, Some(moved)).await;
    let changed = narrated
        .studio
        .call("PUT", &path, Some(script("We made a game.")))
        .await;

    assert_eq!(moved.body[0]["guide"]["spare_ms"], -1_000);
    assert_eq!(changed.body[0]["guide"], Value::Null);
}

#[sqlx::test]
async fn a_guide_there_is_stays_when_reading_it_again_fails(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker(Some("supertonic")).await;
    narrated.ask("en").await;
    let claim = narrated.claim(&token).await.body;
    narrated
        .report(&token, &claim, spoken(SOUND, &both_lines()))
        .await;
    narrated.report(&token, &claim, done()).await;

    narrated.ask("sv").await;
    let again = narrated.claim(&token).await.body;
    let failed = json!({ "kind": "failed", "reason": "no voice" });
    narrated.report(&token, &again, failed).await;

    let guide = narrated.guide().await;
    assert_eq!(
        (&guide["kind"], &guide["language"], &guide["failure"]),
        (&json!("ready"), &json!("en"), &json!("no voice"))
    );
}

#[sqlx::test]
async fn a_reading_of_a_script_that_changed_meanwhile_is_not_taken(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker(Some("supertonic")).await;
    narrated.ask("en").await;
    let claim = narrated.claim(&token).await.body;
    let path = format!("/narrations/{}", narrated.narration);
    narrated
        .studio
        .call("PUT", &path, Some(script("We made a game.")))
        .await;

    let late = narrated
        .report(&token, &claim, spoken(SOUND, &both_lines()))
        .await;

    assert_eq!(late, StatusCode::CONFLICT);
    assert_eq!(narrated.guide().await, Value::Null);
}

#[sqlx::test]
async fn what_is_no_reading_of_the_script_is_refused(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker(Some("supertonic")).await;
    narrated.ask("en").await;
    let claim = narrated.claim(&token).await.body;
    let one_line = json!([{ "from_ms": 0, "to_ms": 2_000 }]);

    let page = narrated
        .report(&token, &claim, spoken(b"<script></script>", &both_lines()))
        .await;
    let short = narrated
        .report(&token, &claim, spoken(SOUND, &one_line))
        .await;
    let nothing = narrated.report(&token, &claim, done()).await;

    assert_eq!(page, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(short, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(nothing, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_worker_without_a_voice_does_all_other_work(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let silent = narrated.worker(None).await;

    let without = narrated.ask("en").await;
    let speaking = narrated.worker(Some("supertonic")).await;
    let asked = narrated.ask("sv").await;
    let passed_over = narrated.claim(&silent).await;
    let given = narrated.claim(&speaking).await;
    let equipped: i64 = sqlx::query_scalar("select count(*) from equipped_workers")
        .fetch_one(&db)
        .await
        .unwrap();

    assert_eq!(without.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(passed_over.status, StatusCode::NO_CONTENT);
    assert_eq!(given.body["work"]["language"], "sv");
    assert_eq!(equipped, 2);
}

#[sqlx::test]
async fn a_script_is_read_in_a_language_and_at_a_length_a_voice_can(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    narrated.worker(Some("supertonic")).await;

    let unsaid = narrated.ask("auto").await;
    let path = format!("/narrations/{}", narrated.narration);
    narrated
        .studio
        .call("PUT", &path, Some(script(&"Far too long. ".repeat(500))))
        .await;
    let long = narrated.ask("en").await;

    assert_eq!(unsaid.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(long.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn another_organisation_neither_asks_for_nor_hears_a_guide(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let path = format!("{norclin}/narrations/{}/guide", narrated.narration);

    let asked = stranger
        .call("POST", &path, Some(json!({ "language": "en" })))
        .await;
    let heard = stranger.call("GET", &path, None).await;

    assert_eq!(asked.status, StatusCode::NOT_FOUND);
    assert_eq!(heard.status, StatusCode::NOT_FOUND);
}
