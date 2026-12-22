//! Twitch's directory for discovery, against a fake Twitch.

use std::sync::{Arc, Mutex};

use axum::extract::{Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use campaigen_server::channels::helix::TwitchEndpoints;
use campaigen_server::discovery::helix::HelixDirectory;
use campaigen_server::discovery::{
    Archive, DirectoryError, LiveStream, StreamDirectory, StreamPage, TwitchCategory,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use time::macros::datetime;
use url::Url;

/// The fake's state: the tokens it granted, which it accepts, and every
/// search it answered.
#[derive(Default)]
struct Twitch {
    granted: usize,
    /// Rejects the next request with 401 once, as when Twitch revokes an
    /// app token early.
    reject_next: bool,
    refuse_credentials: bool,
    searches: Vec<(String, String)>,
    /// The query string of every stream listing asked for.
    stream_asks: Vec<String>,
}

type Shared = Arc<Mutex<Twitch>>;

async fn token(
    State(twitch): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let mut twitch = twitch.lock().unwrap();
    let valid = form.get("client_id").map(String::as_str) == Some("app-id")
        && form.get("client_secret").map(String::as_str) == Some("app-secret")
        && form.get("grant_type").map(String::as_str) == Some("client_credentials");
    if twitch.refuse_credentials || !valid {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "message": "invalid client" })),
        );
    }
    twitch.granted += 1;
    let granted = json!({
        "access_token": format!("app-token-{}", twitch.granted),
        "expires_in": 5_000_000,
        "token_type": "bearer"
    });
    (StatusCode::OK, Json(granted))
}

async fn search(
    State(twitch): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let mut twitch = twitch.lock().unwrap();
    if twitch.reject_next {
        twitch.reject_next = false;
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "invalid token" })),
        );
    }
    let bearer = headers["authorization"].to_str().unwrap().to_owned();
    assert_eq!(headers["client-id"], "app-id");
    twitch.searches.push((bearer, query["query"].clone()));
    let found = json!({
        "data": [
            { "id": "1000", "name": "Slay the Spire", "box_art_url": "https://example.test/a.jpg" }
        ]
    });
    (StatusCode::OK, Json(found))
}

/// Answers every stream listing with one stream, and a cursor unless the
/// ask already had one.
async fn streams(State(twitch): State<Shared>, RawQuery(query): RawQuery) -> Json<Value> {
    let query = query.unwrap_or_default();
    let next = if query.contains("after=") {
        ""
    } else {
        "cursor-2"
    };
    twitch.lock().unwrap().stream_asks.push(query);
    Json(json!({
        "data": [{
            "id": "40001",
            "user_id": "141981764",
            "user_login": "twitchdev",
            "user_name": "TwitchDev",
            "game_id": "1000",
            "game_name": "Slay the Spire",
            "type": "live",
            "title": "Climbing",
            "tags": ["English"],
            "viewer_count": 78,
            "started_at": "2027-03-10T12:00:00Z",
            "language": "en",
            "thumbnail_url": "https://example.test/{width}x{height}.jpg",
            "is_mature": false
        }],
        "pagination": { "cursor": next }
    }))
}

/// Answers every video listing with one past broadcast and a highlight,
/// keeping the query.
async fn videos(State(twitch): State<Shared>, RawQuery(query): RawQuery) -> Json<Value> {
    twitch
        .lock()
        .unwrap()
        .stream_asks
        .push(query.unwrap_or_default());
    Json(json!({
        "data": [
            {
                "id": "335921245", "stream_id": "40001", "user_id": "141981764",
                "user_login": "twitchdev", "user_name": "TwitchDev", "title": "Climbing",
                "description": "", "created_at": "2027-03-10T12:00:05Z",
                "published_at": "2027-03-10T12:00:05Z",
                "url": "https://www.twitch.tv/videos/335921245", "thumbnail_url": "",
                "viewable": "public", "view_count": 1863, "language": "en", "type": "archive",
                "duration": "3h8m33s", "muted_segments": null
            },
            {
                "id": "335921246", "stream_id": null, "user_id": "141981764",
                "user_login": "twitchdev", "user_name": "TwitchDev", "title": "Best of",
                "description": "", "created_at": "2027-03-01T12:00:00Z",
                "published_at": "2027-03-01T12:00:00Z",
                "url": "https://www.twitch.tv/videos/335921246", "thumbnail_url": "",
                "viewable": "public", "view_count": 10, "language": "en", "type": "archive",
                "duration": "1h0m0s", "muted_segments": null
            }
        ],
        "pagination": {}
    }))
}

async fn start(twitch: Twitch) -> (Shared, HelixDirectory) {
    let shared = Arc::new(Mutex::new(twitch));
    let router = Router::new()
        .route("/oauth2/token", post(token))
        .route("/helix/search/categories", get(search))
        .route("/helix/streams", get(streams))
        .route("/helix/videos", get(videos))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let directory = HelixDirectory::new(
        reqwest::Client::new(),
        TwitchEndpoints {
            id: base.clone(),
            api: base,
            eventsub: Url::parse("ws://127.0.0.1:9/ws").unwrap(),
        },
        "app-id".to_owned(),
        "app-secret".to_owned(),
    );
    (shared, directory)
}

