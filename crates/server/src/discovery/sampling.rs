//! Viewer sampling. Twitch's API tells who is live now and nothing about
//! the past, so every round records the live streams in the categories
//! groups look for, and then looks up the channels found that way wherever
//! they stream. The averages, peaks and hours a week of discovery are read
//! from these samples. Every round also looks up the creators under a
//! contract that is still to be delivered, so their streams are on record.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use sqlx::{PgConnection, PgPool};

use super::{Archive, DirectoryError, LiveStream, MAX_CHANNELS_PER_ASK, StreamDirectory};

/// How often a round runs. Hours streamed a week count a live sample as
/// this long.
pub const SAMPLING_PERIOD: Duration = Duration::from_mins(15);

/// The most pages read from one category in a round. Twitch lists the most
/// watched streams first, so this bounds how far down a busy category a
/// round reaches.
pub const PAGES_PER_CATEGORY: usize = 10;

/// The most category pages read in a round, over all categories.
pub const CATEGORY_PAGES_PER_ROUND: usize = 100;

/// The most asks about tracked channels in a round. With the category
/// pages, a round stays far inside Twitch's limit of 800 requests a minute.
pub const CHANNEL_ASKS_PER_ROUND: usize = 50;

/// How long a channel is followed after it was last found live in a
/// category some group looks for.
const TRACKED_DAYS: i32 = 28;

/// How long after a stream its past broadcast is looked for: Twitch keeps
/// them at least this long.
pub const VOD_DAYS: i32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundSummary {
    /// The categories read.
    pub categories: usize,
    /// The channels found live in them.
    pub found: usize,
    /// The tracked channels looked up by channel.
    pub checked: usize,
    /// How many of those were live.
    pub live: usize,
    /// The channels of creators under contract looked up by login.
    pub contracted: usize,
    /// How many of those were live.
    pub contracted_live: usize,
    /// The channels of creators under contract whose past broadcasts were
    /// read.
    pub vods_looked_up: usize,
    /// The channels whose past broadcasts could not be read; their streams
    /// are looked up again in the next round.
    pub vod_failures: usize,
    /// Whether a page limit stopped the round before it read everything.
    pub cut_short: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SamplingError {
    #[error(transparent)]
    Directory(#[from] DirectoryError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// A category to read, and how far down it to read.
struct Target {
    category_id: String,
    /// Streams with fewer viewers are below every group naming the
    /// category.
    min_viewers: u32,
    /// The languages to ask for; empty for any.
    languages: Vec<String>,
}

async fn targets(db: &PgPool) -> Result<Vec<Target>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select c.category_id,
                  min(coalesce(d.min_average_viewers, 0)) as "min_viewers!",
                  bool_and(cardinality(d.languages) > 0) as "every_group_names_languages!",
                  array_remove(array_agg(distinct l.language), null) as "languages!"
           from discovery_categories c
           join discovery_criteria d using (group_id)
           left join lateral unnest(d.languages) as l(language) on true
           group by c.category_id
           order by c.category_id"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Target {
            category_id: row.category_id,
            min_viewers: u32::try_from(row.min_viewers)
                .expect("the table keeps viewer counts from being negative"),
            languages: if row.every_group_names_languages {
                row.languages
            } else {
                Vec::new()
            },
        })
        .collect())
}

fn viewers(stream: &LiveStream) -> i32 {
    i32::try_from(stream.viewers).unwrap_or(i32::MAX)
}

/// Records a stream found live in a category, and tracks its channel from
/// now on.
async fn record_found(
    db: &mut PgConnection,
    round_id: i64,
    stream: &LiveStream,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into tracked_channels (channel_id, login, display_name)
         values ($1, $2, $3)
         on conflict (channel_id) do update set
             login = excluded.login,
             display_name = excluded.display_name,
             last_found_at = now()",
        stream.channel_id,
        stream.login,
        stream.display_name
    )
    .execute(&mut *db)
    .await?;
    record_sample(db, round_id, stream).await
}

