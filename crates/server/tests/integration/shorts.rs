//! Shorts: an approved cut rendered by the worker that has the video, kept
//! in the object store, and accepted or asked for again by a member.

use crate::cuts::{Studio, cut};
use crate::stills::worker;
use crate::support::{Member, Response};
use axum::http::StatusCode;
use campaigen_server::storage::local::LocalDirectory;
use campaigen_server::video::shorts::delete_dropped;
use campaigen_worker_api::{CLAIM_PATH, report_path, short_path};
use serde_json::{Value, json};
use sqlx::PgPool;

/// What the fake worker uploads: the start of an MP4 file.
const MP4: &[u8] = b"\0\0\0\x18ftypisom, the rest of it";

/// A studio with one approved cut, from 30 to 60 seconds, and a worker that
/// has the video and nothing else to do.
struct Approved {
    db: PgPool,
    studio: Studio,
    token: String,
    cut: String,
}

impl Approved {
    async fn new(db: &PgPool) -> Self {
        let studio = Studio::new(db).await;
        studio.find(vec![Ok(vec![cut(3, 5, "The spell")])]).await;
        let token = worker(db, &studio, "Editing machine").await;
        let cut = studio.only_cut().await;
        let approved = Self {
            db: db.clone(),
            studio,
            token,
            cut,
        };
        approved.decide("approved").await;
        sqlx::query("delete from worker_jobs")
            .execute(db)
            .await
            .unwrap();
        approved
    }

    async fn decide(&self, status: &str) -> Response {
        let path = format!("/video-cuts/{}/decision", self.cut);
        let decision = json!({ "status": status });
        self.studio.call("PUT", &path, Some(decision)).await
    }

    async fn ask(&self, crop_at: Value) -> Response {
        let path = format!("/video-cuts/{}/short", self.cut);
        let input = json!({ "crop_at": crop_at });
        self.studio.call("POST", &path, Some(input)).await
    }

    async fn claim(&self) -> Value {
        let claimed = self
            .studio
            .member
            .call_with_token(&self.token, CLAIM_PATH, None)
            .await;
        assert_eq!(claimed.status, StatusCode::OK);
        claimed.body
    }

