//! YouTube's directory for discovery, against a fake YouTube Data API.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use campaigen_server::discovery::DirectoryError;
use campaigen_server::discovery::videos::{FoundVideo, VideoChannel, VideoDirectory};
use campaigen_server::discovery::youtube::YouTubeDirectory;
use serde_json::{Value, json};
use time::macros::datetime;
use url::Url;

/// Every query the fake answered, by resource.
type Asks = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

fn checked(
    resource: &str,
    asks: &Asks,
    headers: &HeaderMap,
    query: HashMap<String, String>,
) -> Result<(), (StatusCode, Json<Value>)> {
    if headers
        .get("x-goog-api-key")
        .map(|key| key.to_str().unwrap())
        != Some("the-key")
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": { "code": 400, "message": "API key not valid" } })),
        ));
    }
    asks.lock().unwrap().push((resource.to_owned(), query));
    Ok(())
}

async fn search(
    State(asks): State<Asks>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if let Err(refused) = checked("search", &asks, &headers, query.clone()) {
        return refused;
    }
    if query["q"] == "quota" {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": { "code": 403, "errors": [{ "reason": "quotaExceeded" }] } })),
        );
    }
    let first = !query.contains_key("pageToken");
    let page = if first {
        json!({
            "kind": "youtube#searchListResponse",
            "nextPageToken": "CDIQAA",
            "items": [
                {
                    "kind": "youtube#searchResult",
                    "id": { "kind": "youtube#video", "videoId": "v1" },
                    "snippet": { "channelId": "UC1", "channelTitle": "Aeria Plays", "title": "A run" }
                },
                {
                    "kind": "youtube#searchResult",
                    "id": { "kind": "youtube#channel", "channelId": "UC9" },
                    "snippet": { "channelId": "UC9", "channelTitle": "A channel", "title": "A channel" }
                }
            ]
        })
    } else {
        json!({ "kind": "youtube#searchListResponse", "items": [] })
    };
    (StatusCode::OK, Json(page))
}

async fn channels(
    State(asks): State<Asks>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let handle = query.get("forHandle").cloned();
    if let Err(refused) = checked("channels", &asks, &headers, query) {
        return refused;
    }
    let mut found = json!({
        "kind": "youtube#channelListResponse",
        "items": [
            {
                "id": "UC1",
                "snippet": { "title": "Aeria Plays", "customUrl": "@aeriaplays" },
                "statistics": { "subscriberCount": "12300", "hiddenSubscriberCount": false, "videoCount": "40" },
                "contentDetails": { "relatedPlaylists": { "likes": "", "uploads": "UU1" } }
            },
            {
                "id": "UC2",
                "snippet": { "title": "Quiet Channel", "customUrl": "quietchannel" },
                "statistics": { "hiddenSubscriberCount": true, "videoCount": "3" },
                "contentDetails": { "relatedPlaylists": { "uploads": "UU2" } }
            }
        ]
    });
    // YouTube matches a handle whatever its case, and lists nothing at all
    // for a handle no channel has.
    match handle.as_deref().map(str::to_lowercase).as_deref() {
        None => {}
        Some("@aeriaplays") => found["items"].as_array_mut().unwrap().truncate(1),
        Some(_) => found = json!({ "kind": "youtube#channelListResponse" }),
    }
    (StatusCode::OK, Json(found))
}

async fn playlist_items(
    State(asks): State<Asks>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let playlist = query["playlistId"].clone();
    if let Err(refused) = checked("playlistItems", &asks, &headers, query) {
        return refused;
    }
    if playlist != "UU1" {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": { "code": 404, "errors": [{ "reason": "playlistNotFound" }] } })),
        );
    }
    let found = json!({
        "items": [
            { "contentDetails": { "videoId": "v1", "videoPublishedAt": "2026-12-01T10:00:00Z" } },
            { "contentDetails": { "videoId": "v2", "videoPublishedAt": "2026-11-20T10:00:00Z" } }
        ]
    });
    (StatusCode::OK, Json(found))
}

async fn videos(
    State(asks): State<Asks>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if let Err(refused) = checked("videos", &asks, &headers, query) {
        return refused;
    }
    let found = json!({
        "items": [
            {
                "id": "v1",
                "snippet": {
                    "channelId": "UC1", "title": "A run", "publishedAt": "2026-12-01T10:00:00Z",
                    "description": "Sponsored by Aeriasong.\nWishlist it now.",
                    "defaultAudioLanguage": "en", "liveBroadcastContent": "none"
                },
                "statistics": { "viewCount": "4321", "likeCount": "10" }
            },
            {
                "id": "v2",
                "snippet": { "channelId": "UC1", "title": "Hidden views", "publishedAt": "2026-11-20T10:00:00Z" },
                "statistics": { "likeCount": "3" }
            },
            {
                "id": "v3",
                "snippet": {
                    "channelId": "UC1", "title": "Premiere tonight", "publishedAt": "2026-12-01T09:00:00Z",
                    "liveBroadcastContent": "upcoming"
                },
                "statistics": { "viewCount": "0" }
            },
            {
                "id": "v4",
                "snippet": {
                    "channelId": "UC1", "title": "Live now", "publishedAt": "2026-12-01T08:00:00Z",
                    "liveBroadcastContent": "live"
                },
                "statistics": { "viewCount": "52" }
            }
        ]
    });
    (StatusCode::OK, Json(found))
}

