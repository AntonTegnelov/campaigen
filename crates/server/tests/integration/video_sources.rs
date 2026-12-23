//! Videos a worker registers: they stay on its computer, and the server
//! keeps what describes them.

use crate::support::Member;
use axum::http::StatusCode;
use campaigen_worker_api::SOURCES_PATH;
use serde_json::{Value, json};
use sqlx::PgPool;

const PARABEL: &str = "Parabel Game Studio";

/// A studio with the brand Aeriasong and one worker.
struct Studio {
    member: Member,
    parabel: String,
    token: String,
}

impl Studio {
    async fn new(db: &PgPool) -> Self {
        let member = Member::of(db, &[PARABEL]).await;
        let parabel = member.organisation(PARABEL).await;
        for brand in ["Aeriasong", "Parabel"] {
            let made = member
                .call(
                    "POST",
                    &format!("{parabel}/brands"),
                    Some(json!({ "name": brand })),
                )
                .await;
            assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
        }
        let token = worker(&member, &parabel, "Editing machine").await;
        Self {
            member,
            parabel,
            token,
        }
    }

    async fn videos(&self) -> Value {
        self.member
            .call("GET", &format!("{}/video-sources", self.parabel), None)
            .await
            .body
    }
}

/// Adds a worker and returns its token.
async fn worker(member: &Member, organisation: &str, name: &str) -> String {
    let added = member
        .call(
            "POST",
            &format!("{organisation}/workers"),
            Some(json!({ "name": name })),
        )
        .await;
    added.body["token"].as_str().unwrap().to_owned()
}

fn history(brand: &str) -> Value {
    json!({
        "brand": brand, "name": "The whole development", "content_hash": "ab".repeat(32),
        "duration_ms": 36_000_000, "width": 1920, "height": 1080,
        "frame_rate": { "numerator": 30_000, "denominator": 1_001 }, "has_sound": true
    })
}

#[sqlx::test]
async fn a_worker_registers_a_video_about_a_brand(db: PgPool) {
    let studio = Studio::new(&db).await;

    let registered = studio
        .member
        .call_with_token(&studio.token, SOURCES_PATH, Some(history(" aeriasong ")))
        .await;

    assert_eq!(registered.status, StatusCode::OK, "{}", registered.body);
    assert_eq!(
        studio.videos().await,
        json!([{
            "id": registered.body["id"], "name": "The whole development", "brand": "Aeriasong",
            "duration_ms": 36_000_000, "width": 1920, "height": 1080, "has_sound": true,
            "worker": "Editing machine", "transcript": null
        }])
    );
}

#[sqlx::test]
async fn a_brand_typed_exactly_is_taken_before_one_that_differs_in_case(db: PgPool) {
    let studio = Studio::new(&db).await;
    let shouted = json!({ "name": "AERIASONG" });
    let path = format!("{}/brands", studio.parabel);
    studio.member.call("POST", &path, Some(shouted)).await;

    for brand in ["Aeriasong", "AERIASONG"] {
        studio
            .member
            .call_with_token(&studio.token, SOURCES_PATH, Some(history(brand)))
            .await;

        assert_eq!(studio.videos().await[0]["brand"], brand);
    }
}

#[sqlx::test]
async fn a_video_about_no_known_brand_is_refused_with_the_brands_there_are(db: PgPool) {
    let studio = Studio::new(&db).await;

    let refused = studio
        .member
        .call_with_token(&studio.token, SOURCES_PATH, Some(history("Aerisong")))
        .await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    let why = refused.body["error"].as_str().unwrap();
    assert!(
        why.contains("Aerisong") && why.contains("Aeriasong, Parabel"),
        "{why}"
    );
}

#[sqlx::test]
async fn the_same_content_is_the_same_video_wherever_it_is_added_again(db: PgPool) {
    let studio = Studio::new(&db).await;
    let laptop = worker(&studio.member, &studio.parabel, "Laptop").await;
    let first = studio
        .member
        .call_with_token(&studio.token, SOURCES_PATH, Some(history("Aeriasong")))
        .await;
    let mut renamed = history("Parabel");
    renamed["name"] = json!("History");

    let again = studio
        .member
        .call_with_token(&laptop, SOURCES_PATH, Some(renamed))
        .await;

    assert_eq!(again.body["id"], first.body["id"]);
    let videos = studio.videos().await;
    assert_eq!(videos.as_array().unwrap().len(), 1);
    assert_eq!(videos[0]["name"], "History");
    assert_eq!(videos[0]["brand"], "Parabel");
    assert_eq!(videos[0]["worker"], "Laptop");
}

#[sqlx::test]
async fn a_video_that_cannot_be_is_refused(db: PgPool) {
    let studio = Studio::new(&db).await;

    for (field, value) in [
        ("name", json!(" ")),
        ("content_hash", json!("AB".repeat(32))),
        ("content_hash", json!("ab")),
        ("duration_ms", json!(0)),
        ("width", json!(0)),
        ("frame_rate", json!({ "numerator": 0, "denominator": 1 })),
    ] {
        let mut source = history("Aeriasong");
        source[field] = value;

        let refused = studio
            .member
            .call_with_token(&studio.token, SOURCES_PATH, Some(source))
            .await;

        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
    }
}

#[sqlx::test]
async fn a_video_outlives_its_worker_and_is_forgotten_only_by_its_organisation(db: PgPool) {
    let studio = Studio::new(&db).await;
    let registered = studio
        .member
        .call_with_token(&studio.token, SOURCES_PATH, Some(history("Aeriasong")))
        .await;
    let id = registered.body["id"].as_str().unwrap().to_owned();
    let workers = studio
        .member
        .call("GET", &format!("{}/workers", studio.parabel), None)
        .await;
    let path = format!(
        "{}/workers/{}",
        studio.parabel,
        workers.body[0]["id"].as_str().unwrap()
    );
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    studio.member.call("DELETE", &path, None).await;
    let without_worker = studio.videos().await;
    let by_another = stranger
        .call("DELETE", &format!("{norclin}/video-sources/{id}"), None)
        .await;
    let own = format!("{}/video-sources/{id}", studio.parabel);
    let deleted = studio.member.call("DELETE", &own, None).await;

    assert_eq!(without_worker[0]["worker"], Value::Null);
    assert_eq!(by_another.status, StatusCode::NOT_FOUND);
    assert_eq!(deleted.body, json!([]));
}
