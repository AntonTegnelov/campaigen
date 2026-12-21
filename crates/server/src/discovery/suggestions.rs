//! The channels sampling found for a group, ranked by how well they fit it,
//! and turning one into a contact.

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::{DiscoveryError, HOURS_PER_WEEK};
use crate::contacts::{
    self, Channel, ContactsError, IdentityInput, PartyInput, PartyKind, PipelineStage,
};
use crate::text::{Name, Note};

/// The most channels a group is shown.
pub const MAX_SUGGESTIONS: usize = 100;

/// The channels sampling found for a group, best fit first.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct Suggestions {
    /// When sampling began, so the numbers can be judged; none before the
    /// first round.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub sampling_since: Option<OffsetDateTime>,
    /// The rounds sampled so far, one every quarter of an hour.
    pub rounds: u32,
    /// At most [`MAX_SUGGESTIONS`].
    pub channels: Vec<Suggestion>,
}

/// A channel sampling found streaming in one of a group's categories and
/// languages, with what sampling saw of it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct Suggestion {
    /// Twitch's id for the channel.
    pub channel_id: String,
    pub login: String,
    pub display_name: String,
    /// The average viewers over the rounds it was seen live.
    pub average_viewers: u32,
    pub peak_viewers: u32,
    /// The share of the rounds it was looked at in which it was live, as
    /// hours of a week.
    pub hours_per_week: f64,
    /// The share of its live rounds spent in the group's categories, from 0
    /// to 1.
    pub category_share: f64,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub last_seen: OffsetDateTime,
    /// The contact the channel's Twitch login belongs to, when it is one.
    pub contact: Option<SuggestedContact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct SuggestedContact {
    pub party_id: Uuid,
    pub pipeline_stage: Option<PipelineStage>,
}

/// What a group asks of a channel's numbers.
struct Wanted {
    min_average_viewers: Option<u32>,
    max_average_viewers: Option<u32>,
    min_hours_per_week: Option<u32>,
}

/// How far an average lies outside the wanted range, relative to the
/// bound it misses: 0 inside it, 1 for twice the most or none at all
/// against a fewest.
fn misfit(average: u32, wanted: &Wanted) -> f64 {
    let average = f64::from(average);
    if let Some(min) = wanted.min_average_viewers.map(f64::from)
        && average < min
    {
        return (min - average) / min;
    }
    if let Some(max) = wanted.max_average_viewers.map(f64::from)
        && average > max
    {
        // A most of 0 viewers is measured as if it were 1.
        return (average - max) / max.max(1.0);
    }
    0.0
}

/// The channels that stream enough hours, best fit first: closest to the
/// viewer range, then most hours, then most viewers.
fn ranked(channels: Vec<Suggestion>, wanted: &Wanted) -> Vec<Suggestion> {
    let mut kept: Vec<(f64, Suggestion)> = channels
        .into_iter()
        .filter(|channel| {
            wanted
                .min_hours_per_week
                .is_none_or(|hours| channel.hours_per_week >= f64::from(hours))
        })
        .map(|channel| (misfit(channel.average_viewers, wanted), channel))
        .collect();
    kept.sort_by(|(a_misfit, a), (b_misfit, b)| {
        a_misfit
            .total_cmp(b_misfit)
            .then(b.hours_per_week.total_cmp(&a.hours_per_week))
            .then(b.average_viewers.cmp(&a.average_viewers))
            .then_with(|| a.login.cmp(&b.login))
    });
    kept.into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, channel)| channel)
        .collect()
}

