//! Transcripts: made by the worker that has the video, kept stretch by
//! stretch, and read and searched on the Videos page.

use crate::support::{Member, Response};
use axum::http::StatusCode;
use campaigen_worker_api::{CLAIM_PATH, SOURCES_PATH, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;

const PARABEL: &str = "Parabel Game Studio";
const MINUTE: u64 = 60_000;

/// A studio whose worker, with no job left, has a video of 30 minutes.
struct Studio {
    db: PgPool,
    member: Member,
    parabel: String,
    token: String,
    video: String,
}

impl Studio {
    async fn new(db: &PgPool) -> Self {
        let member = Member::of(db, &[PARABEL]).await;
        let parabel = member.organisation(PARABEL).await;
        let brand = json!({ "name": "Aeriasong" });
        member
            .call("POST", &format!("{parabel}/brands"), Some(brand))
            .await;
        let mut studio = Self {
            db: db.clone(),
            member,
            parabel,
            token: String::new(),
            video: String::new(),
        };
        studio.token = studio.worker("Editing machine").await;
        studio.video = studio.register(&studio.token, true).await;
        studio
    }

    /// Adds a worker that has done its check, and returns its token.
    async fn worker(&self, name: &str) -> String {
        let added = self
            .member
            .call(
                "POST",
                &format!("{}/workers", self.parabel),
                Some(json!({ "name": name })),
            )
            .await;
        sqlx::query("delete from worker_jobs where work->>'kind' = 'check_tools'")
            .execute(&self.db)
            .await
            .unwrap();
        added.body["token"].as_str().unwrap().to_owned()
    }

    async fn register(&self, token: &str, has_sound: bool) -> String {
        let source = json!({
            "brand": "Aeriasong", "name": "History", "content_hash": "ab".repeat(32),
            "duration_ms": 30 * MINUTE, "width": 1920, "height": 1080,
            "frame_rate": { "numerator": 25, "denominator": 1 }, "has_sound": has_sound
        });
        let registered = self
            .member
            .call_with_token(token, SOURCES_PATH, Some(source))
            .await;
        registered.body["id"].as_str().unwrap().to_owned()
    }

    async fn transcribe(&self, language: &str) -> Response {
        let path = format!("{}/video-sources/{}/transcript", self.parabel, self.video);
        self.member
            .call("POST", &path, Some(json!({ "language": language })))
            .await
    }

    async fn claim(&self, token: &str) -> Response {
        self.member.call_with_token(token, CLAIM_PATH, None).await
    }

    async fn report(&self, claim: &Value, report: Value) -> StatusCode {
        let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
        self.member
            .call_with_token(&self.token, &report_path(claim_id), Some(report))
            .await
            .status
    }

    /// The state of the video's transcript, as the Videos page lists it.
    async fn transcript(&self) -> Value {
        self.member
            .call("GET", &format!("{}/video-sources", self.parabel), None)
            .await
            .body[0]["transcript"]
            .clone()
    }

    async fn read(&self, query: &str) -> Value {
        let path = format!(
            "{}/video-sources/{}/transcript{query}",
            self.parabel, self.video
        );
        self.member.call("GET", &path, None).await.body
    }
}

/// A stretch in minutes with each word said for a tenth of a second at the
/// second it names.
fn said(from: u64, to: u64, words: &[(&str, u64)]) -> Value {
    let words: Vec<Value> = words
        .iter()
        .map(|(text, second)| {
            json!({ "text": text, "from_ms": second * 1000, "to_ms": second * 1000 + 100 })
        })
        .collect();
    json!({ "kind": "part", "part": {
        "kind": "said", "from_ms": from * MINUTE, "to_ms": to * MINUTE,
        "language": (!words.is_empty()).then_some("sv"), "words": words
    }})
}

fn done() -> Value {
    json!({ "kind": "done", "outcome": { "kind": "transcribed" } })
}

fn texts(page: &Value) -> Vec<&str> {
    page["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn the_worker_is_told_the_name_the_brand_has_when_it_begins(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;

    sqlx::query("update brands set name = 'Aeria Song'")
        .execute(&db)
        .await
        .unwrap();
    let claim = studio.claim(&studio.token).await.body;

    assert_eq!(claim["work"]["brand"], "Aeria Song");
}

#[sqlx::test]
async fn a_transcript_is_made_in_stretches_and_can_be_read_and_searched(db: PgPool) {
    let studio = Studio::new(&db).await;

    let asked = studio.transcribe("en").await;
    let claim = studio.claim(&studio.token).await.body;
    let first = said(
        0,
        10,
        &[("The", 1), ("first", 1), ("Spell.", 1), ("Balance", 30)],
    );
    studio.report(&claim, first).await;
    let half_way = studio.transcript().await;
    let second = said(10, 30, &[("Rebalancing", 700), ("spells", 700)]);
    studio.report(&claim, second).await;
    let ended = studio.report(&claim, done()).await;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(claim["work"]["kind"], "transcribe");
    assert_eq!(claim["work"]["brand"], "Aeriasong");
    assert_eq!(claim["work"]["source_id"], studio.video.as_str());
    assert_eq!(claim["work"]["from_ms"], 0);
    assert_eq!(
        half_way,
        json!({ "language": "en", "done_ms": 10 * MINUTE, "state": { "kind": "working" } })
    );
    assert_eq!(ended, StatusCode::NO_CONTENT);
    assert_eq!(studio.transcript().await["state"]["kind"], "finished");
    assert_eq!(
        texts(&studio.read("").await),
        ["The first Spell.", "Balance", "Rebalancing spells"]
    );
    assert_eq!(
        texts(&studio.read("?search=sPELL").await),
        ["The first Spell.", "Rebalancing spells"]
    );
    assert_eq!(
        studio.read("?from_ms=600000").await["lines"][0]["from_ms"],
        700_000
    );
}

#[sqlx::test]
async fn an_interrupted_transcript_goes_on_and_progress_forgives_earlier_interruptions(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let fall_silent = async || {
        sqlx::query("update worker_jobs set heard_at = now() - interval '1 hour'")
            .execute(&db)
            .await
            .unwrap();
    };

    for stretch in 0..5 {
        for _ in 0..2 {
            studio.claim(&studio.token).await;
            fall_silent().await;
        }
        let claim = studio.claim(&studio.token).await.body;
        assert_eq!(claim["work"]["from_ms"], stretch * MINUTE, "{claim}");
        let kept = studio.report(&claim, said(stretch, stretch + 1, &[])).await;
        assert_eq!(kept, StatusCode::NO_CONTENT);
        fall_silent().await;
    }

    assert_eq!(studio.transcript().await["state"]["kind"], "working");
}

#[sqlx::test]
async fn a_stretch_sent_twice_counts_once_and_one_that_does_not_follow_is_refused(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let claim = studio.claim(&studio.token).await.body;
    let first = said(0, 10, &[("Once", 1)]);

    let kept = studio.report(&claim, first.clone()).await;
    let again = studio.report(&claim, first).await;
    let gap = studio.report(&claim, said(11, 20, &[])).await;
    let outside = studio.report(&claim, said(10, 20, &[("Early", 1)])).await;
    let backwards = said(10, 20, &[("Second", 800), ("First", 700)]);
    let backwards = studio.report(&claim, backwards).await;

    assert_eq!(
        (kept, again),
        (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT)
    );
    for refused in [gap, outside, backwards] {
        assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(texts(&studio.read("").await), ["Once"]);
}

#[sqlx::test]
async fn a_stopped_transcript_goes_on_in_its_language_and_starts_over_in_another(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let twice = studio.transcribe("en").await;
    let claim = studio.claim(&studio.token).await.body;
    studio.report(&claim, said(0, 10, &[("Once", 1)])).await;
    let failed = json!({ "kind": "failed", "reason": "no space" });

    studio.report(&claim, failed.clone()).await;
    let stopped = studio.transcript().await;
    studio.transcribe("en").await;
    let goes_on = studio.claim(&studio.token).await.body;
    studio.report(&goes_on, failed).await;
    studio.transcribe("sv").await;
    let anew = studio.claim(&studio.token).await.body;

    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(
        stopped["state"],
        json!({ "kind": "stopped", "reason": "no space" })
    );
    assert_eq!(goes_on["work"]["from_ms"], 10 * MINUTE);
    assert_eq!(anew["work"]["from_ms"], 0);
    assert_eq!(anew["work"]["language"], "sv");
    assert_eq!(texts(&studio.read("").await), [] as [&str; 0]);
}

#[sqlx::test]
async fn a_language_left_open_is_settled_by_the_first_words_and_kept(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("auto").await;
    let claim = studio.claim(&studio.token).await.body;
    studio.report(&claim, said(0, 5, &[])).await;
    let in_silence = studio.transcript().await["language"].clone();
    studio.report(&claim, said(5, 10, &[("Hej", 400)])).await;
    let settled = studio.transcript().await["language"].clone();
    let failed = json!({ "kind": "failed", "reason": "no space" });
    studio.report(&claim, failed).await;

    studio.transcribe("auto").await;
    let goes_on = studio.claim(&studio.token).await.body;

    assert_eq!((in_silence, settled), (json!("auto"), json!("sv")));
    assert_eq!(goes_on["work"]["language"], "sv");
    assert_eq!(goes_on["work"]["from_ms"], 10 * MINUTE);
}

#[sqlx::test]
async fn jobs_follow_the_video_to_the_worker_that_adds_it_again(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let laptop = studio.worker("Laptop").await;

    let before = studio.claim(&laptop).await;
    studio.register(&laptop, true).await;
    let after = studio.claim(&laptop).await;
    studio.register(&studio.token, true).await;
    let while_working = studio.claim(&studio.token).await;
    sqlx::query("update worker_jobs set heard_at = now() - interval '1 hour'")
        .execute(&db)
        .await
        .unwrap();
    let once_silent = studio.claim(&studio.token).await;

    assert_eq!(before.status, StatusCode::NO_CONTENT);
    assert_eq!(after.status, StatusCode::OK);
    assert_eq!(while_working.status, StatusCode::NO_CONTENT);
    assert_eq!(once_silent.status, StatusCode::OK);
}

#[sqlx::test]
async fn a_video_that_cannot_be_transcribed_says_why(db: PgPool) {
    let studio = Studio::new(&db).await;

    let no_language = studio.transcribe("English").await;
    sqlx::query("update video_sources set has_sound = false")
        .execute(&db)
        .await
        .unwrap();
    let silent = studio.transcribe("en").await;
    sqlx::query("update video_sources set has_sound = true, worker_id = null")
        .execute(&db)
        .await
        .unwrap();
    let nowhere = studio.transcribe("en").await;

    assert_eq!(no_language.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(silent.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(silent.body["error"], "the video has no sound");
    assert_eq!(nowhere.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_job_ends_only_with_its_own_kind_of_outcome(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let claim = studio.claim(&studio.token).await.body;
    let tools = json!({ "kind": "done", "outcome": { "kind": "tools", "tools": [] } });

    let refused = studio.report(&claim, tools).await;

    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(studio.transcript().await["state"]["kind"], "working");
}

#[sqlx::test]
async fn forgetting_a_video_takes_its_transcript_and_its_job_along(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let claim = studio.claim(&studio.token).await.body;
    studio.report(&claim, said(0, 10, &[("Once", 1)])).await;

    let path = format!("{}/video-sources/{}", studio.parabel, studio.video);
    let deleted = studio.member.call("DELETE", &path, None).await;
    let lost = studio.report(&claim, said(10, 20, &[])).await;

    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    assert_eq!(lost, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn another_organisation_reads_no_transcript(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.transcribe("en").await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let path = format!("{norclin}/video-sources/{}/transcript", studio.video);

    let read = stranger.call("GET", &path, None).await;
    let start = stranger
        .call("POST", &path, Some(json!({ "language": "en" })))
        .await;

    assert_eq!(read.status, StatusCode::NOT_FOUND);
    assert_eq!(start.status, StatusCode::NOT_FOUND);
}
