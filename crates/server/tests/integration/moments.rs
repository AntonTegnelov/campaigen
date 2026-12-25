//! Going through a story's footage: a language model notes the moments that
//! show the story, video by video, and a member strikes some out.

use std::sync::Mutex;

use crate::stories::Footage;
use crate::support::Member;
use axum::http::StatusCode;
use campaigen_server::agents::AgentError;
use campaigen_server::video::moments::{
    FootageReader, FootageWindow, MomentsFuture, NotedMoment, StoryBrief, work_on_searches,
};
use serde_json::{Value, json};
use sqlx::PgPool;

/// A window: its video, its ends in seconds, its lines and its frames.
type Window = (String, i64, i64, usize, usize);

/// Answers what a test sets, in order, and then with nothing.
#[derive(Default)]
pub struct FakeReader {
    answers: Mutex<Vec<Result<Vec<NotedMoment>, AgentError>>>,
    windows: Mutex<Vec<Window>>,
}

impl FakeReader {
    pub fn answering(answers: Vec<Result<Vec<NotedMoment>, AgentError>>) -> Self {
        Self {
            answers: Mutex::new(answers),
            ..Self::default()
        }
    }

    fn windows(&self) -> Vec<Window> {
        self.windows.lock().unwrap().clone()
    }
}

impl FootageReader for FakeReader {
    fn note<'a>(&'a self, brief: &'a StoryBrief, window: FootageWindow<'a>) -> MomentsFuture<'a> {
        assert_eq!(brief.brand, "Aeriasong");
        self.windows.lock().unwrap().push((
            window.video.to_owned(),
            window.from_ms / 1000,
            window.to_ms / 1000,
            window.lines.len(),
            window.frames.len(),
        ));
        let mut answers = self.answers.lock().unwrap();
        let answer = if answers.is_empty() {
            Ok(Vec::new())
        } else {
            answers.remove(0)
        };
        Box::pin(async move { answer })
    }
}

pub fn moment(from_s: i64, to_s: i64, what: &str) -> NotedMoment {
    NotedMoment {
        from_ms: from_s * 1000,
        to_ms: to_s * 1000,
        what: what.to_owned(),
        worth: 3,
    }
}

/// A story of a video of 9 seconds and one of 40 minutes, both looked at.
pub struct Told {
    pub footage: Footage,
    pub story: String,
}

impl Told {
    pub async fn new(db: &PgPool) -> Self {
        let footage = Footage::new(db).await;
        let added = footage.add(footage.story()).await;
        for (video, every_ms) in [(footage.short, 2_000_i64), (footage.studio.video, 8_000)] {
            sqlx::query(
                "with look as (insert into source_looks (source_id, every_ms, finished_at)
                               values ($1, $2, now()) returning source_id, every_ms)
                 insert into source_frames (source_id, at_ms, jpeg)
                 select l.source_id, at_ms, '\\xffd8ff'::bytea
                 from look l join video_sources s on s.id = l.source_id,
                      generate_series(0, s.duration_ms - 1, l.every_ms) at_ms",
            )
            .bind(video)
            .bind(every_ms)
            .execute(db)
            .await
            .unwrap();
        }
        let story = added.body[0]["id"].as_str().unwrap().to_owned();
        Self { footage, story }
    }

    pub async fn ask(&self) -> crate::support::Response {
        let path = format!("/stories/{}/moments", self.story);
        self.footage.studio.call("POST", &path, None).await
    }

    async fn board(&self) -> Value {
        let path = format!("/stories/{}/moments", self.story);
        self.footage.studio.call("GET", &path, None).await.body
    }
}

#[sqlx::test]
async fn the_footage_is_gone_through_window_by_window_and_its_moments_kept(db: PgPool) {
    let told = Told::new(&db).await;
    let reader = FakeReader::answering(vec![
        Ok(vec![moment(2, 5, "The spell kills everyone.")]),
        Ok(vec![
            moment(100, 700, "It is drawn again."),
            moment(900, 901, "Past the window."),
        ]),
    ]);

    let before = told.board().await;
    let asked = told.ask().await;
    let twice = told.ask().await;
    let noted = work_on_searches(&db, &reader).await.unwrap();

    assert_eq!(before["state"], json!({ "kind": "unread" }));
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(asked.body["state"], json!({ "kind": "working" }));
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(noted, 2);
    let windows = reader.windows();
    // Sixty frames at a time: all of the first, and eight minutes of the
    // other.
    assert_eq!(windows[0], ("Spell".to_owned(), 0, 9, 0, 5));
    assert_eq!(windows[1], ("History".to_owned(), 0, 480, 48, 60));
    assert_eq!(windows.len(), 6);
    let board = told.board().await;
    assert_eq!(board["state"], json!({ "kind": "finished" }));
    assert_eq!(board["read_ms"], board["footage_ms"]);
    let moments = board["moments"].as_array().unwrap();
    assert_eq!(moments.len(), 2);
    assert_eq!(moments[0]["frame_at_ms"], 4_000);
    // One that goes on past its window ends with it.
    assert_eq!(moments[1]["to_ms"], 480_000);
}

