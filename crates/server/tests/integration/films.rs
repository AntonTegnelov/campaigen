//! A story rendered from its plan by the worker that has its videos, watched
//! and accepted by a member, and kept as a video that can be narrated.

use crate::plans::Planned;
use crate::stills::worker;
use crate::support::{Member, Response};
use crate::takes::{MP4, WEBM};
use axum::http::StatusCode;
use campaigen_worker_api::{CLAIM_PATH, SOURCES_PATH, report_path, short_path};
use serde_json::{Value, json};
use sqlx::PgPool;

/// A story planned as two stretches of the short video, and a worker that
/// has every video and nothing else to do.
struct Filmed {
    planned: Planned,
    token: String,
}

impl Filmed {
    async fn new(db: &PgPool) -> Self {
        let planned = Planned::new(db).await;
        let token = worker(db, &planned.told.footage.studio, "Editing machine").await;
        let path = format!("/stories/{}/parts", planned.told.story);
        for (from_ms, line) in [(0, "It was too strong."), (4_000, "")] {
            let mut part = planned.footage(from_ms, from_ms + 4_000, 1);
            part["line"] = json!(line);
            planned.call("POST", &path, Some(part)).await;
        }
        sqlx::query("delete from worker_jobs")
            .execute(db)
            .await
            .unwrap();
        Self { planned, token }
    }

    async fn ask(&self, wide: bool) -> Response {
        let path = format!("/stories/{}/film", self.planned.told.story);
        self.planned
            .call("POST", &path, Some(json!({ "wide": wide })))
            .await
    }

    fn member(&self) -> &Member {
        &self.planned.told.footage.studio.member
    }

    async fn claim(&self) -> Response {
        self.member()
            .call_with_token(&self.token, CLAIM_PATH, None)
            .await
    }

    async fn report(&self, claim: &Value, report: Value) -> StatusCode {
        let path = report_path(claim["claim_id"].as_str().unwrap().parse().unwrap());
        self.member()
            .call_with_token(&self.token, &path, Some(report))
            .await
            .status
    }

