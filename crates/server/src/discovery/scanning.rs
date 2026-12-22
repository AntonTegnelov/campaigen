//! YouTube scanning. Once a day every group's search terms are searched for
//! the week's most viewed videos, and the channels found are refreshed with
//! their subscribers and the views of their latest uploads, which is what
//! discovery judges them by. The channels of creators under contract are
//! refreshed too, and their uploads kept, which is what their deliverables
//! are checked by.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use time::OffsetDateTime;

use super::DirectoryError;
use super::videos::{MAX_IDS_PER_ASK, Video, VideoChannel, VideoDirectory};

/// How often a scan runs.
pub const SCAN_PERIOD: Duration = Duration::from_hours(24);

/// How far back a search looks for videos.
pub const SEARCH_DAYS: i64 = 7;

/// The most search pages read for one term in a scan. Search lists the
/// most viewed videos first, so this bounds how far down a term reaches.
pub const PAGES_PER_TERM: usize = 2;

/// The most search pages read in a scan, over all terms. YouTube allows
/// 100 searches a day, so this leaves room for a scan run by hand.
pub const SEARCH_PAGES_PER_SCAN: usize = 80;

/// The most channels refreshed in a scan. Each costs one unit for its
/// latest uploads, and one per 50 for itself and for its videos, well
/// inside the 10,000 units a day.
pub const CHANNELS_PER_SCAN: usize = 1000;

/// How many of a channel's latest uploads are read.
pub const LATEST_UPLOADS: usize = 10;

/// How long a channel is refreshed after a term last found it.
pub(crate) const FOUND_DAYS: i32 = 28;

