//! Correcting what was misheard in a cut, so its subtitles and the search
//! show what was said.

use crate::cuts::{Studio, cut};
use crate::support::Member;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

/// The lines of the cut, as the page asks for them.
async fn lines(studio: &Studio, cut: &str) -> Value {
    let path = format!("/video-cuts/{cut}/lines");
    studio.call("GET", &path, None).await.body
}

/// Corrects the line of ten seconds from `from_ms`, as it was heard.
async fn correct(studio: &Studio, from_ms: i64, text: &str) -> crate::support::Response {
    let path = format!("/video-sources/{}/transcript/line", studio.video);
    let was = format!("line {}", from_ms / 10_000);
    let correction = json!({ "from_ms": from_ms, "position": 0, "was": was, "text": text });
    studio.call("PUT", &path, Some(correction)).await
}

/// A studio with a cut of lines 3 to 5, and the cut's id.
async fn with_cut(db: &PgPool) -> (Studio, String) {
    let studio = Studio::new(db).await;
    studio.find(vec![Ok(vec![cut(3, 5, "The spell")])]).await;
    let id = studio.only_cut().await;
    (studio, id)
}

#[sqlx::test]
async fn a_corrected_line_is_shown_searched_and_keeps_its_time(db: PgPool) {
    let (studio, id) = with_cut(&db).await;
    let heard = lines(&studio, &id).await;

    let corrected = correct(&studio, 40_000, "  In Aeriasong\n4 ").await;

    let texts: Vec<&str> = heard
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["line 3", "line 4", "line 5"]);
    assert_eq!(
        corrected.body,
        json!({ "from_ms": 40_000, "position": 0, "to_ms": 50_000, "text": "In Aeriasong 4" })
    );
    assert_eq!(
        studio.board().await["cuts"][0]["text"],
        "line 3 In Aeriasong 4 line 5"
    );
    let path = format!("/video-sources/{}/transcript", studio.video);
    let found = studio
        .call("GET", &format!("{path}?from_ms=0&search=aeriasong"), None)
        .await;
    assert_eq!(found.body["lines"][0]["from_ms"], 40_000);
}

#[sqlx::test]
async fn a_line_nobody_said_is_deleted(db: PgPool) {
    let (studio, id) = with_cut(&db).await;

    let deleted = correct(&studio, 40_000, " ").await;

    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.body, Value::Null);
    assert_eq!(lines(&studio, &id).await.as_array().unwrap().len(), 2);
    assert_eq!(studio.board().await["cuts"][0]["text"], "line 3 line 5");
}

#[sqlx::test]
async fn what_is_no_line_is_refused(db: PgPool) {
    let (studio, _) = with_cut(&db).await;

    let nowhere = correct(&studio, 41_000, "Anything").await;
    let endless = correct(&studio, 40_000, &"word ".repeat(61)).await;
    let word = correct(&studio, 40_000, &"a".repeat(101)).await;

    assert_eq!(nowhere.status, StatusCode::NOT_FOUND);
    assert_eq!(endless.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(word.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn another_organisation_neither_reads_nor_corrects_a_line(db: PgPool) {
    let (studio, id) = with_cut(&db).await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let read = stranger
        .call("GET", &format!("{norclin}/video-cuts/{id}/lines"), None)
        .await;
    let path = format!("{norclin}/video-sources/{}/transcript/line", studio.video);
    let correction = json!({ "from_ms": 40_000, "position": 0, "was": "line 4", "text": "" });
    let corrected = stranger.call("PUT", &path, Some(correction)).await;

    assert_eq!(read.body, json!([]));
    assert_eq!(corrected.status, StatusCode::NOT_FOUND);
    assert_eq!(lines(&studio, &id).await.as_array().unwrap().len(), 3);
}

#[sqlx::test]
async fn a_correction_of_a_line_that_changed_meanwhile_is_refused(db: PgPool) {
    let (studio, _) = with_cut(&db).await;
    correct(&studio, 40_000, "lane 4").await;

    let late = correct(&studio, 40_000, "line four").await;

    assert_eq!(late.status, StatusCode::CONFLICT);
    assert_eq!(
        studio.board().await["cuts"][0]["text"],
        "line 3 lane 4 line 5"
    );
}

#[sqlx::test]
async fn a_word_corrected_over_the_end_of_a_cut_stays_in_it(db: PgPool) {
    let (studio, id) = with_cut(&db).await;
    // The cut starts at the second word of a line, which the correction
    // joins with a bit of the first.
    let input = json!({ "title": "The spell", "from_ms": 35_000, "to_ms": 60_000 });
    studio
        .call("PUT", &format!("/video-cuts/{id}"), Some(input))
        .await;

    correct(&studio, 30_000, "wowed numbers it").await;

    assert_eq!(
        studio.board().await["cuts"][0]["text"],
        "numbers it line 4 line 5"
    );
}
