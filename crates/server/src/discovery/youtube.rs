//! The video directory on the YouTube Data API, asked with the server's API
//! key, which reads public data only.

use reqwest::StatusCode;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use super::videos::{FoundVideo, MAX_IDS_PER_ASK, SearchPage, Video, VideoChannel, VideoDirectory};
use super::{DirectoryError, DirectoryFuture};

/// Where the YouTube Data API is reached.
pub const YOUTUBE_API: &str = "https://youtube.googleapis.com/youtube/v3/";

/// How many videos one search page asks for, the API's largest page.
const SEARCH_RESULTS: &str = "50";

pub struct YouTubeDirectory {
    http: reqwest::Client,
    /// The API's base URL, ending in a slash.
    api: Url,
    api_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    /// Absent when nothing matched.
    #[serde(default = "Vec::new")]
    items: Vec<T>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResult {
    id: SearchResultId,
    snippet: SearchSnippet,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResultId {
    video_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchSnippet {
    channel_id: String,
    channel_title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Channel {
    id: String,
    snippet: ChannelSnippet,
    statistics: ChannelStatistics,
    content_details: ChannelContentDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelSnippet {
    title: String,
    custom_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelStatistics {
    /// A number in a string, absent when hidden.
    subscriber_count: Option<String>,
    hidden_subscriber_count: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelContentDetails {
    related_playlists: RelatedPlaylists,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelatedPlaylists {
    uploads: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistItem {
    content_details: PlaylistItemContentDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistItemContentDetails {
    video_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoResource {
    id: String,
    snippet: VideoSnippet,
    statistics: VideoStatistics,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoSnippet {
    channel_id: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(with = "time::serde::rfc3339")]
    published_at: OffsetDateTime,
    default_audio_language: Option<String>,
    /// "upcoming" for a scheduled premiere or stream, "live" while it airs.
    #[serde(default)]
    live_broadcast_content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoStatistics {
    /// A number in a string, absent when the owner hides it.
    view_count: Option<String>,
}

fn failed(what: &str, error: &impl std::fmt::Display) -> DirectoryError {
    DirectoryError::Failed(format!("{what}: {error}"))
}

/// A count YouTube sends as a string of digits.
fn count(raw: &str) -> Result<u64, DirectoryError> {
    raw.parse()
        .map_err(|error| failed("YouTube sent a count that is not a number", &error))
}

impl TryFrom<Channel> for VideoChannel {
    type Error = DirectoryError;

    fn try_from(channel: Channel) -> Result<Self, Self::Error> {
        let subscribers = match channel.statistics.subscriber_count {
            Some(raw) if !channel.statistics.hidden_subscriber_count => Some(count(&raw)?),
            _ => None,
        };
        Ok(Self {
            channel_id: channel.id,
            title: channel.snippet.title,
            handle: channel
                .snippet
                .custom_url
                .filter(|handle| handle.starts_with('@')),
            subscribers,
            uploads_playlist: channel.content_details.related_playlists.uploads,
        })
    }
}

/// The video with its views, or none when its owner hides them or it has
/// not aired yet: a scheduled premiere or stream is dated when it was
/// scheduled, and one still live has not ended.
fn video(resource: VideoResource) -> Result<Option<Video>, DirectoryError> {
    if matches!(
        resource.snippet.live_broadcast_content.as_str(),
        "upcoming" | "live"
    ) {
        return Ok(None);
    }
    let Some(views) = resource.statistics.view_count else {
        return Ok(None);
    };
    Ok(Some(Video {
        video_id: resource.id,
        channel_id: resource.snippet.channel_id,
        title: resource.snippet.title,
        description: resource.snippet.description,
        published_at: resource.snippet.published_at,
        views: count(&views)?,
        language: resource.snippet.default_audio_language,
    }))
}

impl YouTubeDirectory {
    /// # Panics
    ///
    /// When `api` cannot be a base URL, such as one ending without a slash.
    #[must_use]
    pub fn new(http: reqwest::Client, api: Url, api_key: String) -> Self {
        assert!(
            api.path().ends_with('/'),
            "the YouTube API's base URL ends in a slash"
        );
        Self { http, api, api_key }
    }

    /// GETs an API resource with the key and reads its page of items. A
    /// resource YouTube does not have reads as `None`.
    async fn get<T: DeserializeOwned>(
        &self,
        resource: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<Page<T>>, DirectoryError> {
        let url = self
            .api
            .join(resource)
            .expect("resource names are relative paths");
        let response = self
            .http
            .get(url)
            .query(query)
            .header("x-goog-api-key", &self.api_key)
            .send()
            .await
            .map_err(|error| failed("YouTube could not be reached", &error))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = response
            .error_for_status()
            .map_err(|error| failed(&format!("YouTube refused to list {resource}"), &error))?;
        let page = response
            .json()
            .await
            .map_err(|error| failed(&format!("YouTube's {resource} were not readable"), &error))?;
        Ok(Some(page))
    }

    /// The channels `filter` picks out.
    async fn channels_where(
        &self,
        filter: &[(&str, &str)],
    ) -> Result<Vec<VideoChannel>, DirectoryError> {
        let mut query = vec![("part", "snippet,statistics,contentDetails")];
        query.extend_from_slice(filter);
        self.get::<Channel>("channels", &query)
            .await?
            .map_or_else(Vec::new, |page| page.items)
            .into_iter()
            .map(VideoChannel::try_from)
            .collect()
    }
}

impl VideoDirectory for YouTubeDirectory {
    fn search_videos<'a>(
        &'a self,
        term: &'a str,
        published_after: OffsetDateTime,
        page: Option<&'a str>,
    ) -> DirectoryFuture<'a, SearchPage> {
        Box::pin(async move {
            let after = published_after
                .format(&Rfc3339)
                .expect("a moment formats as RFC 3339");
            let mut query = vec![
                ("part", "snippet"),
                ("type", "video"),
                ("order", "viewCount"),
                ("q", term),
                ("publishedAfter", after.as_str()),
                ("maxResults", SEARCH_RESULTS),
            ];
            query.extend(page.map(|token| ("pageToken", token)));
            let Some(found) = self.get::<SearchResult>("search", &query).await? else {
                return Err(DirectoryError::Failed(
                    "YouTube's search was not found".to_owned(),
                ));
            };
            Ok(SearchPage {
                videos: found
                    .items
                    .into_iter()
                    .filter_map(|result| {
                        Some(FoundVideo {
                            video_id: result.id.video_id?,
                            channel_id: result.snippet.channel_id,
                            channel_title: result.snippet.channel_title,
                        })
                    })
                    .collect(),
                next: found.next_page_token.filter(|token| !token.is_empty()),
            })
        })
    }

    fn channels<'a>(&'a self, channel_ids: &'a [String]) -> DirectoryFuture<'a, Vec<VideoChannel>> {
        Box::pin(async move {
            assert!(
                channel_ids.len() <= MAX_IDS_PER_ASK,
                "at most {MAX_IDS_PER_ASK} channels are asked about at once"
            );
            let ids = channel_ids.join(",");
            self.channels_where(&[("id", ids.as_str()), ("maxResults", "50")])
                .await
        })
    }

    fn channel_by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> DirectoryFuture<'a, Option<VideoChannel>> {
        Box::pin(async move {
            Ok(self
                .channels_where(&[("forHandle", handle)])
                .await?
                .into_iter()
                .next())
        })
    }

    fn latest_uploads<'a>(
        &'a self,
        playlist_id: &'a str,
        count: usize,
    ) -> DirectoryFuture<'a, Vec<String>> {
        Box::pin(async move {
            assert!(
                count <= MAX_IDS_PER_ASK,
                "at most {MAX_IDS_PER_ASK} uploads are asked for at once"
            );
            let count = count.to_string();
            let found = self
                .get::<PlaylistItem>(
                    "playlistItems",
                    &[
                        ("part", "contentDetails"),
                        ("playlistId", playlist_id),
                        ("maxResults", count.as_str()),
                    ],
                )
                .await?;
            // A channel without uploads has no uploads playlist to read.
            Ok(found
                .map_or_else(Vec::new, |page| page.items)
                .into_iter()
                .map(|item| item.content_details.video_id)
                .collect())
        })
    }

    fn videos<'a>(&'a self, video_ids: &'a [String]) -> DirectoryFuture<'a, Vec<Video>> {
        Box::pin(async move {
            assert!(
                video_ids.len() <= MAX_IDS_PER_ASK,
                "at most {MAX_IDS_PER_ASK} videos are asked about at once"
            );
            let ids = video_ids.join(",");
            let found = self
                .get::<VideoResource>(
                    "videos",
                    &[("part", "snippet,statistics"), ("id", ids.as_str())],
                )
                .await?;
            let mut videos = Vec::new();
            for resource in found.map_or_else(Vec::new, |page| page.items) {
                videos.extend(video(resource)?);
            }
            Ok(videos)
        })
    }
}