fn slay() -> Vec<TwitchCategory> {
    vec![TwitchCategory {
        id: "1000".to_owned(),
        name: "Slay the Spire".to_owned(),
    }]
}

#[tokio::test]
async fn categories_are_searched_with_one_app_token() {
    let (twitch, directory) = start(Twitch::default()).await;

    let first = directory.search_categories("slay").await.unwrap();
    let second = directory.search_categories("spire").await.unwrap();

    assert_eq!(first, slay());
    assert_eq!(second, slay());
    let twitch = twitch.lock().unwrap();
    assert_eq!(twitch.granted, 1);
    assert_eq!(
        twitch.searches,
        [
            ("Bearer app-token-1".to_owned(), "slay".to_owned()),
            ("Bearer app-token-1".to_owned(), "spire".to_owned())
        ]
    );
}

#[tokio::test]
async fn a_token_twitch_no_longer_accepts_is_replaced() {
    let (twitch, directory) = start(Twitch::default()).await;
    directory.search_categories("slay").await.unwrap();
    twitch.lock().unwrap().reject_next = true;

    let found = directory.search_categories("slay").await.unwrap();

    assert_eq!(found, slay());
    let twitch = twitch.lock().unwrap();
    assert_eq!(twitch.granted, 2);
    assert_eq!(twitch.searches[1].0, "Bearer app-token-2");
}

#[tokio::test]
async fn refused_credentials_fail_the_search() {
    let twitch = Twitch {
        refuse_credentials: true,
        ..Twitch::default()
    };
    let (_twitch, directory) = start(twitch).await;

    let found = directory.search_categories("slay").await;

    assert!(matches!(found, Err(DirectoryError::Failed(_))), "{found:?}");
}

fn twitchdev() -> LiveStream {
    LiveStream {
        channel_id: "141981764".to_owned(),
        login: "twitchdev".to_owned(),
        display_name: "TwitchDev".to_owned(),
        viewers: 78,
        language: "en".to_owned(),
        category_id: "1000".to_owned(),
        category_name: "Slay the Spire".to_owned(),
        title: "Climbing".to_owned(),
        stream_id: "40001".to_owned(),
        started_at: datetime!(2027-03-10 12:00 UTC),
    }
}

#[tokio::test]
async fn a_category_is_listed_a_page_at_a_time_in_the_languages_asked_for() {
    let (twitch, directory) = start(Twitch::default()).await;
    let languages = ["en".to_owned(), "sv".to_owned()];

    let first = directory
        .live_in_category("1000", &languages, None)
        .await
        .unwrap();
    let last = directory
        .live_in_category("1000", &[], first.next.as_deref())
        .await
        .unwrap();

    assert_eq!(
        first,
        StreamPage {
            streams: vec![twitchdev()],
            next: Some("cursor-2".to_owned())
        }
    );
    assert_eq!(last.next, None);
    assert_eq!(
        twitch.lock().unwrap().stream_asks,
        [
            "game_id=1000&first=100&language=en&language=sv",
            "game_id=1000&first=100&after=cursor-2"
        ]
    );
}

#[tokio::test]
async fn channels_are_asked_about_together() {
    let (twitch, directory) = start(Twitch::default()).await;
    let channels = ["141981764".to_owned(), "12826".to_owned()];

    let live = directory.live_channels(&channels).await.unwrap();

    assert_eq!(live, [twitchdev()]);
    assert_eq!(
        twitch.lock().unwrap().stream_asks,
        ["first=100&user_id=141981764&user_id=12826"]
    );
}

#[tokio::test]
async fn channels_are_asked_about_by_login_too() {
    let (twitch, directory) = start(Twitch::default()).await;
    let logins = ["twitchdev".to_owned(), "yara".to_owned()];

    let live = directory.live_logins(&logins).await.unwrap();

    assert_eq!(live, [twitchdev()]);
    assert_eq!(
        twitch.lock().unwrap().stream_asks,
        ["first=100&user_login=twitchdev&user_login=yara"]
    );
}

#[tokio::test]
async fn a_channels_past_broadcasts_name_the_streams_they_record() {
    let (twitch, directory) = start(Twitch::default()).await;

    let archives = directory.archives("141981764").await.unwrap();

    assert_eq!(
        archives,
        [
            Archive {
                video_id: "335921245".to_owned(),
                stream_id: Some("40001".to_owned()),
                url: "https://www.twitch.tv/videos/335921245".to_owned(),
                created_at: datetime!(2027-03-10 12:00:05 UTC),
            },
            Archive {
                video_id: "335921246".to_owned(),
                stream_id: None,
                url: "https://www.twitch.tv/videos/335921246".to_owned(),
                created_at: datetime!(2027-03-01 12:00 UTC),
            }
        ]
    );
    assert_eq!(
        twitch.lock().unwrap().stream_asks,
        ["user_id=141981764&type=archive&first=100"]
    );
}
