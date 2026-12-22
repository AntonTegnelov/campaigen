//! A group's suggestions: the channels sampling found for it, ranked, and
//! what its members do with them.

use crate::support::directory::{FakeDirectory, Studio, stream, studio_with_groups};
use axum::http::StatusCode;
use campaigen_server::discovery::sampling::sample_round;
use serde_json::{Value, json};
use sqlx::PgPool;

fn criteria(
    categories: &[&str],
    languages: &[&str],
    viewers: (Option<u32>, Option<u32>),
    min_hours: Option<u32>,
) -> Value {
    json!({
        "categories": categories
            .iter()
            .map(|id| json!({ "id": id, "name": format!("Category {id}") }))
            .collect::<Vec<_>>(),
        "languages": languages,
        "min_average_viewers": viewers.0,
        "max_average_viewers": viewers.1,
        "min_hours_per_week": min_hours,
        "youtube_terms": [],
        "min_average_views": null,
        "max_average_views": null
    })
}

async fn suggestions(studio: &Studio, group: usize) -> Value {
    let response = studio
        .member
        .call(
            "GET",
            &format!(
                "{}/groups/{}/suggestions",
                studio.organisation, studio.groups[group]
            ),
            None,
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    response.body
}

fn logins(suggestions: &Value) -> Vec<&str> {
    suggestions["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["login"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn channels_in_the_groups_categories_and_languages_are_ranked_by_how_well_their_viewers_fit(
    db: PgPool,
) {
    // The second group has sampling read the category all the way down.
    let studio = studio_with_groups(
        &db,
        &[
            criteria(&["1"], &["en"], (Some(100), Some(500)), None),
            criteria(&["1"], &[], (None, None), None),
        ],
    )
    .await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![
        stream("over", "1", 1000, "en"),
        stream("inside", "1", 300, "en"),
        stream("under", "1", 80, "en"),
        stream("swedish", "1", 300, "sv"),
        stream("elsewhere", "2", 300, "en"),
    ]);

    sample_round(&db, &twitch).await.unwrap();

    let found = suggestions(&studio, 0).await;
    assert_eq!(
        logins(&found),
        ["inside_login", "under_login", "over_login"]
    );
    assert_eq!(found["rounds"], 1);
    assert!(found["sampling_since"].is_string());
}

#[sqlx::test]
async fn a_channels_numbers_come_from_every_round_it_was_seen_live(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["1"], &[], (None, None), None)]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 200, "en")]);
    sample_round(&db, &twitch).await.unwrap();
    twitch.set_live(vec![stream("a", "2", 400, "en")]);
    sample_round(&db, &twitch).await.unwrap();
    twitch.set_live(vec![]);
    sample_round(&db, &twitch).await.unwrap();

    let found = suggestions(&studio, 0).await;

    let channel = &found["channels"][0];
    assert_eq!(channel["display_name"], "A");
    assert_eq!(channel["average_viewers"], 300);
    assert_eq!(channel["peak_viewers"], 400);
    assert_eq!(channel["hours_per_week"], 112.0);
    assert_eq!(channel["category_share"], 0.5);
    assert!(channel["last_seen"].is_string());
    assert_eq!(channel["contact"], Value::Null);
    assert_eq!(found["rounds"], 3);
}

#[sqlx::test]
async fn channels_live_too_few_hours_are_left_out(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["1"], &[], (None, None), Some(100))]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![
        stream("often", "1", 50, "en"),
        stream("seldom", "1", 50, "en"),
    ]);
    sample_round(&db, &twitch).await.unwrap();
    twitch.set_live(vec![stream("often", "1", 50, "en")]);
    sample_round(&db, &twitch).await.unwrap();

    let found = suggestions(&studio, 0).await;

    assert_eq!(logins(&found), ["often_login"]);
}

#[sqlx::test]
async fn added_as_lead_a_channel_becomes_a_contact_reached_at_its_login(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["1"], &[], (None, None), None)]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 50, "en")]);
    sample_round(&db, &twitch).await.unwrap();
    let lead = format!(
        "{}/groups/{}/suggestions/a/lead",
        studio.organisation, studio.groups[0]
    );

    let response = studio.member.call("POST", &lead, None).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    let contact = &response.body["channels"][0]["contact"];
    assert_eq!(contact["pipeline_stage"], "lead");
    let parties = studio
        .member
        .call("GET", &format!("{}/parties", studio.organisation), None)
        .await;
    assert_eq!(parties.body[0]["id"], contact["party_id"]);
    assert_eq!(parties.body[0]["name"], "A");
    assert_eq!(
        parties.body[0]["identities"],
        json!([{ "channel": "twitch", "handle": "a_login" }])
    );
    let again = studio.member.call("POST", &lead, None).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
}

#[sqlx::test]
async fn a_dismissed_channel_leaves_only_that_groups_suggestions(db: PgPool) {
    let group = criteria(&["1"], &[], (None, None), None);
    let studio = studio_with_groups(&db, &[group.clone(), group]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 50, "en"), stream("b", "1", 40, "en")]);
    sample_round(&db, &twitch).await.unwrap();

    let response = studio
        .member
        .call(
            "POST",
            &format!(
                "{}/groups/{}/suggestions/a/dismiss",
                studio.organisation, studio.groups[0]
            ),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(logins(&response.body), ["b_login"]);
    assert_eq!(
        logins(&suggestions(&studio, 1).await),
        ["a_login", "b_login"]
    );
}

#[sqlx::test]
async fn a_group_without_criteria_has_no_suggestions(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&[], &[], (None, None), None)]).await;
    let twitch = FakeDirectory::default();

    sample_round(&db, &twitch).await.unwrap();

    let found = suggestions(&studio, 0).await;
    assert_eq!(found["channels"], json!([]));
    assert_eq!(found["rounds"], 0);
    assert_eq!(found["sampling_since"], Value::Null);
}

#[sqlx::test]
async fn another_organisations_group_is_not_found(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["1"], &[], (None, None), None)]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 50, "en")]);
    sample_round(&db, &twitch).await.unwrap();
    let stranger = crate::support::Member::of(&db, &["Other Studio"]).await;
    let other = stranger.organisation("Other Studio").await;
    let group = &studio.groups[0];

    let read = stranger
        .call("GET", &format!("{other}/groups/{group}/suggestions"), None)
        .await;
    let lead = stranger
        .call(
            "POST",
            &format!("{other}/groups/{group}/suggestions/a/lead"),
            None,
        )
        .await;

    assert_eq!(read.status, StatusCode::NOT_FOUND);
    assert_eq!(lead.status, StatusCode::NOT_FOUND);
}
