//! A group's YouTube suggestions: the channels its search terms found,
//! ranked, and what its members do with them.

use crate::support::directory::{Studio, studio_with_groups};
use crate::support::videos::{FakeVideos, channel, found};
use axum::http::StatusCode;
use campaigen_server::discovery::scanning::scan;
use campaigen_server::discovery::videos::{Video, VideoChannel};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;

fn criteria(terms: &[&str], languages: &[&str], views: (Option<u32>, Option<u32>)) -> Value {
    json!({
        "categories": [],
        "languages": languages,
        "min_average_viewers": null,
        "max_average_viewers": null,
        "min_hours_per_week": null,
        "youtube_terms": terms,
        "min_average_views": views.0,
        "max_average_views": views.1
    })
}

/// A video `days_ago` days old.
fn video(id: &str, channel: &str, views: u64, days_ago: i64, language: Option<&str>) -> Video {
    Video {
        video_id: id.to_owned(),
        channel_id: channel.to_owned(),
        title: format!("{id} title"),
        description: String::new(),
        published_at: OffsetDateTime::now_utc() - time::Duration::days(days_ago),
        views,
        language: language.map(str::to_owned),
    }
}

/// Scans a YouTube on which `term` finds each channel with one video.
async fn scanned(db: &PgPool, term: &str, channels: Vec<VideoChannel>, videos: Vec<Video>) {
    let youtube = FakeVideos {
        found: vec![(
            term.to_owned(),
            channels
                .iter()
                .map(|known| found(&format!("found-{}", known.channel_id), &known.channel_id))
                .collect(),
        )],
        channels,
        videos: videos.into(),
        ..FakeVideos::default()
    };
    scan(db, &youtube).await.unwrap();
}

