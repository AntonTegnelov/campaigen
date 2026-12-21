//! The YouTube channels a group's search terms found, ranked by how well
//! the views of their latest videos fit it, and turning one into a
//! contact.

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::DiscoveryError;
use super::scanning::FOUND_DAYS;
use super::suggestions::{LeadError, MAX_SUGGESTIONS, SuggestedContact, misfit};
use crate::contacts::{self, Channel, IdentityInput, PartyInput, PartyKind, PipelineStage};
use crate::text::{Name, Note};

/// The YouTube channels found for a group, best fit first.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct YouTubeSuggestions {
    /// When scanning began; none before the first scan.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub scanning_since: Option<OffsetDateTime>,
    /// The scans so far, one a day.
    pub scans: u32,
    /// At most [`MAX_SUGGESTIONS`].
    pub channels: Vec<YouTubeSuggestion>,
}

/// A channel one of a group's search terms found, with the views of its
/// latest videos.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct YouTubeSuggestion {
    /// YouTube's id for the channel.
    pub channel_id: String,
    pub title: String,
    /// Such as "@aeriaplays"; none when the channel has no handle.
    pub handle: Option<String>,
    /// None when the channel hides the count.
    #[ts(type = "number | null")]
    pub subscribers: Option<u64>,
    /// The average views of its latest videos.
    #[ts(type = "number")]
    pub average_views: u64,
    /// How many latest videos the average is over.
    pub videos: u32,
    /// The latest videos over the weeks since the oldest of them was
    /// published, counting at least one week.
    pub videos_per_week: f64,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub last_upload: OffsetDateTime,
    /// The contact the channel's handle or id belongs to, when it is one.
    pub contact: Option<SuggestedContact>,
}

/// The channels with known views, best fit first: closest to the views
/// range, then most videos a week, then most views.
fn ranked(
    channels: Vec<YouTubeSuggestion>,
    min: Option<u32>,
    max: Option<u32>,
) -> Vec<YouTubeSuggestion> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "view counts stay far below 2^52"
    )]
    let mut kept: Vec<(f64, YouTubeSuggestion)> = channels
        .into_iter()
        .map(|channel| (misfit(channel.average_views as f64, min, max), channel))
        .collect();
    kept.sort_by(|(a_misfit, a), (b_misfit, b)| {
        a_misfit
            .total_cmp(b_misfit)
            .then(b.videos_per_week.total_cmp(&a.videos_per_week))
            .then(b.average_views.cmp(&a.average_views))
            .then_with(|| a.channel_id.cmp(&b.channel_id))
    });
    kept.into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, channel)| channel)
        .collect()
}

