//! The stream directory on Twitch's Helix API, asked as the application
//! (an app access token from the client credentials), not as a member.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Mutex;

use super::{
    Archive, DirectoryError, DirectoryFuture, LiveStream, MAX_CHANNELS_PER_ASK, StreamDirectory,
    StreamPage, TwitchCategory,
};
use crate::channels::helix::TwitchEndpoints;

/// How many categories one search returns.
const SEARCH_RESULTS: &str = "20";

/// How long before Twitch's expiry an app token is replaced.
const TOKEN_MARGIN: Duration = Duration::from_mins(5);

pub struct HelixDirectory {
    http: reqwest::Client,
    endpoints: TwitchEndpoints,
    client_id: String,
    client_secret: String,
    token: Mutex<Option<AppToken>>,
}

struct AppToken {
    value: String,
    renew_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Categories {
    data: Vec<TwitchCategory>,
}

/// How many streams or videos one page asks for, Helix's largest page.
const STREAMS_PER_PAGE: &str = "100";

#[derive(Deserialize)]
struct Streams {
    data: Vec<Stream>,
    #[serde(default)]
    pagination: Pagination,
}

#[derive(Deserialize, Default)]
struct Pagination {
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    id: String,
    #[serde(with = "time::serde::rfc3339")]
    started_at: time::OffsetDateTime,
    user_id: String,
    user_login: String,
    user_name: String,
    game_id: String,
    game_name: String,
    title: String,
    viewer_count: u32,
    language: String,
}

impl From<Stream> for LiveStream {
    fn from(stream: Stream) -> Self {
        Self {
            channel_id: stream.user_id,
            login: stream.user_login,
            display_name: stream.user_name,
            viewers: stream.viewer_count,
            language: stream.language,
            category_id: stream.game_id,
            category_name: stream.game_name,
            title: stream.title,
            stream_id: stream.id,
            started_at: stream.started_at,
        }
    }
}

#[derive(Deserialize)]
struct Videos {
    data: Vec<Video>,
}

#[derive(Deserialize)]
struct Video {
    id: String,
    stream_id: Option<String>,
    url: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
}

fn failed(what: &str, error: &reqwest::Error) -> DirectoryError {
    DirectoryError::Failed(format!("{what}: {error}"))
}

impl HelixDirectory {
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: TwitchEndpoints,
        client_id: String,
        client_secret: String,
    ) -> Self {
        Self {
            http,
            endpoints,
            client_id,
            client_secret,
            token: Mutex::new(None),
        }
    }

    /// The app token, asked for anew when there is none or it nears expiry.
    async fn token(&self) -> Result<String, DirectoryError> {
        let mut token = self.token.lock().await;
        if let Some(current) = token.as_ref()
            && Instant::now() < current.renew_at
        {
            return Ok(current.value.clone());
        }
        let granted: TokenResponse = self
            .http
            .post(TwitchEndpoints::join(&self.endpoints.id, "oauth2/token"))
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("grant_type", "client_credentials"),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed("Twitch refused the application's credentials", &error))?
            .json()
            .await
            .map_err(|error| failed("Twitch's token was not readable", &error))?;
        let lifetime = Duration::from_secs(granted.expires_in).saturating_sub(TOKEN_MARGIN);
        *token = Some(AppToken {
            value: granted.access_token.clone(),
            renew_at: Instant::now() + lifetime,
        });
        Ok(granted.access_token)
    }

    async fn forget_token(&self) {
        *self.token.lock().await = None;
    }

    /// GETs a Helix path with the app token, asking for a new token once
    /// when Twitch no longer accepts the one held.
    async fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, DirectoryError> {
        let url = TwitchEndpoints::join(&self.endpoints.api, path);
        for attempt in 0..2 {
            let response = self
                .http
                .get(url.clone())
                .query(query)
                .bearer_auth(self.token().await?)
                .header("Client-Id", &self.client_id)
                .send()
                .await
                .map_err(|error| failed("Twitch could not be reached", &error))?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.forget_token().await;
                continue;
            }
            return response
                .error_for_status()
                .map_err(|error| failed("Twitch refused the request", &error));
        }
        unreachable!("the second attempt returns")
    }

    /// The live streams of the channels whose `key` (`user_id` or
    /// `user_login`) is one of `values`.
    async fn live_streams(
        &self,
        key: &str,
        values: &[String],
    ) -> Result<Vec<LiveStream>, DirectoryError> {
        assert!(
            values.len() <= MAX_CHANNELS_PER_ASK,
            "at most {MAX_CHANNELS_PER_ASK} channels are asked about at once"
        );
        let mut query = vec![("first", STREAMS_PER_PAGE)];
        query.extend(values.iter().map(|value| (key, value.as_str())));
        let streams: Streams = self
            .get("helix/streams", &query)
            .await?
            .json()
            .await
            .map_err(|error| failed("Twitch's streams were not readable", &error))?;
        Ok(streams.data.into_iter().map(LiveStream::from).collect())
    }
}

impl StreamDirectory for HelixDirectory {
    fn search_categories<'a>(&'a self, query: &'a str) -> DirectoryFuture<'a, Vec<TwitchCategory>> {
        Box::pin(async move {
            let categories: Categories = self
                .get(
                    "helix/search/categories",
                    &[("query", query), ("first", SEARCH_RESULTS)],
                )
                .await?
                .json()
                .await
                .map_err(|error| failed("Twitch's categories were not readable", &error))?;
            Ok(categories.data)
        })
    }

    fn live_in_category<'a>(
        &'a self,
        category_id: &'a str,
        languages: &'a [String],
        after: Option<&'a str>,
    ) -> DirectoryFuture<'a, StreamPage> {
        Box::pin(async move {
            let mut query = vec![("game_id", category_id), ("first", STREAMS_PER_PAGE)];
            query.extend(
                languages
                    .iter()
                    .map(|language| ("language", language.as_str())),
            );
            query.extend(after.map(|cursor| ("after", cursor)));
            let streams: Streams = self
                .get("helix/streams", &query)
                .await?
                .json()
                .await
                .map_err(|error| failed("Twitch's streams were not readable", &error))?;
            Ok(StreamPage {
                streams: streams.data.into_iter().map(LiveStream::from).collect(),
                next: streams
                    .pagination
                    .cursor
                    .filter(|cursor| !cursor.is_empty()),
            })
        })
    }

    fn live_channels<'a>(
        &'a self,
        channel_ids: &'a [String],
    ) -> DirectoryFuture<'a, Vec<LiveStream>> {
        Box::pin(self.live_streams("user_id", channel_ids))
    }

    fn live_logins<'a>(&'a self, logins: &'a [String]) -> DirectoryFuture<'a, Vec<LiveStream>> {
        Box::pin(self.live_streams("user_login", logins))
    }

    fn archives<'a>(&'a self, channel_id: &'a str) -> DirectoryFuture<'a, Vec<Archive>> {
        Box::pin(async move {
            let videos: Videos = self
                .get(
                    "helix/videos",
                    &[
                        ("user_id", channel_id),
                        ("type", "archive"),
                        ("first", STREAMS_PER_PAGE),
                    ],
                )
                .await?
                .json()
                .await
                .map_err(|error| failed("Twitch's videos were not readable", &error))?;
            Ok(videos
                .data
                .into_iter()
                .map(|video| Archive {
                    video_id: video.id,
                    stream_id: video.stream_id.filter(|id| !id.is_empty()),
                    url: video.url,
                    created_at: video.created_at,
                })
                .collect())
        })
    }
}
