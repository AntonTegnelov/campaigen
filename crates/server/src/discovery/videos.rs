//! The videos on a video platform, as discovery reads them: found by search
//! terms, then looked up by channel.

use time::OffsetDateTime;

use super::DirectoryFuture;

/// The most channels or videos one ask is about.
pub const MAX_IDS_PER_ASK: usize = 50;

/// A video a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundVideo {
    pub video_id: String,
    pub channel_id: String,
    pub channel_title: String,
}

/// One page of a search, most viewed first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    pub videos: Vec<FoundVideo>,
    /// Where the next page starts; none after the last page.
    pub next: Option<String>,
}

/// A channel as the platform describes it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoChannel {
    pub channel_id: String,
    pub title: String,
    /// Such as "@aeriasong"; none when the channel has no handle.
    pub handle: Option<String>,
    /// None when the channel hides the count.
    pub subscribers: Option<u64>,
    /// The playlist of the channel's uploads.
    pub uploads_playlist: Option<String>,
}

/// A video with its views now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    pub video_id: String,
    pub channel_id: String,
    pub title: String,
    pub description: String,
    pub published_at: OffsetDateTime,
    pub views: u64,
    /// The spoken language, when the channel states it.
    pub language: Option<String>,
}

pub trait VideoDirectory: Send + Sync {
    /// A page of the videos published since `published_after` that match
    /// `term`, most viewed first, starting where `page` says.
    fn search_videos<'a>(
        &'a self,
        term: &'a str,
        published_after: OffsetDateTime,
        page: Option<&'a str>,
    ) -> DirectoryFuture<'a, SearchPage>;

    /// The channels among `channel_ids` that exist, for at most
    /// [`MAX_IDS_PER_ASK`] ids.
    fn channels<'a>(&'a self, channel_ids: &'a [String]) -> DirectoryFuture<'a, Vec<VideoChannel>>;

    /// The channel with `handle`, such as "@aeriasong", when one has it.
    fn channel_by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> DirectoryFuture<'a, Option<VideoChannel>>;

    /// The ids of the latest `count` videos in an uploads playlist, newest
    /// first, for a `count` of at most [`MAX_IDS_PER_ASK`].
    fn latest_uploads<'a>(
        &'a self,
        playlist_id: &'a str,
        count: usize,
    ) -> DirectoryFuture<'a, Vec<String>>;

    /// The videos among `video_ids` that can be seen, have aired and show
    /// their views, for at most [`MAX_IDS_PER_ASK`] ids.
    fn videos<'a>(&'a self, video_ids: &'a [String]) -> DirectoryFuture<'a, Vec<Video>>;
}
