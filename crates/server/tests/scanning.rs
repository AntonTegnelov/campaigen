//! Daily YouTube scans, against a scripted YouTube.

mod support;

use campaigen_server::discovery::scanning::{LATEST_UPLOADS, PAGES_PER_TERM, scan};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::directory::studio_with_groups;
use support::videos::{FakeVideos, PAGE_SIZE, channel, found, video};

fn criteria(terms: &[&str]) -> Value {
    json!({
        "categories": [],
        "languages": [],
        "min_average_viewers": null,
        "max_average_viewers": null,
        "min_hours_per_week": null,
        "youtube_terms": terms,
        "min_average_views": null,
        "max_average_views": null
    })
}

/// Every channel kept, as (channel, title, handle, subscribers).
async fn channels(db: &PgPool) -> Vec<(String, String, Option<String>, Option<i64>)> {
    sqlx::query_as(
        "select channel_id, title, handle, subscribers from youtube_channels order by channel_id",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

/// Every (channel, term) a search found.
async fn finds(db: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as("select channel_id, term from youtube_finds order by channel_id, term")
        .fetch_all(db)
        .await
        .unwrap()
}

fn searches(youtube: &FakeVideos) -> Vec<String> {
    youtube
        .asks()
        .into_iter()
        .filter(|ask| ask.starts_with("search"))
        .collect()
}

#[sqlx::test]
async fn every_term_is_searched_once_and_the_channels_found_are_kept_with_it(db: PgPool) {
    studio_with_groups(
        &db,
        &[
            criteria(&["Aeriasong"]),
            criteria(&["AERIASONG", "cosy roguelike"]),
        ],
    )
    .await;
    let youtube = FakeVideos {
        found: vec![
            (
                "aeriasong".to_owned(),
                vec![found("v1", "a"), found("v2", "b")],
            ),
            ("cosy roguelike".to_owned(), vec![found("v3", "a")]),
        ],
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    let mut asked = searches(&youtube);
    asked.sort();
    assert_eq!(asked, ["search aeriasong -", "search cosy roguelike -"]);
    assert_eq!(
        finds(&db).await,
        [
            ("a".to_owned(), "aeriasong".to_owned()),
            ("a".to_owned(), "cosy roguelike".to_owned()),
            ("b".to_owned(), "aeriasong".to_owned())
        ]
    );
    assert_eq!(summary.terms, 2);
    assert_eq!(summary.found, 3);
    assert!(!summary.cut_short);
}

#[sqlx::test]
async fn the_channels_found_are_refreshed_with_their_latest_uploads(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let mut uploads: Vec<_> = (0..=LATEST_UPLOADS)
        .map(|index| video(&format!("a{index:02}"), "a", 100))
        .collect();
    uploads.push(video("b1", "b", 7000));
    let youtube = FakeVideos {
        found: vec![(
            "aeriasong".to_owned(),
            vec![found("v1", "a"), found("v2", "b")],
        )],
        channels: vec![channel("a", Some(1200)), channel("b", None)],
        videos: uploads.into(),
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    assert_eq!(
        channels(&db).await,
        [
            (
                "a".to_owned(),
                "a now".to_owned(),
                Some("@a".to_owned()),
                Some(1200)
            ),
            (
                "b".to_owned(),
                "b now".to_owned(),
                Some("@b".to_owned()),
                None
            )
        ]
    );
    let videos: Vec<(String, i64)> =
        sqlx::query_as("select video_id, views from youtube_videos order by video_id")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(videos.len(), LATEST_UPLOADS + 1);
    assert!(
        !videos
            .iter()
            .any(|(id, _)| id == &format!("a{LATEST_UPLOADS:02}"))
    );
    assert!(videos.contains(&("b1".to_owned(), 7000)));
    assert_eq!(summary.refreshed, 2);
    assert_eq!(summary.videos, LATEST_UPLOADS + 1);
}

#[sqlx::test]
async fn a_term_is_read_no_further_than_the_page_limit(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let many = (0..PAGE_SIZE * (PAGES_PER_TERM + 1))
        .map(|index| found(&format!("v{index}"), &format!("c{index}")))
        .collect();
    let youtube = FakeVideos {
        found: vec![("aeriasong".to_owned(), many)],
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    assert_eq!(searches(&youtube).len(), PAGES_PER_TERM);
    assert_eq!(summary.found, PAGE_SIZE * PAGES_PER_TERM);
}

#[sqlx::test]
async fn a_channel_refreshed_today_is_not_asked_about_again(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let youtube = FakeVideos {
        found: vec![("aeriasong".to_owned(), vec![found("v1", "a")])],
        channels: vec![channel("a", Some(10))],
        ..FakeVideos::default()
    };
    scan(&db, &youtube).await.unwrap();

    let again = scan(&db, &youtube).await.unwrap();

    let channel_asks: Vec<String> = youtube
        .asks()
        .into_iter()
        .filter(|ask| ask.starts_with("channels"))
        .collect();
    assert_eq!(channel_asks, ["channels a"]);
    assert_eq!(again.refreshed, 0);
}

#[sqlx::test]
async fn a_channel_youtube_no_longer_has_is_not_asked_about_again_today(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let youtube = FakeVideos {
        found: vec![("aeriasong".to_owned(), vec![found("v1", "gone")])],
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    assert_eq!(summary.refreshed, 1);
    let refreshed: bool = sqlx::query_scalar(
        "select refreshed_at is not null from youtube_channels where channel_id = 'gone'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(refreshed);
}

#[sqlx::test]
async fn without_terms_nothing_is_scanned(db: PgPool) {
    studio_with_groups(&db, &[criteria(&[])]).await;
    let youtube = FakeVideos::default();

    let summary = scan(&db, &youtube).await.unwrap();

    assert_eq!(youtube.asks(), Vec::<String>::new());
    assert_eq!(summary.terms, 0);
    let scans: i64 = sqlx::query_scalar("select count(*) from youtube_scans")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(scans, 0);
}

#[sqlx::test]
async fn a_term_youtube_fails_to_search_does_not_stop_the_others(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["broken", "Aeriasong"])]).await;
    let youtube = FakeVideos {
        found: vec![("aeriasong".to_owned(), vec![found("v1", "a")])],
        channels: vec![channel("a", Some(10))],
        failing: vec!["broken".to_owned()],
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    assert_eq!(summary.failures, 1);
    assert_eq!(summary.terms, 1);
    assert_eq!(summary.refreshed, 1);
    assert_eq!(channels(&db).await[0].3, Some(10));
}

#[sqlx::test]
async fn a_channel_whose_uploads_cannot_be_read_does_not_hold_back_the_others(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let youtube = FakeVideos {
        found: vec![(
            "aeriasong".to_owned(),
            vec![found("v1", "a"), found("v2", "b")],
        )],
        channels: vec![channel("a", Some(10)), channel("b", Some(20))],
        videos: vec![video("a1", "a", 100), video("b1", "b", 200)].into(),
        failing: vec!["uploads-a".to_owned()],
        ..FakeVideos::default()
    };

    let summary = scan(&db, &youtube).await.unwrap();

    let videos: Vec<String> = sqlx::query_scalar("select video_id from youtube_videos")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(videos, ["b1"]);
    assert_eq!(summary.failures, 1);
    assert_eq!(summary.refreshed, 2);
}

#[sqlx::test]
async fn a_video_no_longer_among_the_latest_uploads_is_forgotten(db: PgPool) {
    studio_with_groups(&db, &[criteria(&["Aeriasong"])]).await;
    let youtube = FakeVideos {
        found: vec![("aeriasong".to_owned(), vec![found("v1", "a")])],
        channels: vec![channel("a", Some(10))],
        videos: vec![video("old", "a", 9000)].into(),
        ..FakeVideos::default()
    };
    scan(&db, &youtube).await.unwrap();
    youtube.set_videos(vec![video("new", "a", 100)]);
    sqlx::query("update youtube_channels set refreshed_at = now() - interval '1 day'")
        .execute(&db)
        .await
        .unwrap();

    scan(&db, &youtube).await.unwrap();

    let videos: Vec<(String, i64)> = sqlx::query_as("select video_id, views from youtube_videos")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(videos, [("new".to_owned(), 100)]);
}
