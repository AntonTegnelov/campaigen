//! Viewer sampling rounds, against a scripted Twitch.

mod support;

use axum::http::StatusCode;
use std::collections::HashSet;

use campaigen_server::discovery::sampling::{
    CATEGORY_PAGES_PER_ROUND, PAGES_PER_CATEGORY, sample_round,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::directory::{FakeDirectory, PAGE_SIZE, stream};
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

fn id_of(response: &Response) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

/// A studio whose groups look for streams with the given criteria.
async fn studio_with_groups(db: &PgPool, criteria: &[Value]) {
    let member = Member::of(db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({
                "brand_id": id_of(&brand),
                "name": "Launch",
                "goal": "",
                "timing": { "kind": "undated" }
            })),
        )
        .await;
    let campaign = id_of(&campaign);
    for (index, input) in criteria.iter().enumerate() {
        let detail = member
            .call(
                "POST",
                &format!("{parabel}/campaigns/{campaign}/groups"),
                Some(json!({ "name": format!("Group {index}"), "criteria": "" })),
            )
            .await;
        let group = detail.body["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == format!("Group {index}"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let response = member
            .call(
                "PUT",
                &format!("{parabel}/groups/{group}/discovery"),
                Some(input.clone()),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    }
}

fn criteria(categories: &[&str], languages: &[&str], min_viewers: Option<u32>) -> Value {
    json!({
        "categories": categories
            .iter()
            .map(|id| json!({ "id": id, "name": format!("Category {id}") }))
            .collect::<Vec<_>>(),
        "languages": languages,
        "min_average_viewers": min_viewers,
        "max_average_viewers": null,
        "min_hours_per_week": null
    })
}

/// Every sample as (channel, category, viewers), in round order.
async fn samples(db: &PgPool) -> Vec<(String, String, i32)> {
    sqlx::query_as(
        "select channel_id, category_id, viewers from stream_samples
         order by round_id, viewers desc",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

/// The rounds that looked for a channel, and how many found it live.
async fn looks(db: &PgPool, channel: &str) -> (i32, i32) {
    sqlx::query_as("select checked_rounds, live_rounds from tracked_channels where channel_id = $1")
        .bind(channel)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test]
async fn a_round_records_the_streams_with_enough_viewers_and_reads_no_further(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["1"], &[], Some(50))]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![
        stream("a", "1", 900, "en"),
        stream("b", "1", 300, "en"),
        stream("c", "1", 60, "sv"),
        stream("d", "1", 40, "en"),
        stream("e", "1", 10, "en"),
        stream("f", "2", 500, "en"),
    ]);

    let summary = sample_round(&db, &twitch).await.unwrap();

    assert_eq!(
        samples(&db).await,
        [
            ("a".to_owned(), "1".to_owned(), 900),
            ("b".to_owned(), "1".to_owned(), 300),
            ("c".to_owned(), "1".to_owned(), 60)
        ]
    );
    assert_eq!(twitch.asks(), ["category 1  -", "category 1  2"]);
    assert_eq!(summary.found, 3);
    assert!(!summary.cut_short);
}

#[sqlx::test]
async fn a_category_is_read_down_to_the_lowest_minimum_of_its_groups(db: PgPool) {
    studio_with_groups(
        &db,
        &[
            criteria(&["1"], &[], Some(500)),
            criteria(&["1"], &[], Some(20)),
        ],
    )
    .await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![
        stream("a", "1", 900, "en"),
        stream("b", "1", 30, "en"),
    ]);

    sample_round(&db, &twitch).await.unwrap();

    assert_eq!(samples(&db).await.len(), 2);
}

#[sqlx::test]
async fn languages_are_asked_for_only_when_every_group_naming_the_category_names_some(db: PgPool) {
    studio_with_groups(
        &db,
        &[
            criteria(&["1", "2"], &["sv"], None),
            criteria(&["1"], &["en"], None),
            criteria(&["2"], &[], None),
        ],
    )
    .await;
    let twitch = FakeDirectory::default();

    sample_round(&db, &twitch).await.unwrap();

    let mut asks = twitch.asks();
    asks.sort();
    assert_eq!(asks, ["category 1 en,sv -", "category 2  -"]);
}

#[sqlx::test]
async fn a_found_channel_is_followed_whatever_it_streams_and_counted_when_offline(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["1"], &[], Some(50))]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 200, "en")]);
    sample_round(&db, &twitch).await.unwrap();

    twitch.set_live(vec![stream("a", "9", 120, "en")]);
    let elsewhere = sample_round(&db, &twitch).await.unwrap();
    twitch.set_live(Vec::new());
    let offline = sample_round(&db, &twitch).await.unwrap();

    assert_eq!(
        samples(&db).await,
        [
            ("a".to_owned(), "1".to_owned(), 200),
            ("a".to_owned(), "9".to_owned(), 120)
        ]
    );
    assert_eq!(looks(&db, "a").await, (3, 2));
    assert_eq!((elsewhere.checked, elsewhere.live), (1, 1));
    assert_eq!((offline.checked, offline.live), (1, 0));
}

#[sqlx::test]
async fn a_busy_category_is_read_no_further_than_the_page_limit(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["1"], &[], None)]).await;
    let twitch = FakeDirectory::default();
    let streams = (0..PAGE_SIZE * (PAGES_PER_CATEGORY + 3))
        .map(|index| stream(&format!("c{index}"), "1", 1000, "en"))
        .collect();
    twitch.set_live(streams);

    let summary = sample_round(&db, &twitch).await.unwrap();

    assert_eq!(twitch.asks().len(), PAGES_PER_CATEGORY);
    assert_eq!(samples(&db).await.len(), PAGE_SIZE * PAGES_PER_CATEGORY);
    assert!(summary.cut_short);
}

#[sqlx::test]
async fn without_criteria_nothing_is_sampled(db: PgPool) {
    studio_with_groups(&db, &[]).await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![stream("a", "1", 200, "en")]);

    sample_round(&db, &twitch).await.unwrap();

    assert_eq!(twitch.asks(), Vec::<String>::new());
    let rounds: i64 = sqlx::query_scalar("select count(*) from sampling_rounds")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rounds, 0);
}

#[sqlx::test]
async fn categories_a_round_cannot_reach_are_read_first_in_a_later_round(db: PgPool) {
    let busy = CATEGORY_PAGES_PER_ROUND / PAGES_PER_CATEGORY + 1;
    let categories: Vec<String> = (0..busy).map(|index| format!("{}", 100 + index)).collect();
    let names: Vec<&str> = categories.iter().map(String::as_str).collect();
    studio_with_groups(&db, &[criteria(&names, &[], None)]).await;
    let twitch = FakeDirectory::default();
    let streams = categories
        .iter()
        .flat_map(|category| {
            (0..PAGE_SIZE * (PAGES_PER_CATEGORY + 1))
                .map(move |index| stream(&format!("{category}-{index}"), category, 1000, "en"))
        })
        .collect();
    twitch.set_live(streams);

    sample_round(&db, &twitch).await.unwrap();
    sample_round(&db, &twitch).await.unwrap();

    let asked: HashSet<String> = twitch
        .asks()
        .iter()
        .filter_map(|ask| ask.strip_prefix("category "))
        .map(|ask| ask.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(asked.len(), busy);
}
