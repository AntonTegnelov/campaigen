//! Campaigns: time-bound pushes under a brand, whose dates may not be known
//! yet.

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::Date;
use ts_rs::TS;
use uuid::Uuid;

use super::days::{Days, PlanDate, days_column, last_day, stored_days};
use super::{PlanningError, in_use_or_database, violates};
use crate::text::{Name, Note};

/// How much is known about when a campaign runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Timing {
    /// The first day is set; the length may still be open.
    Dated {
        #[ts(as = "String")]
        starts_on: PlanDate,
        duration_days: Option<Days>,
    },
    /// Only the length is known, so the plan is laid out by campaign day.
    DurationOnly { duration_days: Days },
    /// Neither the date nor the length is known.
    Undated,
}

impl Timing {
    fn from_columns(starts_on: Option<Date>, duration_days: Option<i32>) -> Self {
        let duration_days = duration_days.map(stored_days);
        match (starts_on, duration_days) {
            (Some(starts_on), duration_days) => Self::Dated {
                starts_on: PlanDate::stored(starts_on),
                duration_days,
            },
            (None, Some(duration_days)) => Self::DurationOnly { duration_days },
            (None, None) => Self::Undated,
        }
    }

    /// The campaign's first day, when it is set.
    #[must_use]
    pub fn starts_on(self) -> Option<PlanDate> {
        match self {
            Self::Dated { starts_on, .. } => Some(starts_on),
            Self::DurationOnly { .. } | Self::Undated => None,
        }
    }

    /// The campaign's length, when it is known.
    #[must_use]
    pub fn duration_days(self) -> Option<Days> {
        match self {
            Self::Dated { duration_days, .. } => duration_days,
            Self::DurationOnly { duration_days } => Some(duration_days),
            Self::Undated => None,
        }
    }