async fn suggestions(studio: &Studio, group: usize) -> Value {
    let response = studio
        .member
        .call(
            "GET",
            &format!(
                "{}/groups/{}/youtube-suggestions",
                studio.organisation, studio.groups[group]
            ),
            None,
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    response.body
}

fn ids(suggestions: &Value) -> Vec<&str> {
    suggestions["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["channel_id"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn channels_the_groups_terms_found_are_ranked_by_how_well_their_views_fit(db: PgPool) {
    let studio = studio_with_groups(
        &db,
        &[
            criteria(&["Aeriasong"], &[], (Some(1000), Some(10_000))),
            criteria(&["other game"], &[], (None, None)),
        ],
    )
    .await;
    scanned(
        &db,
        "aeriasong",
        vec![
            channel("over", None),
            channel("inside", None),
            channel("under", None),
        ],
        vec![
            video("o", "over", 50_000, 1, None),
            video("i", "inside", 5000, 1, None),
            video("u", "under", 500, 1, None),
        ],
    )
    .await;

    let found = suggestions(&studio, 0).await;

    assert_eq!(ids(&found), ["inside", "under", "over"]);
    assert_eq!(found["scans"], 1);
    assert!(found["scanning_since"].is_string());
    assert_eq!(ids(&suggestions(&studio, 1).await), Vec::<&str>::new());
}

#[sqlx::test]
async fn a_channels_numbers_come_from_its_latest_videos(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Aeriasong"], &[], (None, None))]).await;
    scanned(
        &db,
        "aeriasong",
        vec![channel("a", Some(1200))],
        vec![
            video("a1", "a", 100, 1, None),
            video("a2", "a", 200, 7, None),
            video("a3", "a", 600, 14, None),
        ],
    )
    .await;

    let found = suggestions(&studio, 0).await;

    let channel = &found["channels"][0];
    assert_eq!(channel["title"], "a now");
    assert_eq!(channel["handle"], "@a");
    assert_eq!(channel["subscribers"], 1200);
    assert_eq!(channel["average_views"], 300);
    assert_eq!(channel["videos"], 3);
    let per_week = channel["videos_per_week"].as_f64().unwrap();
    assert!((per_week - 1.5).abs() < 0.01, "{per_week}");
    assert!(channel["last_upload"].is_string());
    assert_eq!(channel["contact"], Value::Null);
}

#[sqlx::test]
async fn a_channel_counts_for_a_groups_languages_when_a_video_is_in_one_or_none_says(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Aeriasong"], &["sv"], (None, None))]).await;
    scanned(
        &db,
        "aeriasong",
        vec![
            channel("english", None),
            channel("swedish", None),
            channel("unsaid", None),
        ],
        vec![
            video("e", "english", 300, 1, Some("en")),
            video("s1", "swedish", 200, 1, Some("en")),
            video("s2", "swedish", 200, 2, Some("sv-SE")),
            video("n", "unsaid", 100, 1, None),
        ],
    )
    .await;

    let found = suggestions(&studio, 0).await;

    assert_eq!(ids(&found), ["swedish", "unsaid"]);
}

#[sqlx::test]
async fn added_as_lead_a_channel_becomes_a_contact_reached_at_its_handle(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Aeriasong"], &[], (None, None))]).await;
    let mut no_handle = channel("UCplain", None);
    no_handle.handle = None;
    scanned(
        &db,
        "aeriasong",
        vec![channel("a", Some(10)), no_handle],
        vec![
            video("a1", "a", 900, 1, None),
            video("p1", "UCplain", 100, 1, None),
        ],
    )
    .await;
    let lead = |channel: &str| {
        format!(
            "{}/groups/{}/youtube-suggestions/{channel}/lead",
            studio.organisation, studio.groups[0]
        )
    };

    let response = studio.member.call("POST", &lead("a"), None).await;
    studio.member.call("POST", &lead("UCplain"), None).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(
        response.body["channels"][0]["contact"]["pipeline_stage"],
        "lead"
    );
    let parties = studio
        .member
        .call("GET", &format!("{}/parties", studio.organisation), None)
        .await;
    let identities: Vec<(&str, &Value)> = parties
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|party| (party["name"].as_str().unwrap(), &party["identities"]))
        .collect();
    assert_eq!(
        identities,
        [
            ("a now", &json!([{ "channel": "youtube", "handle": "@a" }])),
            (
                "UCplain now",
                &json!([{ "channel": "youtube", "handle": "UCplain" }])
            )
        ]
    );
    let again = studio.member.call("POST", &lead("a"), None).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
}

#[sqlx::test]
async fn a_dismissed_channel_leaves_only_that_groups_suggestions(db: PgPool) {
    let group = criteria(&["Aeriasong"], &[], (None, None));
    let studio = studio_with_groups(&db, &[group.clone(), group]).await;
    scanned(
        &db,
        "aeriasong",
        vec![channel("a", None), channel("b", None)],
        vec![
            video("a1", "a", 900, 1, None),
            video("b1", "b", 100, 1, None),
        ],
    )
    .await;

    let response = studio
        .member
        .call(
            "POST",
            &format!(
                "{}/groups/{}/youtube-suggestions/a/dismiss",
                studio.organisation, studio.groups[0]
            ),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(ids(&response.body), ["b"]);
    assert_eq!(ids(&suggestions(&studio, 1).await), ["a", "b"]);
}

#[sqlx::test]
async fn another_organisations_group_is_not_found(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Aeriasong"], &[], (None, None))]).await;
    scanned(
        &db,
        "aeriasong",
        vec![channel("a", None)],
        vec![video("a1", "a", 900, 1, None)],
    )
    .await;
    let stranger = crate::support::Member::of(&db, &["Other Studio"]).await;
    let other = stranger.organisation("Other Studio").await;
    let group = &studio.groups[0];

    let read = stranger
        .call(
            "GET",
            &format!("{other}/groups/{group}/youtube-suggestions"),
            None,
        )
        .await;
    let dismiss = stranger
        .call(
            "POST",
            &format!("{other}/groups/{group}/youtube-suggestions/a/dismiss"),
            None,
        )
        .await;

    assert_eq!(read.status, StatusCode::NOT_FOUND);
    assert_eq!(dismiss.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_channel_no_term_has_found_for_four_weeks_is_no_longer_suggested(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Aeriasong"], &[], (None, None))]).await;
    scanned(
        &db,
        "aeriasong",
        vec![channel("current", None), channel("stale", None)],
        vec![
            video("c1", "current", 900, 1, None),
            video("s1", "stale", 100, 1, None),
        ],
    )
    .await;
    sqlx::query(
        "update youtube_finds set last_found_at = now() - interval '29 days'
         where channel_id = 'stale'",
    )
    .execute(&db)
    .await
    .unwrap();

    let found = suggestions(&studio, 0).await;

    assert_eq!(ids(&found), ["current"]);
}
