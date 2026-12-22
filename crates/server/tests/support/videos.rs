//! A video directory with a scripted YouTube: the videos each term finds,
//! and the channels and videos it describes.

use std::sync::Mutex;

use campaigen_server::discovery::videos::{
    FoundVideo, SearchPage, Video, VideoChannel, VideoDirectory,
};
use campaigen_server::discovery::{DirectoryError, DirectoryFuture};
use time::OffsetDateTime;
use time::macros::datetime;

/// The videos per search page; small, so tests reach several pages.
pub const PAGE_SIZE: usize = 2;

#[derive(Default)]
pub struct FakeVideos {
    /// What a search for each lower-case term finds, most viewed first.
    pub found: Vec<(String, Vec<FoundVideo>)>,
    pub channels: Vec<VideoChannel>,
    /// Every video, newest first within its channel.
    pub videos: Mutex<Vec<Video>>,
    /// Search terms and playlists YouTube fails to answer for.
    pub failing: Vec<String>,
    /// Every ask, as "search <term> <page or ->", "channels <ids>",
    /// "handle <handle>", "uploads <playlist>" or "videos <ids>".
    pub asks: Mutex<Vec<String>>,
}

/// A video `term` finds on `channel`.
pub fn found(video: &str, channel: &str) -> FoundVideo {
    FoundVideo {
        video_id: video.to_owned(),
        channel_id: channel.to_owned(),
        channel_title: format!("{channel} as found"),
    }
}

/// A channel whose uploads playlist is "uploads-<channel>".
pub fn channel(id: &str, subscribers: Option<u64>) -> VideoChannel {
    VideoChannel {
        channel_id: id.to_owned(),
        title: format!("{id} now"),
        handle: Some(format!("@{id}")),
        subscribers,
        uploads_playlist: Some(format!("uploads-{id}")),
    }
}

pub fn video(id: &str, channel: &str, views: u64) -> Video {
    Video {
        video_id: id.to_owned(),
        channel_id: channel.to_owned(),
        title: format!("{id} title"),
        description: String::new(),
        published_at: datetime!(2026-12-01 12:00 UTC),
        views,
        language: Some("en".to_owned()),
    }
}

impl FakeVideos {
    pub fn asks(&self) -> Vec<String> {
        self.asks.lock().unwrap().clone()
    }

    fn ask(&self, ask: String) {
        self.asks.lock().unwrap().push(ask);
    }

    pub fn set_videos(&self, videos: Vec<Video>) {
        *self.videos.lock().unwrap() = videos;
    }

    fn fails(&self, what: &str) -> bool {
        self.failing.iter().any(|failing| failing == what)
    }
}

impl VideoDirectory for FakeVideos {
    fn search_videos<'a>(
        &'a self,
        term: &'a str,
        _published_after: OffsetDateTime,
        page: Option<&'a str>,
    ) -> DirectoryFuture<'a, SearchPage> {
        self.ask(format!("search {term} {}", page.unwrap_or("-")));
        if self.fails(term) {
            return Box::pin(async { Err(DirectoryError::Failed("503".to_owned())) });
        }
        let matching = self
            .found
            .iter()
            .find(|(known, _)| known == term)
            .map_or_else(Vec::new, |(_, videos)| videos.clone());
        let start: usize = page.map_or(0, |token| token.parse().unwrap());
        let end = (start + PAGE_SIZE).min(matching.len());
        let found = SearchPage {
            videos: matching[start.min(end)..end].to_vec(),
            next: (end < matching.len()).then(|| end.to_string()),
        };
        Box::pin(async move { Ok(found) })
    }

    fn channels<'a>(&'a self, channel_ids: &'a [String]) -> DirectoryFuture<'a, Vec<VideoChannel>> {
        self.ask(format!("channels {}", channel_ids.join(",")));
        let known = self
            .channels
            .iter()
            .filter(|channel| channel_ids.contains(&channel.channel_id))
            .cloned()
            .collect();
        Box::pin(async move { Ok(known) })
    }

    fn channel_by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> DirectoryFuture<'a, Option<VideoChannel>> {
        self.ask(format!("handle {handle}"));
        let known = self
            .channels
            .iter()
            .find(|channel| {
                channel
                    .handle
                    .as_deref()
                    .is_some_and(|known| known.eq_ignore_ascii_case(handle))
            })
            .cloned();
        Box::pin(async move { Ok(known) })
    }

    fn latest_uploads<'a>(
        &'a self,
        playlist_id: &'a str,
        count: usize,
    ) -> DirectoryFuture<'a, Vec<String>> {
        self.ask(format!("uploads {playlist_id}"));
        if self.fails(playlist_id) {
            return Box::pin(async { Err(DirectoryError::Failed("403".to_owned())) });
        }
        let uploads = self
            .videos
            .lock()
            .unwrap()
            .iter()
            .filter(|video| format!("uploads-{}", video.channel_id) == playlist_id)
            .take(count)
            .map(|video| video.video_id.clone())
            .collect();
        Box::pin(async move { Ok(uploads) })
    }

    fn videos<'a>(&'a self, video_ids: &'a [String]) -> DirectoryFuture<'a, Vec<Video>> {
        let mut sorted = video_ids.to_vec();
        sorted.sort();
        self.ask(format!("videos {}", sorted.join(",")));
        let known = self
            .videos
            .lock()
            .unwrap()
            .iter()
            .filter(|video| video_ids.contains(&video.video_id))
            .cloned()
            .collect();
        Box::pin(async move { Ok(known) })
    }
}