async fn record_sample(
    db: &mut PgConnection,
    round_id: i64,
    stream: &LiveStream,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into stream_samples (round_id, channel_id, viewers, language, category_id,
                                     category_name, title, stream_id, started_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         on conflict (channel_id, round_id) do nothing",
        round_id,
        stream.channel_id,
        viewers(stream),
        stream.language,
        stream.category_id,
        stream.category_name,
        stream.title,
        stream.stream_id,
        stream.started_at
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Reads the categories groups look for and records the streams in them
/// with at least the fewest viewers a group wants. Returns the channels
/// found. Each round starts one category further along, so a page budget
/// that runs out leaves a different category unread each time.
async fn sample_categories(
    db: &PgPool,
    directory: &dyn StreamDirectory,
    round_id: i64,
    targets: &[Target],
    summary: &mut RoundSummary,
) -> Result<HashSet<String>, SamplingError> {
    let mut found = HashSet::new();
    let mut pages_left = CATEGORY_PAGES_PER_ROUND;
    let start = usize::try_from(round_id).expect("round ids count up from 1") % targets.len();
    for target in targets[start..].iter().chain(&targets[..start]) {
        let mut after: Option<String> = None;
        let mut pages = 0;
        loop {
            if pages == PAGES_PER_CATEGORY || pages_left == 0 {
                summary.cut_short = true;
                break;
            }
            let page = directory
                .live_in_category(&target.category_id, &target.languages, after.as_deref())
                .await?;
            pages += 1;
            pages_left -= 1;
            let mut tx = db.begin().await?;
            for stream in &page.streams {
                if stream.viewers >= target.min_viewers && found.insert(stream.channel_id.clone()) {
                    record_found(&mut tx, round_id, stream).await?;
                }
            }
            tx.commit().await?;
            let below_every_group = page
                .streams
                .last()
                .is_none_or(|stream| stream.viewers < target.min_viewers);
            match page.next {
                Some(next) if !below_every_group => after = Some(next),
                _ => break,
            }
        }
        summary.categories += 1;
    }
    summary.found = found.len();
    Ok(found)
}

/// Looks for the tracked channels, longest unlooked-for first and as many
/// as the round allows. Which channels are looked for does not depend on
/// whether they are live, so the share of looks that find a channel live
/// is its share of time live. Channels found in this round's categories
/// are known to be live; the others are asked about, and those live are
/// recorded, whatever they stream.
async fn sample_tracked_channels(
    db: &PgPool,
    directory: &dyn StreamDirectory,
    round_id: i64,
    found: &HashSet<String>,
    summary: &mut RoundSummary,
) -> Result<(), SamplingError> {
    let limit =
        i64::try_from(CHANNEL_ASKS_PER_ROUND * MAX_CHANNELS_PER_ASK).expect("a small constant");
    let mut looked_for = sqlx::query_scalar!(
        "select channel_id from tracked_channels
         where last_found_at > now() - make_interval(days => $1)
         order by last_checked_at nulls first, channel_id
         limit $2",
        TRACKED_DAYS,
        limit + 1
    )
    .fetch_all(db)
    .await?;
    if looked_for.len() > CHANNEL_ASKS_PER_ROUND * MAX_CHANNELS_PER_ASK {
        looked_for.pop();
        summary.cut_short = true;
    }
    let (known_live, to_ask): (Vec<String>, Vec<String>) = looked_for
        .into_iter()
        .partition(|channel| found.contains(channel));
    count_looks(db, &known_live, &known_live).await?;
    summary.checked += known_live.len();
    summary.live += known_live.len();
    for ask in to_ask.chunks(MAX_CHANNELS_PER_ASK) {
        let live = directory.live_channels(ask).await?;
        let live_ids: Vec<String> = live
            .iter()
            .map(|stream| stream.channel_id.clone())
            .collect();
        let mut tx = db.begin().await?;
        count_looks(&mut *tx, ask, &live_ids).await?;
        for stream in &live {
            sqlx::query!(
                "update tracked_channels set login = $2, display_name = $3 where channel_id = $1",
                stream.channel_id,
                stream.login,
                stream.display_name
            )
            .execute(&mut *tx)
            .await?;
            record_sample(&mut tx, round_id, stream).await?;
        }
        tx.commit().await?;
        summary.checked += ask.len();
        summary.live += live.len();
    }
    Ok(())
}

/// The Twitch logins of the parties with a signed contract that has a
/// deliverable still pending. A handle is free text, and Twitch refuses a
/// whole ask over one malformed login, so only handles shaped like a login
/// are asked about.
async fn contracted_logins(db: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select distinct lower(i.handle) as "login!"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           where c.status = 'signed'
             and lower(i.handle) ~ '^[a-z0-9_]{1,25}$'
             and exists (select 1 from deliverables d
                         where d.contract_id = c.id and d.status = 'pending')
           order by 1"#
    )
    .fetch_all(db)
    .await
}

/// Looks up the channels of creators under contract by login, and records
/// those live whatever they stream. A channel not tracked yet is tracked
/// from now on, as if found in a category.
async fn sample_contracted_channels(
    db: &PgPool,
    directory: &dyn StreamDirectory,
    round_id: i64,
    logins: &[String],
    summary: &mut RoundSummary,
) -> Result<(), SamplingError> {
    for ask in logins.chunks(MAX_CHANNELS_PER_ASK) {
        let live = directory.live_logins(ask).await?;
        let mut tx = db.begin().await?;
        for stream in &live {
            sqlx::query!(
                "insert into tracked_channels (channel_id, login, display_name)
                 values ($1, $2, $3)
                 on conflict (channel_id) do update set
                     login = excluded.login,
                     display_name = excluded.display_name",
                stream.channel_id,
                stream.login,
                stream.display_name
            )
            .execute(&mut *tx)
            .await?;
            record_sample(&mut tx, round_id, stream).await?;
        }
        tx.commit().await?;
        summary.contracted += ask.len();
        summary.contracted_live += live.len();
    }
    Ok(())
}

/// Looks up the past broadcast of each stream of a creator under contract
/// since signing, so the streams and the evidence can link to it. Twitch
/// lists a stream's past broadcast while it is still live, so a live stream
/// is asked about every round until it is found; an ended one, one that
/// this round did not see, is asked about once, and is kept as having none
/// if it is not found.
async fn look_up_vods(
    db: &PgPool,
    directory: &dyn StreamDirectory,
    round_id: i64,
    summary: &mut RoundSummary,
) -> Result<(), sqlx::Error> {
    let unlinked = sqlx::query!(
        r#"select distinct s.channel_id, s.stream_id as "stream_id!",
                  exists (select 1 from stream_samples l
                          where l.round_id = $1 and l.stream_id = s.stream_id) as "live!"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           join tracked_channels t on t.login = lower(i.handle)
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           where c.status = 'signed' and s.stream_id is not null
             and r.started_at >= c.signed_at
             and r.started_at > now() - make_interval(days => $2)
             and not exists (select 1 from stream_vods v where v.stream_id = s.stream_id)
           order by s.channel_id, 2"#,
        round_id,
        VOD_DAYS
    )
    .fetch_all(db)
    .await?;
    let mut by_channel: Vec<(String, Vec<(String, bool)>)> = Vec::new();
    for row in unlinked {
        let stream = (row.stream_id, row.live);
        match by_channel.last_mut() {
            Some((channel, streams)) if *channel == row.channel_id => streams.push(stream),
            _ => by_channel.push((row.channel_id, vec![stream])),
        }
    }
    for (channel, streams) in by_channel {
        let archives = match directory.archives(&channel).await {
            Ok(archives) => archives,
            Err(error) => {
                tracing::warn!(%error, channel, "past broadcasts could not be read");
                summary.vod_failures += 1;
                continue;
            }
        };
        let mut tx = db.begin().await?;
        for (stream, live) in &streams {
            let archive: Option<&Archive> = archives
                .iter()
                .find(|archive| archive.stream_id.as_deref() == Some(stream.as_str()));
            if archive.is_none() && *live {
                continue;
            }
            sqlx::query!(
                "insert into stream_vods (stream_id, channel_id, video_id, url, created_at)
                 values ($1, $2, $3, $4, $5)
                 on conflict (stream_id) do nothing",
                stream,
                channel,
                archive.map(|archive| archive.video_id.as_str()),
                archive.map(|archive| archive.url.as_str()),
                archive.map(|archive| archive.created_at)
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        summary.vods_looked_up += 1;
    }
    Ok(())
}

/// Counts a look for each of `looked_for`, and a live round for each of
/// `live`.
async fn count_looks(
    db: impl sqlx::PgExecutor<'_>,
    looked_for: &[String],
    live: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update tracked_channels
         set checked_rounds = checked_rounds + 1,
             live_rounds = live_rounds + (channel_id = any($2))::integer,
             last_checked_at = now()
         where channel_id = any($1)",
        looked_for,
        live
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Runs one sampling round.
///
/// # Errors
///
/// Fails when the directory or the database does; what the round recorded
/// before stays, and its channels count as checked only where they were.
pub async fn sample_round(
    db: &PgPool,
    directory: &dyn StreamDirectory,
) -> Result<RoundSummary, SamplingError> {
    let targets = targets(db).await?;
    let contracted = contracted_logins(db).await?;
    let mut summary = RoundSummary {
        categories: 0,
        found: 0,
        checked: 0,
        live: 0,
        contracted: 0,
        contracted_live: 0,
        vods_looked_up: 0,
        vod_failures: 0,
        cut_short: false,
    };
    if targets.is_empty() && contracted.is_empty() {
        return Ok(summary);
    }
    let round_id = sqlx::query_scalar!("insert into sampling_rounds default values returning id")
        .fetch_one(db)
        .await?;
    if !targets.is_empty() {
        let found = sample_categories(db, directory, round_id, &targets, &mut summary).await?;
        sample_tracked_channels(db, directory, round_id, &found, &mut summary).await?;
    }
    sample_contracted_channels(db, directory, round_id, &contracted, &mut summary).await?;
    look_up_vods(db, directory, round_id, &mut summary).await?;
    sqlx::query!(
        "update sampling_rounds set finished_at = now() where id = $1",
        round_id
    )
    .execute(db)
    .await?;
    Ok(summary)
}

/// Runs a sampling round every [`SAMPLING_PERIOD`], for as long as the
/// server runs.
pub async fn keep_sampling(db: PgPool, directory: Arc<dyn StreamDirectory>) {
    let mut ticks = tokio::time::interval(SAMPLING_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match sample_round(&db, directory.as_ref()).await {
            Ok(summary) => tracing::info!(
                categories = summary.categories,
                found = summary.found,
                checked = summary.checked,
                live = summary.live,
                contracted = summary.contracted,
                contracted_live = summary.contracted_live,
                vods_looked_up = summary.vods_looked_up,
                vod_failures = summary.vod_failures,
                cut_short = summary.cut_short,
                "sampling round done"
            ),
            Err(error) => tracing::warn!(%error, "sampling round failed"),
        }
    }
}
