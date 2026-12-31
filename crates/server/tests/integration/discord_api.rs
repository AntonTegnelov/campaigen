//! The Discord bot against a fake Discord on localhost, answering in the
//! shapes Discord's documentation gives.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use campaigen_server::channels::discord_api::DiscordApi;
use campaigen_server::channels::discord_servers::{
    AddedServer, DiscordBot, DiscordError, ReadableChannel,
};
use campaigen_server::channels::grant::OAuthClient;
use serde_json::{Value, json};
use time::macros::datetime;
use url::Url;

const MESSAGE_CONTENT_LIMITED: u64 = 1 << 19;

struct Discord {
    flags: u64,
    /// How many calls for messages the rate limit still refuses.
    rate_limited: usize,
    asked_after: Vec<String>,
}

type Shared = Arc<Mutex<Discord>>;

fn as_bot(headers: &HeaderMap) {
    assert_eq!(headers["authorization"], "Bot bot-token");
    let agent = headers["user-agent"].to_str().unwrap();
    assert!(agent.starts_with("DiscordBot ("), "{agent}");
}

fn refused(status: StatusCode, code: u32, message: &str) -> Response {
    (status, Json(json!({ "message": message, "code": code }))).into_response()
}

async fn token(headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Json<Value> {
    // `client-id:client-secret`
    assert_eq!(
        headers["authorization"],
        "Basic Y2xpZW50LWlkOmNsaWVudC1zZWNyZXQ="
    );
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "the-code");
    assert_eq!(
        form["redirect_uri"],
        "https://campaigen.test/discord/callback"
    );
    Json(json!({
        "token_type": "Bearer", "access_token": "member-token", "expires_in": 604_800,
        "refresh_token": "unused", "scope": "bot identify",
        "guild": { "id": "290926798626357999", "name": "Yara and Parabel", "roles": [] }
    }))
}

async fn me(headers: HeaderMap) -> Json<Value> {
    assert_eq!(headers["authorization"], "Bearer member-token");
    Json(json!({ "id": "501", "username": "anton", "global_name": "Anton" }))
}

async fn application(State(discord): State<Shared>, headers: HeaderMap) -> Json<Value> {
    as_bot(&headers);
    Json(json!({ "id": "1", "name": "Hypelican", "flags": discord.lock().unwrap().flags }))
}

async fn channels(headers: HeaderMap, Path(guild): Path<String>) -> Response {
    as_bot(&headers);
    if guild != "g1" {
        return refused(StatusCode::NOT_FOUND, 10004, "Unknown Guild");
    }
    Json(json!([
        { "id": "10", "type": 4, "name": "Text channels" },
        { "id": "11", "type": 0, "name": "general", "last_message_id": "105" },
        { "id": "12", "type": 0, "name": "empty", "last_message_id": null },
        { "id": "13", "type": 2, "name": "voice", "last_message_id": "900" },
        { "id": "14", "type": 15, "name": "forum", "last_message_id": "15" }
    ]))
    .into_response()
}

async fn threads(headers: HeaderMap) -> Json<Value> {
    as_bot(&headers);
    Json(json!({
        "threads": [{ "id": "15", "type": 11, "name": "post", "last_message_id": "200" }],
        "members": []
    }))
}

fn message(id: &str, kind: u8, content: &str) -> Value {
    json!({
        "id": id, "type": kind, "channel_id": "11", "content": content,
        "author": { "id": "701", "username": "yara_plays", "global_name": "Yara" },
        "timestamp": "2026-12-18T14:02:05.123000+00:00", "edited_timestamp": null,
        "mentions": [], "attachments": [], "embeds": []
    })
}

async fn messages(
    State(discord): State<Shared>,
    headers: HeaderMap,
    Path(channel): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    as_bot(&headers);
    if channel != "11" {
        return refused(StatusCode::FORBIDDEN, 50001, "Missing Access");
    }
    assert_eq!(query["limit"], "100");
    let mut discord = discord.lock().unwrap();
    if discord.rate_limited > 0 {
        discord.rate_limited -= 1;
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", "0")],
            Json(json!({ "message": "You are being rate limited.", "retry_after": 0.0 })),
        )
            .into_response();
    }
    discord.asked_after.push(query["after"].clone());
    let joined = message("108", 7, "");
    let mut bot = message("107", 0, "I am a bot");
    bot["author"]["bot"] = json!(true);
    let mut hook = message("106", 0, "I am a webhook");
    hook["webhook_id"] = json!("77");
    let mut forward = message("105", 0, "");
    forward["message_snapshots"] = json!([{ "message": { "content": "From our DMs" } }]);
    let mut reply = message("104", 19, "Thanks <@501>, <@!501>!");
    reply["mentions"] = json!([{ "id": "501", "username": "anton", "global_name": null }]);
    let mut file = message("103", 0, "The contract:");
    file["attachments"] =
        json!([{ "id": "1", "filename": "contract.pdf", "url": "https://cdn.test" }]);
    let poll = message("102", 0, "");
    Json(json!([joined, bot, hook, forward, reply, file, poll])).into_response()
}

