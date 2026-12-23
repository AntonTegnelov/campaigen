//! Cuts for shorts: found in a video's transcript by a language model, and
//! adjusted, approved or declined by a member.

use std::sync::Mutex;

use crate::support::{Member, Providers, Response};
use axum::http::StatusCode;
use campaigen_server::agents::AgentError;
use campaigen_server::video::cuts::{
    CutFinder, CutRequest, CutsFuture, FoundCut, work_on_searches,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const MINUTE: i64 = 60_000;

/// Finds the cuts a test sets for each window, in order, and then none.
#[derive(Default)]
struct FakeFinder {
    answers: Mutex<Vec<Result<Vec<FoundCut>, AgentError>>>,
    /// The first and last moment of the lines of each window, in minutes.
    windows: Mutex<Vec<(i64, i64)>>,
}

impl CutFinder for FakeFinder {
    fn find<'a>(&'a self, request: CutRequest<'a>) -> CutsFuture<'a> {
        assert_eq!((request.brand, request.video), ("Aeriasong", "History"));
        let first = request.lines.first().unwrap().from_ms;
        let last = request.lines.last().unwrap().to_ms;
        self.windows
            .lock()
            .unwrap()
            .push((first / MINUTE, last / MINUTE));
        let mut answers = self.answers.lock().unwrap();
        let answer = if answers.is_empty() {
            Ok(Vec::new())
        } else {
            answers.remove(0)
        };
        Box::pin(async move { answer })
    }
}

fn cut(first_line: usize, last_line: usize, title: &str) -> FoundCut {
    FoundCut {
        first_line,
        last_line,
        title: title.to_owned(),
        why: "It stands alone.".to_owned(),
    }
}

/// A studio with a video of 40 minutes, transcribed in lines of ten seconds
/// that say their number in two words of five.
struct Studio {
    db: PgPool,
    member: Member,
    parabel: String,
    video: Uuid,
    finder: FakeFinder,
}

impl Studio {
    async fn new(db: &PgPool) -> Self {
        let providers = Providers {
            finds_cuts: true,
            ..Providers::default()
        };
        let member = Member::with_providers(db, &[PARABEL], providers).await;
        let parabel = member.organisation(PARABEL).await;
        let organisation: Uuid = parabel.rsplit('/').next().unwrap().parse().unwrap();
        let video = sqlx::query_scalar(
            "with brand as (insert into brands (organisation_id, name)
                            values ($1, 'Aeriasong') returning id)
             insert into video_sources
                 (organisation_id, brand_id, name, content_hash, duration_ms, width, height,
                  frame_rate_numerator, frame_rate_denominator, has_sound)
             select $1, id, 'History', repeat('ab', 32), 2400000, 1920, 1080, 25, 1, true
             from brand returning id",
        )
        .bind(organisation)
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query(
            "insert into transcripts (source_id, language, done_ms, finished_at)
             values ($1, 'en', 2400000, now())",
        )
        .bind(video)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "insert into transcript_lines (source_id, from_ms, position, to_ms, text, words)
             select $1, n * 10000, 0, (n + 1) * 10000, 'line ' || n,
                    jsonb_build_array(
                        jsonb_build_object('text', 'line', 'from_ms', n * 10000,
                                           'to_ms', n * 10000 + 5000),
                        jsonb_build_object('text', n::text, 'from_ms', n * 10000 + 5000,
                                           'to_ms', n * 10000 + 10000))
             from generate_series(0, 239) n",
        )
        .bind(video)
        .execute(db)
        .await
        .unwrap();
        Self {
            db: db.clone(),
            member,
            parabel,
            video,
            finder: FakeFinder::default(),
        }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Response {
        self.member
            .call(method, &format!("{}{path}", self.parabel), body)
            .await
    }

    async fn ask(&self) -> Response {
        let path = format!("/video-sources/{}/cuts", self.video);
        self.call("POST", &path, None).await
    }

    async fn board(&self) -> Value {
        let path = format!("/video-sources/{}/cuts", self.video);
        self.call("GET", &path, None).await.body
    }

    /// Asks for cuts and has the finder answer the windows with `answers`.
    async fn find(&self, answers: Vec<Result<Vec<FoundCut>, AgentError>>) -> usize {
        *self.finder.answers.lock().unwrap() = answers;
        let asked = self.ask().await;
        assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
        work_on_searches(&self.db, &self.finder).await.unwrap()
    }

    /// The id of the only cut there is.
    async fn only_cut(&self) -> String {
        let board = self.board().await;
        assert_eq!(board["cuts"].as_array().unwrap().len(), 1, "{board}");
        board["cuts"][0]["id"].as_str().unwrap().to_owned()
    }

    async fn decide(&self, cut: &str, status: &str) -> Response {
        self.call(
            "PUT",
            &format!("/video-cuts/{cut}/decision"),
            Some(json!({ "status": status })),
        )
        .await
    }
}