async fn fake_youtube(api_key: &str) -> (YouTubeDirectory, Asks) {
    let asks = Asks::default();
    let router = Router::new()
        .route("/youtube/v3/search", get(search))
        .route("/youtube/v3/channels", get(channels))
        .route("/youtube/v3/playlistItems", get(playlist_items))
        .route("/youtube/v3/videos", get(videos))
        .with_state(Arc::clone(&asks));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!(
        "http://{}/youtube/v3/",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let directory = YouTubeDirectory::new(reqwest::Client::new(), base, api_key.to_owned());
    (directory, asks)
}

#[tokio::test]
async fn a_search_lists_the_weeks_most_viewed_videos_a_page_at_a_time() {
    let (youtube, asks) = fake_youtube("the-key").await;

    let first = youtube
        .search_videos("Aeriasong", datetime!(2026-12-14 00:00 UTC), None)
        .await
        .unwrap();
    let second = youtube
        .search_videos(
            "Aeriasong",
            datetime!(2026-12-14 00:00 UTC),
            first.next.as_deref(),
        )
        .await
        .unwrap();

    assert_eq!(
        first.videos,
        [FoundVideo {
            video_id: "v1".to_owned(),
            channel_id: "UC1".to_owned(),
            channel_title: "Aeria Plays".to_owned(),
        }]
    );
    assert_eq!(first.next.as_deref(), Some("CDIQAA"));
    assert_eq!(second.videos, []);
    assert_eq!(second.next, None);
    let asks = asks.lock().unwrap();
    let query = &asks[0].1;
    assert_eq!(query["q"], "Aeriasong");
    assert_eq!(query["type"], "video");
    assert_eq!(query["order"], "viewCount");
    assert_eq!(query["publishedAfter"], "2026-12-14T00:00:00Z");
    assert_eq!(query["maxResults"], "50");
    assert_eq!(asks[1].1["pageToken"], "CDIQAA");
}

#[tokio::test]
async fn channels_come_with_their_handle_subscribers_and_uploads() {
    let (youtube, asks) = fake_youtube("the-key").await;

    let channels = youtube
        .channels(&["UC1".to_owned(), "UC2".to_owned()])
        .await
        .unwrap();

    assert_eq!(
        channels,
        [
            VideoChannel {
                channel_id: "UC1".to_owned(),
                title: "Aeria Plays".to_owned(),
                handle: Some("@aeriaplays".to_owned()),
                subscribers: Some(12_300),
                uploads_playlist: Some("UU1".to_owned()),
            },
            VideoChannel {
                channel_id: "UC2".to_owned(),
                title: "Quiet Channel".to_owned(),
                handle: None,
                subscribers: None,
                uploads_playlist: Some("UU2".to_owned()),
            }
        ]
    );
    assert_eq!(asks.lock().unwrap()[0].1["id"], "UC1,UC2");
}

#[tokio::test]
async fn a_channel_is_found_by_its_handle_whatever_its_case() {
    let (youtube, asks) = fake_youtube("the-key").await;

    let found = youtube.channel_by_handle("@AeriaPlays").await.unwrap();
    let unknown = youtube.channel_by_handle("@nobody").await.unwrap();

    assert_eq!(
        found.map(|channel| channel.channel_id).as_deref(),
        Some("UC1")
    );
    assert_eq!(unknown, None);
    let asks = asks.lock().unwrap();
    assert_eq!(asks[0].1["forHandle"], "@AeriaPlays");
    assert_eq!(asks[0].1["part"], "snippet,statistics,contentDetails");
}

#[tokio::test]
async fn a_channels_latest_uploads_are_read_from_its_uploads_playlist() {
    let (youtube, asks) = fake_youtube("the-key").await;

    let uploads = youtube.latest_uploads("UU1", 10).await.unwrap();
    let none = youtube.latest_uploads("UU2", 10).await.unwrap();

    assert_eq!(uploads, ["v1", "v2"]);
    assert_eq!(none, Vec::<String>::new());
    assert_eq!(asks.lock().unwrap()[0].1["maxResults"], "10");
}

#[tokio::test]
async fn videos_whose_views_are_hidden_or_that_have_not_aired_are_left_out() {
    let (youtube, _) = fake_youtube("the-key").await;

    let videos = youtube
        .videos(&[
            "v1".to_owned(),
            "v2".to_owned(),
            "v3".to_owned(),
            "v4".to_owned(),
        ])
        .await
        .unwrap();

    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0].video_id, "v1");
    assert_eq!(videos[0].views, 4321);
    assert_eq!(videos[0].language.as_deref(), Some("en"));
    assert_eq!(
        videos[0].description,
        "Sponsored by Aeriasong.\nWishlist it now."
    );
    assert_eq!(videos[0].published_at, datetime!(2026-12-01 10:00 UTC));
}

#[tokio::test]
async fn a_refused_request_is_a_failure_that_says_so() {
    let (youtube, _) = fake_youtube("the-key").await;
    let (wrong_key, _) = fake_youtube("another-key").await;

    let quota = youtube
        .search_videos("quota", datetime!(2026-12-14 00:00 UTC), None)
        .await;
    let refused = wrong_key.channels(&["UC1".to_owned()]).await;

    assert!(
        matches!(&quota, Err(DirectoryError::Failed(detail)) if detail.contains("403")),
        "{quota:?}"
    );
    assert!(
        matches!(&refused, Err(DirectoryError::Failed(detail)) if detail.contains("400")),
        "{refused:?}"
    );
}