    /// Renders what was asked for, as a video whose content hashes to
    /// `hash`; returns its id.
    async fn render(&self, hash: &str) -> String {
        let claim = self.claim().await.body;
        let path = short_path(claim["claim_id"].as_str().unwrap().parse().unwrap());
        self.member()
            .upload_with_token(&self.token, &path, MP4.to_vec())
            .await;
        let source = json!({
            "brand": "Aeriasong", "name": "Story A spell", "content_hash": hash.repeat(32),
            "duration_ms": 8_000, "width": 1920, "height": 1080,
            "frame_rate": { "numerator": 30, "denominator": 1 }, "has_sound": true
        });
        let film = self
            .member()
            .call_with_token(&self.token, SOURCES_PATH, Some(source))
            .await
            .body["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let done = json!({ "kind": "done", "outcome": {
            "kind": "story_rendered", "source_id": film
        }});
        assert_eq!(self.report(&claim, done).await, StatusCode::NO_CONTENT);
        film
    }

    async fn videos(&self) -> Vec<String> {
        let videos = self.planned.call("GET", "/video-sources", None).await.body;
        videos
            .as_array()
            .unwrap()
            .iter()
            .map(|video| video["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[sqlx::test]
async fn a_story_is_rendered_watched_accepted_and_ready_to_be_narrated(db: PgPool) {
    let filmed = Filmed::new(&db).await;

    let asked = filmed.ask(true).await;
    let twice = filmed.ask(true).await;
    let film = filmed.render("ef").await;
    let board = filmed.planned.board().await;
    let video = board["video"]["id"].as_str().unwrap();
    let watched = filmed
        .planned
        .call("GET", &format!("/video-shorts/{video}"), None)
        .await;
    let accepted = filmed
        .planned
        .call(
            "PUT",
            &format!("/story-films/{video}/acceptance"),
            Some(json!({ "accepted": true })),
        )
        .await;
    let another = filmed.ask(false).await;
    let narrations = filmed
        .planned
        .call("GET", &format!("/video-sources/{film}/narrations"), None)
        .await
        .body;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(asked.body["rendering"]["failure"], Value::Null);
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(watched.status, StatusCode::OK);
    assert_eq!(accepted.body["video"]["accepted"], true);
    assert_eq!(accepted.body["film_id"], film);
    assert_eq!(another.status, StatusCode::CONFLICT);
    assert_eq!(narrations[0]["title"], "A spell too strong");
    assert_eq!(narrations[0]["lines"][0]["text"], "It was too strong.");
    assert_eq!(narrations[0]["to_ms"], 8_000);
}

#[sqlx::test]
async fn the_worker_gets_the_pieces_in_order_and_what_they_show(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    filmed.ask(false).await;

    let work = filmed.claim().await.body["work"].clone();

    assert_eq!(work["kind"], "render_story");
    assert_eq!(work["brand"], "Aeriasong");
    let story = &work["story"];
    assert_eq!(story["wide"], false);
    assert_eq!(story["pieces"][0]["line"], "It was too strong.");
    assert_eq!(story["pieces"][0]["shown_ms"], 4_000);
    assert_eq!(story["pieces"][1]["shows"]["from_ms"], 4_000);
    assert_eq!(story["pieces"][1]["shows"]["has_sound"], false);
}

#[sqlx::test]
async fn another_film_takes_the_place_of_the_last_unless_somebody_recorded_for_it(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    filmed.ask(true).await;
    let first = filmed.render("e1").await;
    filmed.ask(true).await;
    let second = filmed.render("e2").await;
    let after_second = filmed.videos().await;
    let narrations = filmed
        .planned
        .call("GET", &format!("/video-sources/{second}/narrations"), None)
        .await
        .body;
    let studio = &filmed.planned.told.footage.studio;
    let takes = format!(
        "{}/narrations/{}/takes?offset_ms=0",
        studio.parabel,
        narrations[0]["id"].as_str().unwrap()
    );
    let recorded = filmed
        .member()
        .submit(&takes, &[("script", b"Said."), ("sound", WEBM)])
        .await;

    filmed.ask(true).await;
    let third = filmed.render("e3").await;
    let after_third = filmed.videos().await;

    assert!(!after_second.contains(&first) && after_second.contains(&second));
    assert_eq!(recorded.status, StatusCode::CREATED);
    assert!(after_third.contains(&second) && after_third.contains(&third));
}

#[sqlx::test]
async fn a_film_somebody_made_a_short_of_is_kept(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    filmed.ask(true).await;
    let first = filmed.render("e1").await;
    sqlx::query(
        "insert into video_cuts (organisation_id, source_id, from_ms, to_ms, title, why, status,
                                 decided_by, decided_at)
         select s.organisation_id, s.id, 0, 5000, 'Look', 'Why', 'approved', u.id, now()
         from video_sources s, users u where s.id = $1::uuid limit 1",
    )
    .bind(&first)
    .execute(&db)
    .await
    .unwrap();

    filmed.ask(true).await;
    filmed.render("e2").await;

    assert!(filmed.videos().await.contains(&first));
}

#[sqlx::test]
async fn the_script_follows_the_storys_lines_until_a_member_writes_another(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    let planned = &filmed.planned;
    let first = planned.board().await["parts"][0]["id"].clone();
    let part = format!("/story-parts/{}", first.as_str().unwrap());
    let say = |line: &str| {
        let mut part = planned.footage(0, 4_000, 1);
        part["line"] = json!(line);
        part
    };
    let script = async |film: &str| {
        let path = format!("/video-sources/{film}/narrations");
        planned.call("GET", &path, None).await.body[0].clone()
    };

    filmed.ask(true).await;
    filmed.render("e1").await;
    planned
        .call("PUT", &part, Some(say("Far too strong.")))
        .await;
    filmed.ask(true).await;
    // The same pictures are the same video.
    let film = filmed.render("e1").await;
    let followed = script(&film).await;
    let own = json!({ "title": "Mine", "from_ms": 0, "to_ms": 8_000, "script": "My words." });
    let path = format!("/narrations/{}", followed["id"].as_str().unwrap());
    planned.call("PUT", &path, Some(own)).await;
    filmed.ask(true).await;
    filmed.render("e1").await;

    assert_eq!(followed["lines"][0]["text"], "Far too strong.");
    assert_eq!(script(&film).await["lines"][0]["text"], "My words.");
}

#[sqlx::test]
async fn a_waiting_film_follows_its_videos_to_another_computer(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    filmed.ask(true).await;
    let input = json!({ "name": "Laptop" });
    let laptop = filmed.planned.call("POST", "/workers", Some(input)).await;
    let laptop = laptop.body["token"].as_str().unwrap().to_owned();
    // Its first job is to check its programs.
    filmed
        .member()
        .call_with_token(&laptop, CLAIM_PATH, None)
        .await;
    let before = filmed
        .member()
        .call_with_token(&laptop, CLAIM_PATH, None)
        .await;

    let source = json!({
        "brand": "Aeriasong", "name": "Spell", "content_hash": "cd".repeat(32),
        "duration_ms": 9_000, "width": 1920, "height": 1080,
        "frame_rate": { "numerator": 25, "denominator": 1 }, "has_sound": false
    });
    filmed
        .member()
        .call_with_token(&laptop, SOURCES_PATH, Some(source))
        .await;
    sqlx::query("delete from worker_jobs where work->>'kind' in ('stills', 'look', 'transcribe')")
        .execute(&db)
        .await
        .unwrap();
    let after = filmed
        .member()
        .call_with_token(&laptop, CLAIM_PATH, None)
        .await;

    assert_eq!(before.status, StatusCode::NO_CONTENT);
    assert_eq!(after.body["work"]["kind"], "render_story");
}

#[sqlx::test]
async fn a_story_is_rendered_only_where_all_its_videos_are_and_at_a_length_there_is(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    let planned = &filmed.planned;
    let path = format!("/stories/{}/parts", planned.told.story);
    let mut far = planned.footage(0, 4_000, 1);
    far["content"]["video_id"] = json!(planned.told.footage.studio.video);
    planned.call("POST", &path, Some(far)).await;
    let input = json!({ "name": "Laptop" });
    planned.call("POST", "/workers", Some(input)).await;
    sqlx::query(
        "update video_sources set worker_id = (select id from workers where name = 'Laptop')
         where name = 'History'",
    )
    .execute(&db)
    .await
    .unwrap();

    let scattered = filmed.ask(true).await;
    sqlx::query("delete from story_parts")
        .execute(&db)
        .await
        .unwrap();
    let empty = filmed.ask(true).await;
    let title = json!({ "line": "", "content": { "kind": "graphic", "duration_ms": 4_000,
        "graphic": { "kind": "title", "title": "Alone", "subtitle": "" }
    }});
    planned.call("POST", &path, Some(title)).await;
    let drawn = filmed.ask(true).await;
    // Any computer can draw it, so none has to be on.
    let nobodys: bool = sqlx::query_scalar(
        "select for_worker_id is null from worker_jobs where work->>'kind' = 'render_story'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("delete from story_videos")
        .execute(&db)
        .await
        .unwrap();
    let without_brand = filmed.ask(true).await;

    assert_eq!(scattered.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        scattered.body["error"]
            .as_str()
            .unwrap()
            .contains("computer")
    );
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(drawn.status, StatusCode::OK, "{}", drawn.body);
    assert!(nobodys);
    assert_eq!(without_brand.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_film_is_not_done_without_its_file_or_with_a_video_of_no_such_worker(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    filmed.ask(true).await;
    let claim = filmed.claim().await.body;
    let done = |source: &str| {
        json!({ "kind": "done", "outcome": {
            "kind": "story_rendered", "source_id": source
        }})
    };
    let own = filmed.planned.told.footage.short.to_string();
    let nobodys = uuid::Uuid::new_v4().to_string();

    let without_file = filmed.report(&claim, done(&own)).await;
    let path = short_path(claim["claim_id"].as_str().unwrap().parse().unwrap());
    filmed
        .member()
        .upload_with_token(&filmed.token, &path, MP4.to_vec())
        .await;
    let without_video = filmed.report(&claim, done(&nobodys)).await;

    assert_eq!(without_file, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(without_video, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn deleting_a_story_ends_the_work_on_its_film_and_strangers_reach_none(db: PgPool) {
    let filmed = Filmed::new(&db).await;
    let story = filmed.planned.told.story.clone();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let strange = stranger
        .call(
            "POST",
            &format!("{norclin}/stories/{story}/film"),
            Some(json!({ "wide": true })),
        )
        .await;
    filmed.ask(true).await;
    let claim = filmed.claim().await.body;

    filmed
        .planned
        .call("DELETE", &format!("/stories/{story}"), None)
        .await;
    let told = filmed.report(&claim, json!({ "kind": "working" })).await;

    assert_eq!(strange.status, StatusCode::NOT_FOUND);
    assert_eq!(told, StatusCode::CONFLICT);
}