    /// The campaign's last day, when both its first day and its length are
    /// known.
    #[must_use]
    pub fn ends_on(self) -> Option<Date> {
        match self {
            Self::Dated {
                starts_on,
                duration_days: Some(duration_days),
            } => Some(last_day(starts_on.date(), duration_days)),
            Self::Dated { .. } | Self::DurationOnly { .. } | Self::Undated => None,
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
    /// Whether the timeline keeps it where it is.
    pub pinned: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CampaignInput {
    pub brand_id: Uuid,
    #[ts(as = "String")]
    pub name: Name,
    #[ts(as = "String")]
    pub goal: Note,
    pub timing: Timing,
}

struct CampaignRow {
    id: Uuid,
    brand_id: Uuid,
    name: String,
    goal: String,
    starts_on: Option<Date>,
    duration_days: Option<i32>,
    pinned: bool,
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
            ends_on: timing.ends_on(),
            pinned: row.pinned,
        }
    }
}

/// The organisation's campaigns: dated ones first in date order, then the
/// rest by name.
pub async fn list(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
) -> Result<Vec<Campaign>, sqlx::Error> {
    let rows = sqlx::query_as!(
        CampaignRow,
        "select id, brand_id, name, goal, starts_on, duration_days, pinned from campaigns
         where organisation_id = $1
         order by starts_on nulls last, name",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Campaign::from).collect())
}

/// A brand's campaigns: dated ones by date, then duration-only ones in
/// their lane order, then the rest by name.
pub(super) async fn list_for_brand(
    db: &PgPool,
    organisation_id: Uuid,
    brand_id: Uuid,
) -> Result<Vec<Campaign>, sqlx::Error> {
    let rows = sqlx::query_as!(
        CampaignRow,
        "select id, brand_id, name, goal, starts_on, duration_days, pinned from campaigns
         where organisation_id = $1 and brand_id = $2
         order by starts_on nulls last, lane_position nulls last, name",
        organisation_id,
        brand_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Campaign::from).collect())
}

pub async fn get(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Campaign, PlanningError> {
    let row = sqlx::query_as!(
        CampaignRow,
        "select id, brand_id, name, goal, starts_on, duration_days, pinned from campaigns
         where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)?;
    Ok(row.into())
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &CampaignInput,
) -> Result<Campaign, PlanningError> {
    let row = sqlx::query_as!(
        CampaignRow,
        "insert into campaigns (organisation_id, brand_id, name, goal, starts_on, duration_days)
         values ($1, $2, $3, $4, $5, $6)
         returning id, brand_id, name, goal, starts_on, duration_days, pinned",
        organisation_id,
        input.brand_id,
        input.name.as_str(),
        input.goal.as_str(),
        input.timing.starts_on().map(PlanDate::date),
        input.timing.duration_days().map(days_column)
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
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, id).await?;
    let starts_on = input.timing.starts_on().map(PlanDate::date);
    keep_fixed_dates(&mut tx, organisation_id, id, starts_on).await?;
    // A campaign that changes brand or gets a date leaves its lane, so it
    // re-enters a lane after the campaigns placed there.
    let row = sqlx::query_as!(
        CampaignRow,
        "update campaigns
         set brand_id = $3, name = $4, goal = $5, starts_on = $6, duration_days = $7,
             lane_position = case when brand_id <> $3 or $6::date is not null then null
                                  else lane_position end
         where organisation_id = $1 and id = $2
         returning id, brand_id, name, goal, starts_on, duration_days, pinned",
        organisation_id,
        id,
        input.brand_id,
        input.name.as_str(),
        input.goal.as_str(),
        starts_on,
        input.timing.duration_days().map(days_column)
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(unknown_brand_or_database)?;
    tx.commit().await?;
    Ok(row.into())
}

/// Locks a campaign row for a change, and returns its brand and whether it
/// is pinned. Changes that touch a campaign and its tasks lock the campaign
/// first.
pub(super) async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    organisation_id: Uuid,
    id: Uuid,
) -> Result<LockedCampaign, PlanningError> {
    sqlx::query_as!(
        LockedCampaign,
        "select brand_id, pinned from campaigns
         where organisation_id = $1 and id = $2
         for update",
        organisation_id,
        id
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(PlanningError::NotFound)
}

pub(super) struct LockedCampaign {
    pub brand_id: Uuid,
    pub pinned: bool,
}

/// Before a campaign's first day changes to `new_start`, makes each of its
/// pinned tasks and releases, and those already published, that is due on a
/// campaign day due on the date that day fell on, so the move leaves them
/// where they are.
pub(super) async fn keep_fixed_dates(
    tx: &mut Transaction<'_, Postgres>,
    organisation_id: Uuid,
    id: Uuid,
    new_start: Option<Date>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update tasks t set due_on = c.starts_on + (t.due_day - 1), due_day = null
         from campaigns c
         where c.organisation_id = $1 and c.id = $2 and t.campaign_id = c.id
           and t.pinned and t.due_day is not null
           and c.starts_on is not null and c.starts_on is distinct from $3",
        organisation_id,
        id,
        new_start
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "update releases r set due_on = c.starts_on + (r.due_day - 1), due_day = null
         from campaigns c
         where c.organisation_id = $1 and c.id = $2 and r.campaign_id = c.id
           and (r.pinned or r.link is not null) and r.due_day is not null
           and c.starts_on is not null and c.starts_on is distinct from $3",
        organisation_id,
        id,
        new_start
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), PlanningError> {
    let deleted = sqlx::query!(
        "delete from campaigns where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await
    .map_err(in_use_or_database)?;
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

    fn days(count: u16) -> Days {
        Days::new(count).unwrap()
    }

    fn march_first() -> PlanDate {
        PlanDate::new(date!(2027 - 03 - 01)).unwrap()
    }

    #[test]
    fn a_dated_campaign_with_a_length_ends_on_its_last_day() {
        let timing = Timing::Dated {
            starts_on: march_first(),
            duration_days: Some(days(28)),
        };

        assert_eq!(timing.ends_on(), Some(date!(2027 - 03 - 28)));
    }

    #[test]
    fn a_campaign_without_both_date_and_length_has_no_end() {
        let open_ended = Timing::Dated {
            starts_on: march_first(),
            duration_days: None,
        };
        let duration_only = Timing::DurationOnly {
            duration_days: days(28),
        };

        assert_eq!(open_ended.ends_on(), None);
        assert_eq!(duration_only.ends_on(), None);
        assert_eq!(Timing::Undated.ends_on(), None);
    }

    #[test]
    fn timing_round_trips_through_its_columns() {
        for timing in [
            Timing::Dated {
                starts_on: march_first(),
                duration_days: Some(days(28)),
            },
            Timing::Dated {
                starts_on: march_first(),
                duration_days: None,
            },
            Timing::DurationOnly {
                duration_days: days(28),
            },
            Timing::Undated,
        ] {
            let columns = (
                timing.starts_on().map(PlanDate::date),
                timing.duration_days().map(days_column),
            );

            assert_eq!(Timing::from_columns(columns.0, columns.1), timing);
        }
    }
}