/// The YouTube channels found for a group, best fit first. A group without
/// search terms has none.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group.
///
/// # Panics
///
/// Never: the tables keep counts from being negative.
pub async fn youtube_suggestions(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
) -> Result<YouTubeSuggestions, DiscoveryError> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let group = sqlx::query!(
        "select d.min_average_views, d.max_average_views
         from campaign_groups g left join discovery_criteria d on d.group_id = g.id
         where g.organisation_id = $1 and g.id = $2",
        organisation_id,
        group_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DiscoveryError::NotFound)?;
    let scanning =
        sqlx::query!(r#"select min(started_at) as since, count(*) as "scans!" from youtube_scans"#)
            .fetch_one(&mut *tx)
            .await?;
    // A channel is found for the group by one of its terms, within the days
    // a scan keeps refreshing it, so its numbers are current. When the group
    // names languages, a channel qualifies when one of its latest videos
    // is in one of them, or none of them states a language. A channel
    // without known views yet is left out.
    let rows = sqlx::query!(
        r#"with wanted as (
               select lower(btrim(term)) as term
               from discovery_criteria d, unnest(d.youtube_terms) as term
               where d.group_id = $2
           )
           select c.channel_id, c.title, c.handle, c.subscribers,
                  avg(v.views)::float8 as "average_views!",
                  count(*) as "videos!",
                  (count(*) / greatest(extract(epoch from now() - min(v.published_at)) / 604800, 1))::float8
                      as "videos_per_week!",
                  max(v.published_at) as "last_upload!",
                  contact.id as "party_id?", contact.pipeline_stage
           from discovery_criteria d
           join youtube_channels c on true
           join youtube_videos v on v.channel_id = c.channel_id
           left join lateral (
               select p.id, p.pipeline_stage
               from party_identities i join parties p on p.id = i.party_id
               where i.organisation_id = $1 and i.channel = 'youtube'
                 and (lower(i.handle) = lower(c.handle) or i.handle = c.channel_id)
               order by p.id limit 1
           ) contact on true
           where d.group_id = $2
             and c.channel_id in (select f.channel_id from youtube_finds f
                                  join wanted w on w.term = f.term
                                  where f.last_found_at > now() - make_interval(days => $3))
             and not exists (select 1 from youtube_dismissals x
                             where x.group_id = $2 and x.channel_id = c.channel_id)
           group by c.channel_id, d.languages, contact.id, contact.pipeline_stage
           having cardinality(d.languages) = 0
               or bool_and(v.language is null)
               or bool_or(lower(split_part(v.language, '-', 1)) = any(d.languages))"#,
        organisation_id,
        group_id,
        FOUND_DAYS
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let count = |stored: i32| u32::try_from(stored).expect("the tables keep counts not negative");
    let channels = rows
        .into_iter()
        .map(|row| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "an average of non-negative view counts fits a u64"
            )]
            let average_views = row.average_views.round() as u64;
            YouTubeSuggestion {
                channel_id: row.channel_id,
                title: row.title,
                handle: row.handle,
                subscribers: row.subscribers.map(|stored| {
                    u64::try_from(stored).expect("the table keeps counts not negative")
                }),
                average_views,
                videos: u32::try_from(row.videos).expect("a channel keeps a few videos"),
                videos_per_week: row.videos_per_week,
                last_upload: row.last_upload,
                contact: row.party_id.map(|party_id| SuggestedContact {
                    party_id,
                    pipeline_stage: row.pipeline_stage.as_deref().map(PipelineStage::stored),
                }),
            }
        })
        .collect();
    let bound = |value: Option<i32>| value.map(count);
    Ok(YouTubeSuggestions {
        scanning_since: scanning.since,
        scans: u32::try_from(scanning.scans).expect("fewer scans than u32 holds"),
        channels: ranked(
            channels,
            bound(group.min_average_views),
            bound(group.max_average_views),
        ),
    })
}

/// Leaves a YouTube channel out of a group's suggestions from now on.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group or
/// scanning has no such channel.
pub async fn dismiss(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
    channel_id: &str,
) -> Result<(), DiscoveryError> {
    let known = sqlx::query_scalar!(
        r#"select exists (select 1 from campaign_groups g, youtube_channels c
                          where g.organisation_id = $1 and g.id = $2
                            and c.channel_id = $3) as "known!""#,
        organisation_id,
        group_id,
        channel_id
    )
    .fetch_one(db)
    .await?;
    if !known {
        return Err(DiscoveryError::NotFound);
    }
    sqlx::query!(
        "insert into youtube_dismissals (group_id, organisation_id, channel_id)
         values ($2, $1, $3)
         on conflict (group_id, channel_id) do nothing",
        organisation_id,
        group_id,
        channel_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Makes a YouTube channel found for a group a contact at stage lead,
/// named after the channel and reached at its handle, or its id when it
/// has none, and returns the contact's id.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group or
/// scanning has no such channel, [`DiscoveryError::Invalid`] when YouTube's
/// name for it cannot be a contact's, and
/// [`crate::contacts::ContactsError::IdentityTaken`] when the handle is
/// already on a contact.
///
/// # Panics
///
/// Never: an empty note is a note.
pub async fn add_as_lead(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
    channel_id: &str,
) -> Result<Uuid, LeadError> {
    let channel = sqlx::query!(
        "select c.title, coalesce(c.handle, c.channel_id) as \"reached_at!\"
         from youtube_channels c, campaign_groups g
         where g.organisation_id = $1 and g.id = $2 and c.channel_id = $3",
        organisation_id,
        group_id,
        channel_id
    )
    .fetch_optional(db)
    .await
    .map_err(DiscoveryError::from)?
    .ok_or(DiscoveryError::NotFound)?;
    let invalid = |_| {
        DiscoveryError::Invalid("YouTube's name for the channel cannot be a contact's.".to_owned())
    };
    let input = PartyInput {
        kind: PartyKind::Person,
        name: Name::parse(&channel.title).map_err(invalid)?,
        notes: Note::parse("").expect("an empty note is a note"),
        pipeline_stage: Some(PipelineStage::Lead),
        identities: vec![IdentityInput {
            channel: Channel::Youtube,
            handle: Name::parse(&channel.reached_at).map_err(invalid)?,
        }],
    };
    Ok(contacts::create(db, organisation_id, &input).await?)
}