/// How long a refresh lasts. Less than a day, so a channel refreshed in
/// one scan is refreshed again in the next even when that one starts a
/// little earlier in the day.
const REFRESH_HOURS: i32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanSummary {
    /// The terms searched.
    pub terms: usize,
    /// The videos the searches found.
    pub found: usize,
    /// The channels refreshed.
    pub refreshed: usize,
    /// The videos whose views were read.
    pub videos: usize,
    /// Whether a limit stopped the scan before it read everything.
    pub cut_short: bool,
    /// The asks YouTube failed, each logged; the scan went on without them.
    pub failures: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanningError {
    #[error(transparent)]
    Directory(#[from] DirectoryError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Every term some group searches YouTube for, lower-case, once each.
async fn terms(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select distinct lower(btrim(term)) as "term!"
           from discovery_criteria, unnest(youtube_terms) as term
           order by 1"#
    )
    .fetch_all(db)
    .await
}

/// A count as the database keeps it; no channel or video comes near the
/// largest.
fn stored(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Searches the terms, starting one term further along each scan so that
/// a term the page limit cuts off is searched first a scan later, and
/// keeps the channels found with the term that found them.
async fn search_terms(
    db: &PgPool,
    directory: &dyn VideoDirectory,
    scan_id: i64,
    terms: &[String],
    summary: &mut ScanSummary,
) -> Result<(), ScanningError> {
    let since = OffsetDateTime::now_utc() - time::Duration::days(SEARCH_DAYS);
    let start = usize::try_from(scan_id).expect("identity ids are positive") % terms.len();
    let mut pages = 0;
    'terms: for term in terms[start..].iter().chain(&terms[..start]) {
        let mut page = None;
        for _ in 0..PAGES_PER_TERM {
            if pages == SEARCH_PAGES_PER_SCAN {
                summary.cut_short = true;
                return Ok(());
            }
            let found = directory.search_videos(term, since, page.as_deref()).await;
            pages += 1;
            let found = match found {
                Ok(found) => found,
                Err(error) => {
                    tracing::warn!(%error, term, "searching YouTube failed; the term is searched again in the next scan");
                    summary.failures += 1;
                    continue 'terms;
                }
            };
            for video in &found.videos {
                sqlx::query!(
                    "insert into youtube_channels (channel_id, title) values ($1, $2)
                     on conflict (channel_id) do update set last_found_at = now()",
                    video.channel_id,
                    video.channel_title
                )
                .execute(db)
                .await?;
                sqlx::query!(
                    "insert into youtube_finds (channel_id, term) values ($1, $2)
                     on conflict (channel_id, term) do update set last_found_at = now()",
                    video.channel_id,
                    term
                )
                .execute(db)
                .await?;
            }
            summary.found += found.videos.len();
            page = found.next;
            if page.is_none() {
                break;
            }
        }
        summary.terms += 1;
    }
    Ok(())
}

/// The YouTube handles and channel ids of the parties of signed contracts
/// with a pending deliverable without a length, as their contacts give them.
async fn contracted_identities(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select distinct btrim(i.handle) as "handle!"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'youtube'
           where c.status = 'signed'
             and exists (select 1 from deliverables d
                         where d.contract_id = c.id and d.status = 'pending'
                           and d.duration_minutes is null)
           order by 1"#
    )
    .fetch_all(db)
    .await
}

/// Whether `identity` is written as a channel id rather than a handle.
fn is_channel_id(identity: &str) -> bool {
    identity.len() == 24
        && identity.starts_with("UC")
        && identity
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The channels of creators under contract. One a scan has not met yet is
/// asked about by its id or handle, and kept from then on.
async fn contracted_channels(
    db: &PgPool,
    directory: &dyn VideoDirectory,
    summary: &mut ScanSummary,
) -> Result<Vec<String>, ScanningError> {
    let mut channels = Vec::new();
    for identity in contracted_identities(db).await? {
        let known = sqlx::query_scalar!(
            "select channel_id from youtube_channels
             where channel_id = $1 or lower(handle) = lower('@' || ltrim($1, '@'))
             limit 1",
            identity
        )
        .fetch_optional(db)
        .await?;
        if let Some(channel_id) = known {
            channels.push(channel_id);
            continue;
        }
        let asked = if is_channel_id(&identity) {
            directory
                .channels(std::slice::from_ref(&identity))
                .await
                .map(|found| found.into_iter().next())
        } else {
            let handle = format!("@{}", identity.trim_start_matches('@'));
            directory.channel_by_handle(&handle).await
        };
        let channel = match asked {
            Ok(Some(channel)) => channel,
            Ok(None) => {
                tracing::info!(
                    identity,
                    "no YouTube channel has a contracted creator's handle or id"
                );
                continue;
            }
            Err(error) => {
                tracing::warn!(%error, identity, "looking up a contracted creator's YouTube channel failed");
                summary.failures += 1;
                continue;
            }
        };
        sqlx::query!(
            "insert into youtube_channels (channel_id, title) values ($1, $2)
             on conflict (channel_id) do nothing",
            channel.channel_id,
            channel.title
        )
        .execute(db)
        .await?;
        keep_channel(db, &channel).await?;
        channels.push(channel.channel_id);
    }
    Ok(channels)
}

async fn keep_channel(db: &PgPool, channel: &VideoChannel) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update youtube_channels set title = $2, handle = $3, subscribers = $4,
                uploads_playlist = $5
         where channel_id = $1",
        channel.channel_id,
        channel.title,
        channel.handle,
        channel.subscribers.map(stored),
        channel.uploads_playlist
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn keep_video(db: &PgPool, video: &Video) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into youtube_videos (video_id, channel_id, title, published_at, views, language)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (video_id) do update set
             title = excluded.title, views = excluded.views,
             language = excluded.language, refreshed_at = now()",
        video.video_id,
        video.channel_id,
        video.title,
        video.published_at,
        stored(video.views),
        video.language
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn keep_upload(db: &PgPool, video: &Video) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into youtube_uploads (video_id, channel_id, title, description, published_at)
         values ($1, $2, $3, $4, $5)
         on conflict (video_id) do update set
             title = excluded.title, description = excluded.description, kept_at = now()",
        video.video_id,
        video.channel_id,
        video.title,
        video.description,
        video.published_at
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Refreshes up to [`MAX_IDS_PER_ASK`] channels and their latest uploads.
/// A channel whose uploads were read keeps only the videos among them; the
/// uploads of a `contracted` channel are kept as well.
async fn refresh_chunk(
    db: &PgPool,
    directory: &dyn VideoDirectory,
    chunk: &[String],
    contracted: &[String],
    summary: &mut ScanSummary,
) -> Result<(), ScanningError> {
    let channels = directory.channels(chunk).await?;
    let mut read = Vec::new();
    let mut uploads = HashSet::new();
    for channel in &channels {
        keep_channel(db, channel).await?;
        let Some(playlist) = &channel.uploads_playlist else {
            continue;
        };
        match directory.latest_uploads(playlist, LATEST_UPLOADS).await {
            Ok(latest) => {
                read.push(channel.channel_id.clone());
                uploads.extend(latest);
            }
            Err(error) => {
                tracing::warn!(%error, channel = channel.channel_id, "reading a YouTube channel's uploads failed");
                summary.failures += 1;
            }
        }
    }
    let uploads: Vec<String> = uploads.into_iter().collect();
    let mut seen = Vec::new();
    for videos in uploads.chunks(MAX_IDS_PER_ASK) {
        for video in directory.videos(videos).await? {
            keep_video(db, &video).await?;
            if contracted.contains(&video.channel_id) {
                keep_upload(db, &video).await?;
            }
            seen.push(video.video_id);
            summary.videos += 1;
        }
    }
    sqlx::query!(
        "delete from youtube_videos
         where channel_id = any($1) and not (video_id = any($2))",
        &read,
        &seen
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Refreshes the `contracted` channels and those found lately, contracted
/// first and then those refreshed longest ago, and the views of their
/// latest uploads.
async fn refresh_channels(
    db: &PgPool,
    directory: &dyn VideoDirectory,
    contracted: &[String],
    summary: &mut ScanSummary,
) -> Result<(), ScanningError> {
    let limit = i64::try_from(CHANNELS_PER_SCAN + 1).expect("a small limit");
    let mut due = sqlx::query_scalar!(
        "select channel_id from youtube_channels
         where (last_found_at > now() - make_interval(days => $1) or channel_id = any($4))
           and (refreshed_at is null or refreshed_at < now() - make_interval(hours => $2))
         order by channel_id = any($4) desc, refreshed_at nulls first, channel_id
         limit $3",
        FOUND_DAYS,
        REFRESH_HOURS,
        limit,
        contracted
    )
    .fetch_all(db)
    .await?;
    if due.len() > CHANNELS_PER_SCAN {
        due.truncate(CHANNELS_PER_SCAN);
        summary.cut_short = true;
    }
    for chunk in due.chunks(MAX_IDS_PER_ASK) {
        if let Err(error) = refresh_chunk(db, directory, chunk, contracted, summary).await {
            let ScanningError::Directory(error) = error else {
                return Err(error);
            };
            tracing::warn!(%error, "refreshing YouTube channels failed; they are refreshed again in the next scan");
            summary.failures += 1;
        }
        // A channel YouTube no longer has, or failed to describe, counts as
        // refreshed too, so it does not hold back the others.
        sqlx::query!(
            "update youtube_channels set refreshed_at = now() where channel_id = any($1)",
            chunk
        )
        .execute(db)
        .await?;
        summary.refreshed += chunk.len();
    }
    Ok(())
}

/// Runs one scan: searches every group's terms, then refreshes the
/// channels found and those of creators under contract. Without terms it
/// does nothing and records no scan, since uploads are checked by them.
///
/// # Errors
///
/// Fails when the directory or the database does; what the scan kept
/// before stays.
///
/// # Panics
///
/// Never: scan ids are positive.
pub async fn scan(
    db: &PgPool,
    directory: &dyn VideoDirectory,
) -> Result<ScanSummary, ScanningError> {
    let terms = terms(db).await?;
    let mut summary = ScanSummary {
        terms: 0,
        found: 0,
        refreshed: 0,
        videos: 0,
        cut_short: false,
        failures: 0,
    };
    if terms.is_empty() {
        return Ok(summary);
    }
    let scan_id = sqlx::query_scalar!("insert into youtube_scans default values returning id")
        .fetch_one(db)
        .await?;
    search_terms(db, directory, scan_id, &terms, &mut summary).await?;
    let contracted = contracted_channels(db, directory, &mut summary).await?;
    refresh_channels(db, directory, &contracted, &mut summary).await?;
    sqlx::query!(
        "update youtube_scans set finished_at = now() where id = $1",
        scan_id
    )
    .execute(db)
    .await?;
    Ok(summary)
}

/// How long until the next scan is due: a [`SCAN_PERIOD`] after the last
/// one started, so restarting the server does not spend the day's searches
/// again.
async fn until_due(db: &PgPool) -> Result<Duration, sqlx::Error> {
    let seconds = sqlx::query_scalar!(
        r#"select extract(epoch from max(started_at) + make_interval(secs => $1) - now())::float8
               as "seconds"
           from youtube_scans"#,
        SCAN_PERIOD.as_secs_f64()
    )
    .fetch_one(db)
    .await?;
    Ok(seconds.map_or(Duration::ZERO, |seconds| {
        // Negative when a scan is overdue.
        Duration::try_from_secs_f64(seconds).unwrap_or(Duration::ZERO)
    }))
}

/// Runs a scan every [`SCAN_PERIOD`], for as long as the server runs.
pub async fn keep_scanning(db: PgPool, directory: Arc<dyn VideoDirectory>) {
    match until_due(&db).await {
        Ok(wait) => tokio::time::sleep(wait).await,
        Err(error) => tracing::warn!(%error, "the last YouTube scan could not be read"),
    }
    let mut ticks = tokio::time::interval(SCAN_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match scan(&db, directory.as_ref()).await {
            Ok(summary) => tracing::info!(
                terms = summary.terms,
                found = summary.found,
                refreshed = summary.refreshed,
                videos = summary.videos,
                cut_short = summary.cut_short,
                failures = summary.failures,
                "YouTube scan done"
            ),
            Err(error) => tracing::warn!(%error, "YouTube scan failed"),
        }
    }
}
