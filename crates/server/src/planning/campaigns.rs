//! Campaigns: time-bound pushes under a brand, whose dates may not be known
//! yet.

use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::{Date, Duration};
use ts_rs::TS;
use uuid::Uuid;

use super::{PlanningError, violates};
use crate::name::Name;

/// How much is known about when a campaign runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Timing {
    /// The first day is set; the length may still be open.
    Dated {
        #[ts(type = "string")]
        starts_on: Date,
        duration_days: Option<NonZeroU16>,
    },
    /// Only the length is known, so the plan is laid out by campaign day.
    DurationOnly { duration_days: NonZeroU16 },
    /// Neither the date nor the length is known.
    Undated,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the campaign would end after the last supported date")]
pub struct TimingOutOfRange;

impl Timing {
    fn from_columns(starts_on: Option<Date>, duration_days: Option<i32>) -> Self {
        let duration_days = duration_days.map(|days| {
            u16::try_from(days)
                .ok()
                .and_then(NonZeroU16::new)
                .expect("the duration_days check constraint keeps it within 1..=65535")
        });
        match (starts_on, duration_days) {
            (Some(starts_on), duration_days) => Self::Dated {
                starts_on,
                duration_days,
            },
            (None, Some(duration_days)) => Self::DurationOnly { duration_days },
            (None, None) => Self::Undated,
        }
    }

    fn starts_on(self) -> Option<Date> {
        match self {
            Self::Dated { starts_on, .. } => Some(starts_on),
            Self::DurationOnly { .. } | Self::Undated => None,
        }
    }

    fn duration_days(self) -> Option<i32> {
        match self {
            Self::Dated { duration_days, .. } => duration_days.map(|days| i32::from(days.get())),
            Self::DurationOnly { duration_days } => Some(i32::from(duration_days.get())),
            Self::Undated => None,
        }
    }

    /// The campaign's last day, when both its first day and its length are
    /// known.
    pub fn ends_on(self) -> Result<Option<Date>, TimingOutOfRange> {
        match self {
            Self::Dated {
                starts_on,
                duration_days: Some(duration_days),
            } => starts_on
                .checked_add(Duration::days(i64::from(duration_days.get()) - 1))
                .map(Some)
                .ok_or(TimingOutOfRange),
            Self::Dated { .. } | Self::DurationOnly { .. } | Self::Undated => Ok(None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Campaign {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub name: String,
    pub goal: String,
    pub timing: Timing,
    /// The last day, derived from the timing when it is fully dated.
    #[ts(type = "string | null")]
    pub ends_on: Option<Date>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CampaignInput {
    pub brand_id: Uuid,
    #[ts(as = "String")]
    pub name: Name,
    pub goal: String,
    pub timing: Timing,
}

struct CampaignRow {
    id: Uuid,
    brand_id: Uuid,
    name: String,
    goal: String,
    starts_on: Option<Date>,
    duration_days: Option<i32>,
}

impl From<CampaignRow> for Campaign {
    fn from(row: CampaignRow) -> Self {
        let timing = Timing::from_columns(row.starts_on, row.duration_days);
        Self {
            id: row.id,
            brand_id: row.brand_id,
            name: row.name,
            goal: row.goal,
            timing,
            ends_on: timing
                .ends_on()
                .expect("timings are range-checked before they are stored"),
        }
    }
}

/// The organisation's campaigns: dated ones first in date order, then the
/// rest by name.
pub async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<Campaign>, sqlx::Error> {
    let rows = sqlx::query_as!(
        CampaignRow,
        "select id, brand_id, name, goal, starts_on, duration_days from campaigns
         where organisation_id = $1
         order by starts_on nulls last, name",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Campaign::from).collect())
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &CampaignInput,
) -> Result<Campaign, PlanningError> {
    input.timing.ends_on()?;
    let row = sqlx::query_as!(
        CampaignRow,
        "insert into campaigns (organisation_id, brand_id, name, goal, starts_on, duration_days)
         values ($1, $2, $3, $4, $5, $6)
         returning id, brand_id, name, goal, starts_on, duration_days",
        organisation_id,
        input.brand_id,
        input.name.as_str(),
        input.goal,
        input.timing.starts_on(),
        input.timing.duration_days()
    )
    .fetch_one(db)
    .await
    .map_err(unknown_brand_or_database)?;
    Ok(row.into())
}

/// Replaces every editable field of a campaign, including moving it to
/// another brand of the same organisation.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &CampaignInput,
) -> Result<Campaign, PlanningError> {
    input.timing.ends_on()?;
    let row = sqlx::query_as!(
        CampaignRow,
        "update campaigns
         set brand_id = $3, name = $4, goal = $5, starts_on = $6, duration_days = $7
         where organisation_id = $1 and id = $2
         returning id, brand_id, name, goal, starts_on, duration_days",
        organisation_id,
        id,
        input.brand_id,
        input.name.as_str(),
        input.goal,
        input.timing.starts_on(),
        input.timing.duration_days()
    )
    .fetch_optional(db)
    .await
    .map_err(unknown_brand_or_database)?
    .ok_or(PlanningError::NotFound)?;
    Ok(row.into())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), PlanningError> {
    let deleted = sqlx::query!(
        "delete from campaigns where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    Ok(())
}

/// The only foreign key a campaign write can break is the one to its brand,
/// so a violation means the brand is not in this organisation.
fn unknown_brand_or_database(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::ForeignKeyViolation) {
        PlanningError::NotFound
    } else {
        PlanningError::Database(error)
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn days(count: u16) -> NonZeroU16 {
        NonZeroU16::new(count).unwrap()
    }

    #[test]
    fn a_dated_campaign_with_a_length_ends_on_its_last_day() {
        let timing = Timing::Dated {
            starts_on: date!(2027 - 03 - 01),
            duration_days: Some(days(28)),
        };

        assert_eq!(timing.ends_on(), Ok(Some(date!(2027 - 03 - 28))));
    }

    #[test]
    fn a_campaign_without_both_date_and_length_has_no_end() {
        let open_ended = Timing::Dated {
            starts_on: date!(2027 - 03 - 01),
            duration_days: None,
        };

        assert_eq!(open_ended.ends_on(), Ok(None));
        assert_eq!(
            Timing::DurationOnly {
                duration_days: days(28)
            }
            .ends_on(),
            Ok(None)
        );
        assert_eq!(Timing::Undated.ends_on(), Ok(None));
    }

    #[test]
    fn a_campaign_ending_past_the_last_supported_date_is_out_of_range() {
        let timing = Timing::Dated {
            starts_on: date!(9999 - 12 - 01),
            duration_days: Some(days(60)),
        };

        assert_eq!(timing.ends_on(), Err(TimingOutOfRange));
    }

    #[test]
    fn timing_round_trips_through_its_columns() {
        for timing in [
            Timing::Dated {
                starts_on: date!(2027 - 03 - 01),
                duration_days: Some(days(28)),
            },
            Timing::Dated {
                starts_on: date!(2027 - 03 - 01),
                duration_days: None,
            },
            Timing::DurationOnly {
                duration_days: days(28),
            },
            Timing::Undated,
        ] {
            assert_eq!(
                Timing::from_columns(timing.starts_on(), timing.duration_days()),
                timing
            );
        }
    }
}