async fn leave(headers: HeaderMap, Path(guild): Path<String>) -> Response {
    as_bot(&headers);
    if guild == "g1" {
        StatusCode::NO_CONTENT.into_response()
    } else {
        refused(StatusCode::NOT_FOUND, 10004, "Unknown Guild")
    }
}

async fn start(discord: Discord) -> (Shared, DiscordApi) {
    let shared = Arc::new(Mutex::new(discord));
    let router = Router::new()
        .route("/api/v10/oauth2/token", post(token))
        .route("/api/v10/users/@me", get(me))
        .route("/api/v10/applications/@me", get(application))
        .route("/api/v10/guilds/{guild}/channels", get(channels))
        .route("/api/v10/guilds/{guild}/threads/active", get(threads))
        .route("/api/v10/channels/{channel}/messages", get(messages))
        .route("/api/v10/users/@me/guilds/{guild}", delete(leave))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = OAuthClient {
        id: "client-id".to_owned(),
        secret: "client-secret".to_owned(),
        redirect_url: Url::parse("https://campaigen.test/discord/callback").unwrap(),
    };
    let api = DiscordApi::new(reqwest::Client::new(), base, client, "bot-token".to_owned());
    (shared, api)
}

fn discord() -> Discord {
    Discord {
        flags: MESSAGE_CONTENT_LIMITED,
        rate_limited: 0,
        asked_after: Vec::new(),
    }
}

#[tokio::test]
async fn the_consent_adds_a_bot_that_only_reads() {
    let (_, api) = start(discord()).await;

    let consent = api.start_connection().unwrap();

    let query: HashMap<String, String> = consent.redirect_url.query_pairs().into_owned().collect();
    assert_eq!(consent.redirect_url.path(), "/oauth2/authorize");
    assert_eq!(query["client_id"], "client-id");
    assert_eq!(query["scope"], "bot identify");
    // Viewing channels (1 << 10) and reading their history (1 << 16).
    assert_eq!(query["permissions"], (1024 + 65536).to_string());
    assert_eq!(query["response_type"], "code");
    assert_eq!(
        query["redirect_uri"],
        "https://campaigen.test/discord/callback"
    );
    assert_eq!(query["state"], consent.csrf_state);
}

#[tokio::test]
async fn a_finished_consent_names_the_server_and_who_added_the_bot() {
    let (_, api) = start(discord()).await;

    let added = api.finish_connection("the-code".to_owned()).await.unwrap();

    assert_eq!(
        added,
        AddedServer {
            guild_id: "290926798626357999".to_owned(),
            name: "Yara and Parabel".to_owned(),
            added_by: "501".to_owned(),
        }
    );
}

#[tokio::test]
async fn text_channels_and_threads_with_messages_are_read() {
    let (_, api) = start(discord()).await;

    let channels = api.channels("g1".to_owned()).await.unwrap();

    let expected = [("11", "105"), ("15", "200")].map(|(channel, newest)| ReadableChannel {
        channel_id: channel.to_owned(),
        newest_message: newest.to_owned(),
    });
    assert_eq!(channels, expected);
}

#[tokio::test]
async fn a_server_the_bot_is_not_in_is_removed() {
    let (_, api) = start(discord()).await;

    let channels = api.channels("g2".to_owned()).await;
    let left = api.leave("g2".to_owned()).await;

    assert!(matches!(channels, Err(DiscordError::Removed)));
    assert!(matches!(left, Err(DiscordError::Removed)));
    api.leave("g1".to_owned()).await.unwrap();
}

#[tokio::test]
async fn nothing_is_read_while_the_bot_may_not_see_what_messages_say() {
    let (_, api) = start(Discord {
        flags: 0,
        ..discord()
    })
    .await;

    let error = api.channels("g1".to_owned()).await.unwrap_err();

    assert!(error.to_string().contains("Message Content"), "{error}");
}

#[tokio::test]
async fn a_page_holds_what_people_wrote_and_reaches_past_the_rest() {
    let (shared, api) = start(Discord {
        rate_limited: 2,
        ..discord()
    })
    .await;

    let page = api.messages("11".to_owned(), None).await.unwrap();
    api.messages("11".to_owned(), Some("108".to_owned()))
        .await
        .unwrap();

    assert_eq!(shared.lock().unwrap().asked_after, ["0", "108"]);
    assert_eq!(page.last_read.as_deref(), Some("108"));
    let bodies: Vec<&str> = page
        .messages
        .iter()
        .map(|message| message.body.as_str())
        .collect();
    assert_eq!(
        bodies,
        [
            "[forwarded] From our DMs",
            "Thanks @anton, @anton!",
            "The contract:\n[file: contract.pdf]"
        ]
    );
    let first = &page.messages[0];
    assert_eq!(first.author_id, "701");
    assert_eq!(first.author_name, "Yara");
    assert_eq!(first.sent_at, datetime!(2026-12-18 14:02:05.123 UTC));
}

#[tokio::test]
async fn a_channel_closed_to_the_bot_is_empty() {
    let (_, api) = start(discord()).await;

    let page = api.messages("12".to_owned(), None).await.unwrap();

    assert_eq!((page.messages.len(), page.last_read), (0, None));
}