fn titles(board: &Value) -> Vec<&str> {
    board["cuts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cut| cut["title"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn the_transcript_is_read_in_windows_that_overlap_and_cuts_are_proposed(db: PgPool) {
    let studio = Studio::new(&db).await;

    let proposed = studio
        .find(vec![
            Ok(vec![cut(3, 5, "The spell")]),
            Ok(vec![cut(0, 2, "On the seam")]),
        ])
        .await;

    assert_eq!(proposed, 2);
    assert_eq!(
        *studio.finder.windows.lock().unwrap(),
        [(0, 15), (13, 30), (28, 40)]
    );
    let board = studio.board().await;
    assert_eq!(
        board["search"],
        json!({ "done_ms": 40 * MINUTE, "state": { "kind": "finished" } })
    );
    assert_eq!(titles(&board), ["The spell", "On the seam"]);
    let first = &board["cuts"][0];
    assert_eq!(
        (&first["from_ms"], &first["to_ms"]),
        (&json!(30_000), &json!(60_000))
    );
    assert_eq!(first["text"], "line 3 line 4 line 5");
    assert_eq!(first["why"], "It stands alone.");
    assert_eq!(first["status"], "proposed");
    assert_eq!(board["cuts"][1]["from_ms"], 15 * MINUTE - 90_000);
}

#[sqlx::test]
async fn a_cut_that_cannot_be_or_overlaps_another_is_not_kept(db: PgPool) {
    let studio = Studio::new(&db).await;

    studio
        .find(vec![Ok(vec![
            cut(10, 13, "Best"),
            cut(13, 16, "Overlapping"),
            cut(14, 14, "Too short"),
            cut(20, 40, "Too long"),
            cut(500, 502, "Not in the transcript"),
            cut(14, 16, "Beside it"),
        ])])
        .await;

    assert_eq!(titles(&studio.board().await), ["Best", "Beside it"]);
}

#[sqlx::test]
async fn a_declined_cut_is_not_proposed_again_and_the_others_stay(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.find(vec![Ok(vec![cut(3, 5, "Dull")])]).await;
    let dull = studio.only_cut().await;
    studio.decide(&dull, "declined").await;

    let again = studio
        .find(vec![Ok(vec![cut(3, 6, "Dull again"), cut(9, 11, "New")])])
        .await;

    assert_eq!(again, 1);
    let board = studio.board().await;
    assert_eq!(titles(&board), ["Dull", "New"]);
    assert_eq!(board["cuts"][0]["status"], "declined");
}

#[sqlx::test]
async fn a_search_the_model_fails_at_says_why_and_goes_on_when_asked_again(db: PgPool) {
    let studio = Studio::new(&db).await;

    studio
        .find(vec![
            Ok(vec![cut(3, 5, "Found")]),
            Err(AgentError::Unavailable("overloaded".to_owned())),
        ])
        .await;
    let stopped = studio.board().await;
    studio.finder.windows.lock().unwrap().clear();
    studio.find(Vec::new()).await;

    assert_eq!(stopped["search"]["done_ms"], 15 * MINUTE);
    assert_eq!(stopped["search"]["state"]["kind"], "stopped");
    let reason = stopped["search"]["state"]["reason"].as_str().unwrap();
    assert!(reason.contains("overloaded"), "{reason}");
    assert_eq!(*studio.finder.windows.lock().unwrap(), [(13, 30), (28, 40)]);
    assert_eq!(titles(&studio.board().await), ["Found"]);
}

#[sqlx::test]
async fn a_search_needs_a_transcript_a_model_and_that_none_is_going_on(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.ask().await;
    let twice = studio.ask().await;
    sqlx::query("update transcripts set finished_at = null")
        .execute(&db)
        .await
        .unwrap();
    let unfinished = studio.ask().await;
    let other = Member::of(&db, &["Norclin"]).await;
    let norclin = other.organisation("Norclin").await;
    let path = format!("{norclin}/video-sources/{}/cuts", studio.video);
    let without_model = other.call("POST", &path, None).await;

    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(unfinished.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(without_model.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        without_model.body["error"]
            .as_str()
            .unwrap()
            .contains("no language model")
    );
}

#[sqlx::test]
async fn a_members_cut_ends_at_the_nearest_words(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.find(vec![Ok(vec![cut(3, 5, "The spell")])]).await;
    let id = studio.only_cut().await;
    let update = async |from_ms: i64, to_ms: i64| {
        let input = json!({ "title": "Too strong", "from_ms": from_ms, "to_ms": to_ms });
        studio
            .call("PUT", &format!("/video-cuts/{id}"), Some(input))
            .await
    };

    let moved = update(24_000, 66_000).await;
    let backwards = update(66_000, 24_000).await;
    let too_long = update(0, 200_000).await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    let cut = &moved.body["cuts"][0];
    assert_eq!(cut["title"], "Too strong");
    assert_eq!(
        (&cut["from_ms"], &cut["to_ms"]),
        (&json!(25_000), &json!(65_000))
    );
    assert_eq!(cut["text"], "2 line 3 line 4 line 5 line");
    assert_eq!(backwards.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(too_long.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_decision_can_be_changed_and_taken_back(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.find(vec![Ok(vec![cut(3, 5, "The spell")])]).await;
    let id = studio.only_cut().await;

    for status in ["approved", "declined", "proposed"] {
        let decided = studio.decide(&id, status).await;

        assert_eq!(decided.status, StatusCode::OK, "{}", decided.body);
        assert_eq!(decided.body["cuts"][0]["status"], status);
    }
}

#[sqlx::test]
async fn another_organisation_neither_sees_nor_changes_cuts(db: PgPool) {
    let studio = Studio::new(&db).await;
    studio.find(vec![Ok(vec![cut(3, 5, "The spell")])]).await;
    let id = studio.only_cut().await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let seen = stranger
        .call(
            "GET",
            &format!("{norclin}/video-sources/{}/cuts", studio.video),
            None,
        )
        .await;
    let decided = stranger
        .call(
            "PUT",
            &format!("{norclin}/video-cuts/{id}/decision"),
            Some(json!({ "status": "approved" })),
        )
        .await;

    assert_eq!(seen.status, StatusCode::NOT_FOUND);
    assert_eq!(decided.status, StatusCode::NOT_FOUND);
}