/// The channels sampling found for a group, best fit first. A group
/// without criteria has none.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group.
///
/// # Panics
///
/// Never: the tables keep counts from being negative.
pub async fn suggestions(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
) -> Result<Suggestions, DiscoveryError> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let group = sqlx::query!(
        "select d.min_average_viewers, d.max_average_viewers, d.min_hours_per_week
         from campaign_groups g left join discovery_criteria d on d.group_id = g.id
         where g.organisation_id = $1 and g.id = $2",
        organisation_id,
        group_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DiscoveryError::NotFound)?;
    let sampling = sqlx::query!(
        r#"select min(started_at) as since, count(*) as "rounds!" from sampling_rounds"#
    )
    .fetch_one(&mut *tx)
    .await?;
    // A channel is found for the group by the rounds it streamed in one of
    // the group's categories, in one of its languages; its numbers count
    // every round it was seen live, whatever it streamed. A channel not yet
    // looked at in a round has no hours to judge and is left out.
    let rows = sqlx::query!(
        r#"with wanted as (
               select c.category_id, d.languages
               from discovery_categories c join discovery_criteria d on d.group_id = c.group_id
               where c.group_id = $2
           ),
           found as (
               select distinct s.channel_id from stream_samples s
               join wanted w on w.category_id = s.category_id
               where cardinality(w.languages) = 0 or s.language = any(w.languages)
           )
           select t.channel_id, t.login, t.display_name, t.checked_rounds, t.live_rounds,
                  avg(s.viewers)::float8 as "average_viewers!",
                  max(s.viewers) as "peak_viewers!",
                  count(*) filter (where s.category_id in (select category_id from wanted))
                      as "in_categories!",
                  count(*) as "samples!",
                  max(r.started_at) as "last_seen!",
                  p.id as "party_id?", p.pipeline_stage
           from found f
           join tracked_channels t on t.channel_id = f.channel_id
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           left join party_identities i
               on i.organisation_id = $1 and i.channel = 'twitch' and lower(i.handle) = lower(t.login)
           left join parties p on p.id = i.party_id
           where t.checked_rounds > 0
             and not exists (select 1 from discovery_dismissals x
                             where x.group_id = $2 and x.channel_id = t.channel_id)
           group by t.channel_id, p.id"#,
        organisation_id,
        group_id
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
                reason = "an average of non-negative i32 values fits a u32"
            )]
            let average_viewers = row.average_viewers.round() as u32;
            #[expect(
                clippy::cast_precision_loss,
                reason = "sample counts stay far below 2^52"
            )]
            let category_share = row.in_categories as f64 / row.samples as f64;
            Suggestion {
                channel_id: row.channel_id,
                login: row.login,
                display_name: row.display_name,
                average_viewers,
                peak_viewers: count(row.peak_viewers),
                hours_per_week: f64::from(row.live_rounds) / f64::from(row.checked_rounds)
                    * f64::from(HOURS_PER_WEEK),
                category_share,
                last_seen: row.last_seen,
                contact: row.party_id.map(|party_id| SuggestedContact {
                    party_id,
                    pipeline_stage: row.pipeline_stage.as_deref().map(PipelineStage::stored),
                }),
            }
        })
        .collect();
    let stored = |value: Option<i32>| value.map(count);
    let wanted = Wanted {
        min_average_viewers: stored(group.min_average_viewers),
        max_average_viewers: stored(group.max_average_viewers),
        min_hours_per_week: stored(group.min_hours_per_week),
    };
    Ok(Suggestions {
        sampling_since: sampling.since,
        rounds: u32::try_from(sampling.rounds).expect("fewer rounds than u32 holds"),
        channels: ranked(channels, &wanted),
    })
}

/// Leaves a channel out of a group's suggestions from now on.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group or
/// sampling has no such channel.
pub async fn dismiss(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
    channel_id: &str,
) -> Result<(), DiscoveryError> {
    let kept = sqlx::query!(
        "insert into discovery_dismissals (group_id, organisation_id, channel_id)
         select g.id, g.organisation_id, t.channel_id
         from campaign_groups g, tracked_channels t
         where g.organisation_id = $1 and g.id = $2 and t.channel_id = $3
         on conflict (group_id, channel_id) do nothing",
        organisation_id,
        group_id,
        channel_id
    )
    .execute(db)
    .await?;
    if kept.rows_affected() == 0 {
        let dismissed = sqlx::query_scalar!(
            r#"select exists (select 1 from discovery_dismissals d
                              join campaign_groups g on g.id = d.group_id
                              where g.organisation_id = $1 and d.group_id = $2
                                and d.channel_id = $3) as "dismissed!""#,
            organisation_id,
            group_id,
            channel_id
        )
        .fetch_one(db)
        .await?;
        if !dismissed {
            return Err(DiscoveryError::NotFound);
        }
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum LeadError {
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    #[error(transparent)]
    Contacts(#[from] ContactsError),
}

/// Makes a channel sampled for a group a contact at stage lead, named after the
/// channel and reached at its Twitch login, and returns the contact's id.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group or
/// sampling has no such channel,
/// [`DiscoveryError::Invalid`] when Twitch's name for it cannot be a
/// contact's, and [`ContactsError::IdentityTaken`] when the login is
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
        "select t.login, t.display_name from tracked_channels t, campaign_groups g
         where g.organisation_id = $1 and g.id = $2 and t.channel_id = $3",
        organisation_id,
        group_id,
        channel_id
    )
    .fetch_optional(db)
    .await
    .map_err(DiscoveryError::from)?
    .ok_or(DiscoveryError::NotFound)?;
    let invalid = |_| {
        DiscoveryError::Invalid("Twitch's name for the channel cannot be a contact's.".to_owned())
    };
    let input = PartyInput {
        kind: PartyKind::Person,
        name: Name::parse(&channel.display_name).map_err(invalid)?,
        notes: Note::parse("").expect("an empty note is a note"),
        pipeline_stage: Some(PipelineStage::Lead),
        identities: vec![IdentityInput {
            channel: Channel::Twitch,
            handle: Name::parse(&channel.login).map_err(invalid)?,
        }],
    };
    Ok(contacts::create(db, organisation_id, &input).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(min: Option<u32>, max: Option<u32>) -> Wanted {
        Wanted {
            min_average_viewers: min,
            max_average_viewers: max,
            min_hours_per_week: None,
        }
    }

    #[test]
    fn an_average_inside_the_range_fits_exactly() {
        assert_eq!(misfit(50, &wanted(Some(10), Some(100))), 0.0);
        assert_eq!(misfit(50, &wanted(None, None)), 0.0);
    }

    #[test]
    fn an_average_outside_the_range_misfits_by_how_far_relative_to_the_bound() {
        assert_eq!(misfit(5, &wanted(Some(10), Some(100))), 0.5);
        assert_eq!(misfit(150, &wanted(Some(10), Some(100))), 0.5);
        assert!(misfit(300, &wanted(None, Some(100))) > misfit(150, &wanted(None, Some(100))));
    }
}