#[sqlx::test]
async fn a_moment_is_struck_out_and_taken_back_and_shown(db: PgPool) {
    let told = Told::new(&db).await;
    told.ask().await;
    let reader = FakeReader::answering(vec![Ok(vec![moment(2, 5, "It kills everyone.")])]);
    work_on_searches(&db, &reader).await.unwrap();
    let id = told.board().await["moments"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/story-moments/{id}/decision");
    let studio = &told.footage.studio;

    let struck = studio
        .call("PUT", &path, Some(json!({ "struck": true })))
        .await;
    let back = studio
        .call("PUT", &path, Some(json!({ "struck": false })))
        .await;
    let frame = format!("/video-sources/{}/frame?at=4000", told.footage.short);
    let shown = studio.call("GET", &frame, None).await;
    let between = format!("/video-sources/{}/frame?at=4001", told.footage.short);
    let between = studio.call("GET", &between, None).await;

    assert_eq!(struck.body["moments"][0]["struck"], true);
    assert_eq!(back.body["moments"][0]["struck"], false);
    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(between.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn going_through_footage_goes_on_where_it_stopped_and_then_starts_over(db: PgPool) {
    let told = Told::new(&db).await;
    let reader = FakeReader::answering(vec![
        Ok(vec![moment(2, 5, "It kills everyone.")]),
        Err(AgentError::Unavailable("overloaded".to_owned())),
        Err(AgentError::Refused),
    ]);

    told.ask().await;
    work_on_searches(&db, &reader).await.unwrap();
    let stopped = told.board().await;
    told.ask().await;
    work_on_searches(&db, &reader).await.unwrap();
    let finished = told.board().await;
    let anew = told.ask().await.body;

    assert_eq!(stopped["state"]["kind"], "stopped");
    assert_eq!(stopped["read_ms"], 9_000);
    assert_eq!(finished["state"]["kind"], "finished");
    assert_eq!(finished["skipped_ms"], 480_000);
    assert_eq!(finished["moments"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&anew["read_ms"], &anew["moments"]),
        (&json!(0), &json!([]))
    );
}

#[sqlx::test]
async fn changing_a_story_keeps_what_was_noted_in_the_videos_that_stay(db: PgPool) {
    let told = Told::new(&db).await;
    told.ask().await;
    let reader = FakeReader::answering(vec![
        Ok(vec![moment(2, 5, "It kills everyone.")]),
        Ok(vec![moment(10, 20, "It is drawn.")]),
    ]);
    work_on_searches(&db, &reader).await.unwrap();
    let path = format!("/stories/{}", told.story);

    let mut turned = told.footage.story();
    turned["video_ids"] = json!([told.footage.studio.video, told.footage.short]);
    let turned = told.footage.studio.call("PUT", &path, Some(turned)).await;
    let after_turning = told.board().await;
    let mut fewer = told.footage.story();
    fewer["video_ids"] = json!([told.footage.short]);
    told.footage.studio.call("PUT", &path, Some(fewer)).await;
    let after_fewer = told.board().await;

    assert_eq!(turned.status, StatusCode::OK, "{}", turned.body);
    assert_eq!(after_turning["moments"][0]["what"], "It is drawn.");
    assert_eq!(after_turning["moments"].as_array().unwrap().len(), 2);
    assert_eq!(after_fewer["moments"].as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn a_video_is_gone_through_only_once_it_is_transcribed(db: PgPool) {
    let told = Told::new(&db).await;
    told.ask().await;
    sqlx::query("update transcripts set finished_at = null")
        .execute(&db)
        .await
        .unwrap();
    let reader = FakeReader::default();

    work_on_searches(&db, &reader).await.unwrap();

    assert_eq!(reader.windows().len(), 1);
    assert_eq!(told.board().await["state"], json!({ "kind": "unread" }));
}

#[sqlx::test]
async fn a_search_that_stopped_in_a_video_taken_out_since_is_finished(db: PgPool) {
    let told = Told::new(&db).await;
    told.ask().await;
    let reader = FakeReader::answering(vec![
        Ok(vec![moment(2, 5, "It kills everyone.")]),
        Err(AgentError::Unavailable("overloaded".to_owned())),
    ]);
    work_on_searches(&db, &reader).await.unwrap();

    let mut fewer = told.footage.story();
    fewer["video_ids"] = json!([told.footage.short]);
    let path = format!("/stories/{}", told.story);
    told.footage.studio.call("PUT", &path, Some(fewer)).await;

    assert_eq!(told.board().await["state"], json!({ "kind": "finished" }));
}

#[sqlx::test]
async fn a_video_transcribed_anew_has_to_be_gone_through_again(db: PgPool) {
    let told = Told::new(&db).await;
    crate::stills::worker(&db, &told.footage.studio, "Editing machine").await;
    told.ask().await;
    let reader = FakeReader::answering(vec![
        Ok(vec![moment(2, 5, "It kills everyone.")]),
        Ok(vec![moment(10, 20, "It is drawn.")]),
    ]);
    work_on_searches(&db, &reader).await.unwrap();

    let path = format!("/video-sources/{}/transcript", told.footage.studio.video);
    let anew = json!({ "language": "sv" });
    let anew = told.footage.studio.call("POST", &path, Some(anew)).await;
    let board = told.board().await;

    assert_eq!(anew.status, StatusCode::OK, "{}", anew.body);
    assert_eq!(board["state"], json!({ "kind": "unread" }));
    assert_eq!(board["read_ms"], 9_000);
    assert_eq!(board["moments"].as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn footage_nobody_looked_at_or_of_another_organisation_is_not_gone_through(db: PgPool) {
    let footage = Footage::new(&db).await;
    let added = footage.add(footage.story()).await;
    let id = added.body[0]["id"].as_str().unwrap();
    let path = format!("/stories/{id}/moments");
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let unseen = footage.studio.call("POST", &path, None).await;
    let strange = stranger
        .call("GET", &format!("{norclin}{path}"), None)
        .await;

    assert_eq!(unseen.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(strange.status, StatusCode::NOT_FOUND);
}
