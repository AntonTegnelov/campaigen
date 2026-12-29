//! Narrations: a script spoken over a part of a video, and whether it fits.

use crate::cuts::Studio;
use crate::support::Member;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

fn narration(from_ms: i64, to_ms: i64, script: &str) -> Value {
    json!({ "title": "A spell too strong", "from_ms": from_ms, "to_ms": to_ms, "script": script })
}

async fn add(studio: &Studio, input: Value) -> crate::support::Response {
    let path = format!("/video-sources/{}/narrations", studio.video);
    studio.call("POST", &path, Some(input)).await
}

#[sqlx::test]
async fn a_narration_says_how_its_script_fits_the_part_it_is_spoken_over(db: PgPool) {
    let studio = Studio::new(&db).await;

    let fits = add(&studio, narration(60_000, 70_000, "It was too strong.")).await;
    let long = "It was far too strong, and nobody knew why. ".repeat(10);
    let both = add(&studio, narration(0, 10_000, &long)).await;

    assert_eq!(fits.status, StatusCode::CREATED, "{}", fits.body);
    let first = &fits.body[0];
    let spoken = first["spoken_ms"].as_i64().unwrap();
    assert!((1_000..2_000).contains(&spoken), "{first}");
    assert_eq!(first["spare_ms"], 10_000 - spoken);
    assert_eq!(first["lines"][0]["text"], "It was too strong.");
    assert!(both.body[1]["spare_ms"].as_i64().unwrap() < 0);
}

#[sqlx::test]
async fn a_narration_is_changed_and_deleted(db: PgPool) {
    let studio = Studio::new(&db).await;
    let added = add(&studio, narration(0, 10_000, "First.")).await;
    let path = format!("/narrations/{}", added.body[0]["id"].as_str().unwrap());

    let changed = studio
        .call("PUT", &path, Some(narration(5_000, 20_000, "One.\n\nTwo.")))
        .await;
    let deleted = studio.call("DELETE", &path, None).await;

    assert_eq!(changed.body[0]["from_ms"], 5_000);
    assert_eq!(changed.body[0]["lines"].as_array().unwrap().len(), 2);
    assert_eq!(deleted.body, json!([]));
}

#[sqlx::test]
async fn a_narration_is_spoken_over_a_part_there_is(db: PgPool) {
    let studio = Studio::new(&db).await;
    // The video is 40 minutes long.
    for (from_ms, to_ms) in [
        (-1, 10_000),
        (0, 2_999),
        (0, 240_001),
        (10_000, 0),
        (2_395_000, 2_400_001),
        (i64::MIN, i64::MAX),
    ] {
        let refused = add(&studio, narration(from_ms, to_ms, "Hello.")).await;

        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{from_ms} to {to_ms}"
        );
    }
    let blank = add(&studio, narration(0, 10_000, " \n ")).await;
    assert!(blank.status.is_client_error());
}

#[sqlx::test]
async fn another_organisation_reaches_no_narration(db: PgPool) {
    let studio = Studio::new(&db).await;
    let added = add(&studio, narration(0, 10_000, "First.")).await;
    let id = added.body[0]["id"].as_str().unwrap();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let all = format!("{norclin}/video-sources/{}/narrations", studio.video);
    let one = format!("{norclin}/narrations/{id}");

    for (method, path, body) in [
        ("GET", &all, None),
        ("POST", &all, Some(narration(0, 10_000, "Mine."))),
        ("PUT", &one, Some(narration(0, 10_000, "Mine."))),
        ("DELETE", &one, None),
    ] {
        let answer = stranger.call(method, path, body).await;

        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method}");
    }
}
