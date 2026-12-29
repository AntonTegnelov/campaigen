//! The narrated video: the chosen take laid over its part of the video by
//! the worker that has it, watched and accepted by a member.

use crate::guides::Narrated;
use crate::support::{Member, Response};
use crate::takes::{MP4, WEBM};
use axum::http::StatusCode;
use campaigen_server::video::shorts::delete_dropped;
use campaigen_worker_api::{short_path, take_path};
use serde_json::{Value, json};
use sqlx::PgPool;

impl Narrated {
    async fn narrate(&self, framing: Value, original_sound: bool) -> Response {
        let path = format!("/narrations/{}/video", self.narration);
        let input = json!({ "framing": framing, "original_sound": original_sound });
        self.studio.call("POST", &path, Some(input)).await
    }

    async fn render(&self, token: &str) -> Value {
        let claim = self.claim(token).await.body;
        let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
        let uploaded = self
            .studio
            .member
            .upload_with_token(token, &short_path(claim_id), MP4.to_vec())
            .await;
        assert_eq!(uploaded.status, StatusCode::NO_CONTENT, "{}", uploaded.body);
        let done = json!({ "kind": "done", "outcome": { "kind": "rendered" } });
        assert_eq!(
            self.report(token, &claim, done).await,
            StatusCode::NO_CONTENT
        );
        claim
    }

    async fn accept(&self, video: &Value, accepted: bool) -> Response {
        let id = video["id"].as_str().unwrap();
        let path = format!("/narrated-videos/{id}/acceptance");
        self.studio
            .call("PUT", &path, Some(json!({ "accepted": accepted })))
            .await
    }
}

fn wide() -> Value {
    json!({ "kind": "wide" })
}

#[sqlx::test]
async fn the_chosen_take_is_laid_over_its_part_watched_and_accepted(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.record(120, WEBM).await;

    let asked = narrated.narrate(wide(), true).await;
    let twice = narrated.narrate(wide(), true).await;
    let claim = narrated.render(&token).await;
    let video = narrated.stored().await["video"].clone();
    let path = format!("/video-shorts/{}", video["id"].as_str().unwrap());
    let watched = narrated.studio.call("GET", &path, None).await;
    let accepted = narrated.accept(&video, true).await;
    let another = narrated.narrate(wide(), false).await;

    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(
        asked.body[0]["rendering"],
        json!({ "crop_at": null, "wide": true, "original_sound": true, "failure": null })
    );
    assert_eq!(twice.status, StatusCode::CONFLICT);
    let work = &claim["work"]["narrated"];
    assert_eq!(
        (&work["to_ms"], &work["offset_ms"], &work["framing"]),
        (&json!(10_000), &json!(120), &wide())
    );
    assert_eq!(work["script"], "We made Aeriasong.\nIt is out now.");
    assert_ne!(work["brand"], "");
    assert_eq!(watched.status, StatusCode::OK);
    assert_eq!(accepted.body[0]["video"]["accepted"], true);
    assert_eq!(another.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn the_worker_fetches_the_take_and_nobody_deletes_it_meanwhile(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    let recorded = narrated.record(0, WEBM).await;
    narrated.narrate(wide(), false).await;
    let take = recorded.body[0]["takes"][0]["id"].as_str().unwrap();
    let path = format!("/narration-takes/{take}");

    let kept = narrated.studio.call("DELETE", &path, None).await;
    let claim = narrated.claim(&token).await.body;
    let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
    let fetched = narrated
        .studio
        .member
        .fetch_with_token(&token, &take_path(claim_id))
        .await;
    let failed = json!({ "kind": "failed", "reason": "Nobody is heard" });
    narrated.report(&token, &claim, failed).await;
    let deleted = narrated.studio.call("DELETE", &path, None).await;

    assert_eq!(kept.status, StatusCode::CONFLICT);
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(
        deleted.body[0]["rendering"]["failure"],
        Value::from("Nobody is heard")
    );
}

#[sqlx::test]
async fn another_video_takes_the_place_of_the_first_only_when_it_is_finished(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.record(0, WEBM).await;
    narrated.narrate(wide(), false).await;
    narrated.render(&token).await;
    let first = narrated.stored().await["video"]["id"].clone();

    let cropped = json!({ "kind": "cropped", "at": 250 });
    let asked = narrated.narrate(cropped, false).await;
    narrated.render(&token).await;
    let second = narrated.stored().await["video"].clone();
    let dropped = delete_dropped(&db, &narrated.store()).await.unwrap();

    assert_eq!(asked.body[0]["video"]["id"], first);
    assert_ne!(second["id"], first);
    assert_eq!(
        (&second["crop_at"], &second["wide"]),
        (&json!(250), &json!(false))
    );
    assert_eq!(dropped, 1);
}

#[sqlx::test]
async fn a_narrated_video_goes_with_its_narration(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.record(0, WEBM).await;
    narrated.narrate(wide(), false).await;
    narrated.render(&token).await;

    let path = format!("/narrations/{}", narrated.narration);
    narrated.studio.call("DELETE", &path, None).await;
    let dropped = delete_dropped(&db, &narrated.store()).await.unwrap();

    assert_eq!(dropped, 1);
}

#[sqlx::test]
async fn deleting_a_narration_ends_the_work_on_its_video(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.record(0, WEBM).await;
    narrated.narrate(wide(), false).await;
    let claim = narrated.claim(&token).await.body;

    let path = format!("/narrations/{}", narrated.narration);
    narrated.studio.call("DELETE", &path, None).await;
    let working = json!({ "kind": "working" });
    let told = narrated.report(&token, &claim, working).await;

    assert_eq!(told, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn a_video_is_made_only_of_a_take_with_a_crop_there_is(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    narrated.worker_with_video(&db).await;

    let without = narrated.narrate(wide(), false).await;
    narrated.record(0, WEBM).await;
    let outside = json!({ "kind": "cropped", "at": 1_001 });
    let outside = narrated.narrate(outside, false).await;

    assert_eq!(without.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(outside.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn another_organisation_makes_and_accepts_no_narrated_video(db: PgPool) {
    let narrated = Narrated::new(&db).await;
    let token = narrated.worker_with_video(&db).await;
    narrated.record(0, WEBM).await;
    narrated.narrate(wide(), false).await;
    narrated.render(&token).await;
    let video = narrated.stored().await["video"]["id"].clone();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let narration = &narrated.narration;
    let made = stranger
        .call(
            "POST",
            &format!("{norclin}/narrations/{narration}/video"),
            Some(json!({ "framing": wide(), "original_sound": false })),
        )
        .await;
    let id = video.as_str().unwrap();
    let accepted = stranger
        .call(
            "PUT",
            &format!("{norclin}/narrated-videos/{id}/acceptance"),
            Some(json!({ "accepted": true })),
        )
        .await;

    assert_eq!(made.status, StatusCode::NOT_FOUND);
    assert_eq!(accepted.status, StatusCode::NOT_FOUND);
}