    async fn upload(&self, claim: &Value, file: &[u8]) -> Response {
        let claim_id = claim["claim_id"].as_str().unwrap().parse().unwrap();
        self.studio
            .member
            .upload_with_token(&self.token, &short_path(claim_id), file.to_vec())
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

    async fn done(&self, claim: &Value) -> StatusCode {
        let done = json!({ "kind": "done", "outcome": { "kind": "rendered" } });
        self.report(claim, done).await
    }

    /// Asks for a short and has the worker render it; returns its id.
    async fn render(&self) -> String {
        let asked = self.ask(Value::Null).await;
        assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
        let claim = self.claim().await;
        let uploaded = self.upload(&claim, MP4).await;
        assert_eq!(uploaded.status, StatusCode::NO_CONTENT, "{}", uploaded.body);
        assert_eq!(self.done(&claim).await, StatusCode::NO_CONTENT);
        self.short().await["id"].as_str().unwrap().to_owned()
    }

    async fn short(&self) -> Value {
        self.studio.board().await["cuts"][0]["short"].clone()
    }

    async fn rendering(&self) -> Value {
        self.studio.board().await["cuts"][0]["rendering"].clone()
    }

    async fn accept(&self, id: &str, accepted: bool) -> Response {
        let path = format!("/video-shorts/{id}/acceptance");
        let acceptance = json!({ "accepted": accepted });
        self.studio.call("PUT", &path, Some(acceptance)).await
    }

    async fn delete_dropped(&self) -> usize {
        let store = LocalDirectory::new(self.studio.store_dir.clone());
        delete_dropped(&self.db, &store).await.unwrap()
    }

    /// The names of the shorts in the object store.
    fn files(&self) -> Vec<String> {
        let folder = self.studio.store_dir.join("shorts");
        std::fs::read_dir(folder).map_or_else(
            |_| Vec::new(),
            |files| {
                files
                    .map(|file| file.unwrap().file_name().into_string().unwrap())
                    .collect()
            },
        )
    }
}

#[sqlx::test]
async fn an_approved_cut_is_rendered_with_its_words_watched_and_accepted(db: PgPool) {
    let approved = Approved::new(&db).await;

    let asked = approved.ask(json!(250)).await;
    let claim = approved.claim().await;
    let uploaded = approved.upload(&claim, MP4).await;
    let done = approved.done(&claim).await;

    assert_eq!(
        asked.body["cuts"][0]["rendering"],
        json!({ "crop_at": 250, "wide": false, "original_sound": false, "failure": null })
    );
    let short = &claim["work"]["short"];
    assert_eq!(
        (&short["from_ms"], &short["to_ms"], &short["crop_at"]),
        (&json!(30_000), &json!(60_000), &json!(250))
    );
    let words: Vec<&str> = short["words"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word["text"].as_str().unwrap())
        .collect();
    assert_eq!(words, ["line", "3", "line", "4", "line", "5"]);
    assert_eq!(uploaded.status, StatusCode::NO_CONTENT);
    assert_eq!(done, StatusCode::NO_CONTENT);
    let rendered = approved.short().await;
    let id = rendered["id"].as_str().unwrap();
    assert_eq!(
        rendered,
        json!({ "id": id, "crop_at": 250, "wide": false, "original_sound": false, "size_bytes": MP4.len(), "accepted": false })
    );
    assert_eq!(approved.rendering().await, Value::Null);
    let watched = approved
        .studio
        .call("GET", &format!("/video-shorts/{id}"), None)
        .await;
    assert_eq!(watched.body, String::from_utf8_lossy(MP4).as_ref());
    let accepted = approved.accept(id, true).await;
    assert_eq!(accepted.body["cuts"][0]["short"]["accepted"], true);
}

#[sqlx::test]
async fn a_player_gets_the_part_of_a_short_it_asks_for(db: PgPool) {
    let approved = Approved::new(&db).await;
    let id = approved.render().await;
    let uri = format!("{}/video-shorts/{id}", approved.studio.parabel);
    let size = MP4.len();

    let member = &approved.studio.member;
    let (middle, of_middle, brand) = member.part_of(&uri, "bytes=4-7").await;
    let (end, of_end, rest) = member.part_of(&uri, "bytes=-2").await;
    let (outside, of_outside, _) = member.part_of(&uri, "bytes=9999999999999999999-").await;

    assert_eq!(middle, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        (of_middle, brand),
        (format!("bytes 4-7/{size}"), "ftyp".to_owned())
    );
    assert_eq!(end, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        (of_end, rest),
        (
            format!("bytes {}-{}/{size}", size - 2, size - 1),
            "it".to_owned()
        )
    );
    assert_eq!(outside, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(of_outside, format!("bytes */{size}"));
}

#[sqlx::test]
async fn another_render_takes_the_place_of_the_short_and_its_file(db: PgPool) {
    let approved = Approved::new(&db).await;

    let first = approved.render().await;
    let second = approved.render().await;
    let deleted = approved.delete_dropped().await;

    assert_ne!(first, second);
    assert_eq!(deleted, 1);
    assert_eq!(approved.files(), [format!("{second}.mp4")]);
    let old = approved
        .studio
        .call("GET", &format!("/video-shorts/{first}"), None)
        .await;
    assert_eq!(old.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn an_accepted_short_is_neither_replaced_nor_dropped_until_that_is_taken_back(db: PgPool) {
    let approved = Approved::new(&db).await;
    let id = approved.render().await;
    approved.accept(&id, true).await;

    let another = approved.ask(Value::Null).await;
    let taken_back = approved.decide("proposed").await;
    let kept = approved.short().await;
    approved.accept(&id, false).await;
    let after = approved.decide("proposed").await;

    assert_eq!(another.status, StatusCode::CONFLICT);
    assert_eq!(taken_back.status, StatusCode::CONFLICT);
    assert_eq!(kept["id"], id.as_str());
    assert_eq!(after.status, StatusCode::OK);
    assert_eq!(approved.short().await, Value::Null);
    assert_eq!(approved.delete_dropped().await, 1);
    assert_eq!(approved.files(), [] as [String; 0]);
}

#[sqlx::test]
async fn a_short_stays_until_another_is_finished(db: PgPool) {
    let approved = Approved::new(&db).await;
    let id = approved.render().await;

    approved.ask(json!(0)).await;
    let while_working = approved.short().await;
    let claim = approved.claim().await;
    let failed = json!({ "kind": "failed", "reason": "the video was moved" });
    approved.report(&claim, failed).await;
    approved.delete_dropped().await;

    assert_eq!(while_working["id"], id.as_str());
    assert_eq!(approved.short().await["id"], id.as_str());
    assert_eq!(approved.files(), [format!("{id}.mp4")]);
}

#[sqlx::test]
async fn accepting_a_short_ends_the_work_on_another(db: PgPool) {
    let approved = Approved::new(&db).await;
    let id = approved.render().await;
    approved.ask(json!(0)).await;
    let claim = approved.claim().await;

    approved.accept(&id, true).await;
    let uploaded = approved.upload(&claim, MP4).await;

    assert_eq!(uploaded.status, StatusCode::CONFLICT);
    assert_eq!(approved.short().await["id"], id.as_str());
    assert_eq!(approved.rendering().await, Value::Null);
}

#[sqlx::test]
async fn a_second_upload_leaves_the_short_as_it_was_accepted(db: PgPool) {
    let approved = Approved::new(&db).await;
    approved.ask(Value::Null).await;
    let claim = approved.claim().await;
    approved.upload(&claim, MP4).await;
    let first = approved.short().await;
    approved.accept(first["id"].as_str().unwrap(), true).await;

    let again = approved.upload(&claim, &[MP4, b", twice"].concat()).await;

    assert_eq!(again.status, StatusCode::NO_CONTENT);
    assert_eq!(approved.short().await["size_bytes"], MP4.len());
}

#[sqlx::test]
async fn taking_a_cut_back_ends_the_work_on_its_short(db: PgPool) {
    let approved = Approved::new(&db).await;
    approved.ask(Value::Null).await;
    let claim = approved.claim().await;

    approved.decide("proposed").await;
    let uploaded = approved.upload(&claim, MP4).await;

    assert_eq!(uploaded.status, StatusCode::CONFLICT);
    assert_eq!(approved.files(), [] as [String; 0]);
}

#[sqlx::test]
async fn only_an_mp4_file_for_a_claim_to_render_is_taken_in(db: PgPool) {
    let approved = Approved::new(&db).await;
    approved.ask(Value::Null).await;
    let claim = approved.claim().await;

    let page = approved.upload(&claim, b"<html><script>").await;
    let nothing = approved.upload(&claim, b"").await;
    let done_without = approved.done(&claim).await;
    let other_token = approved
        .studio
        .member
        .upload_with_token(
            "nobody",
            &short_path(claim["claim_id"].as_str().unwrap().parse().unwrap()),
            MP4.to_vec(),
        )
        .await;

    assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(nothing.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(done_without, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(other_token.status, StatusCode::UNAUTHORIZED);
    assert_eq!(approved.files(), [] as [String; 0]);
}

#[sqlx::test]
async fn a_failure_is_shown_and_another_render_can_be_asked_for(db: PgPool) {
    let approved = Approved::new(&db).await;
    approved.ask(Value::Null).await;
    let working = approved.ask(Value::Null).await;
    let claim = approved.claim().await;

    let failed = json!({ "kind": "failed", "reason": "no libass" });
    approved.report(&claim, failed).await;
    let shown = approved.rendering().await;
    let again = approved.ask(Value::Null).await;

    assert_eq!(working.status, StatusCode::CONFLICT);
    assert_eq!(shown["failure"], "no libass");
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(approved.rendering().await["failure"], Value::Null);
}

#[sqlx::test]
async fn a_cut_that_is_not_approved_and_a_crop_outside_the_picture_are_refused(db: PgPool) {
    let approved = Approved::new(&db).await;

    let outside = approved.ask(json!(1001)).await;
    approved.decide("proposed").await;
    let proposed = approved.ask(Value::Null).await;

    assert_eq!(outside.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(proposed.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn deleting_the_video_deletes_its_shorts(db: PgPool) {
    let approved = Approved::new(&db).await;
    approved.render().await;

    let path = format!("/video-sources/{}", approved.studio.video);
    let deleted = approved.studio.call("DELETE", &path, None).await;

    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    assert_eq!(approved.delete_dropped().await, 1);
    assert_eq!(approved.files(), [] as [String; 0]);
}

#[sqlx::test]
async fn another_organisation_neither_sees_nor_changes_a_short(db: PgPool) {
    let approved = Approved::new(&db).await;
    let id = approved.render().await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let framing = json!({ "crop_at": null });
    let acceptance = json!({ "accepted": true });

    for (method, path, body) in [
        ("GET", format!("/video-shorts/{id}"), None),
        (
            "PUT",
            format!("/video-shorts/{id}/acceptance"),
            Some(acceptance),
        ),
        (
            "POST",
            format!("/video-cuts/{}/short", approved.cut),
            Some(framing),
        ),
    ] {
        let answer = stranger
            .call(method, &format!("{norclin}{path}"), body)
            .await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path}");
    }
}
