//! Phases: the time axis inside a campaign.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use time::Date;
use ts_rs::TS;
use uuid::Uuid;

use super::PlanningError;
use super::campaigns::Timing;
use super::days::{Days, days_column, last_day, stored_days};
use crate::text::Name;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Phase {
    pub id: Uuid,
    pub name: String,
    /// The campaign day the phase starts on, day 1 being the campaign's
    /// first day.
    pub start_day: Option<Days>,
    pub length_days: Option<Days>,
    /// The calendar date of `start_day`, when the campaign is dated.
    #[ts(type = "string | null")]
    pub starts_on: Option<Date>,
    /// The phase's last day, when it also has a length.
    #[ts(type = "string | null")]
    pub ends_on: Option<Date>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PhaseInput {
    #[ts(as = "String")]
    pub name: Name,
    pub start_day: Option<Days>,
    pub length_days: Option<Days>,
}

/// A campaign's phases in their new order: each of them exactly once.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PhaseOrder {
    pub phase_ids: Vec<Uuid>,
}

struct PhaseRow {
    id: Uuid,
    name: String,
    start_day: Option<i32>,
    length_days: Option<i32>,
}

impl PhaseRow {
    fn into_phase(self, timing: Timing) -> Phase {
        let start_day = self.start_day.map(stored_days);
        let length_days = self.length_days.map(stored_days);
        let starts_on = timing
            .starts_on()
            .zip(start_day)
            .map(|(campaign_start, day)| campaign_start.day(day));
        Phase {
            id: self.id,
            name: self.name,
            start_day,
            length_days,
            starts_on,
            ends_on: starts_on
                .zip(length_days)
                .map(|(first, length)| last_day(first, length)),
        }
    }
}

/// The phases of a campaign with the given timing, in their chosen order.
pub(super) async fn list(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    timing: Timing,
) -> Result<Vec<Phase>, sqlx::Error> {
    let rows = sqlx::query_as!(
        PhaseRow,
        "select id, name, start_day, length_days from phases
         where organisation_id = $1 and campaign_id = $2
         order by position",
        organisation_id,
        campaign_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|row| row.into_phase(timing)).collect())
}

/// Adds a phase after the campaign's existing ones.
pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    input: &PhaseInput,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
    lock_campaign(&mut tx, organisation_id, campaign_id).await?;
    sqlx::query!(
        "insert into phases
             (organisation_id, campaign_id, name, position, start_day, length_days)
         select $1, $2, $3, coalesce(max(position), 0) + 1, $4, $5
         from phases where campaign_id = $2",
        organisation_id,
        campaign_id,
        input.name.as_str(),
        input.start_day.map(days_column),
        input.length_days.map(days_column)
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Locks a campaign's row for the rest of the transaction, so changes to
/// the order of its phases happen one at a time.
async fn lock_campaign(
    tx: &mut Transaction<'_, Postgres>,
    organisation_id: Uuid,
    campaign_id: Uuid,
) -> Result<(), PlanningError> {
    sqlx::query_scalar!(
        "select id from campaigns where organisation_id = $1 and id = $2 for update",
        organisation_id,
        campaign_id
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    Ok(())
}

/// Updates a phase and returns the id of its campaign.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &PhaseInput,
) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "update phases set name = $3, start_day = $4, length_days = $5
         where organisation_id = $1 and id = $2
         returning campaign_id",
        organisation_id,
        id,
        input.name.as_str(),
        input.start_day.map(days_column),
        input.length_days.map(days_column)
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

/// Deletes a phase and returns the id of its campaign.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "delete from phases where organisation_id = $1 and id = $2 returning campaign_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

/// Puts a campaign's phases in the given order. The order must name every
/// phase of the campaign exactly once.
pub async fn reorder(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    order: &PhaseOrder,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
    lock_campaign(&mut tx, organisation_id, campaign_id).await?;
    let current = sqlx::query_scalar!(
        "select id from phases where organisation_id = $1 and campaign_id = $2",
        organisation_id,
        campaign_id
    )
    .fetch_all(&mut *tx)
    .await?;
    if !is_permutation(&current, &order.phase_ids) {
        return Err(PlanningError::NotEveryPhaseOnce);
    }
    sqlx::query!(
        "update phases set position = new_order.position::integer
         from unnest($3::uuid[]) with ordinality as new_order (id, position)
         where phases.organisation_id = $1 and phases.campaign_id = $2
           and phases.id = new_order.id",
        organisation_id,
        campaign_id,
        &order.phase_ids
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

fn is_permutation(current: &[Uuid], proposed: &[Uuid]) -> bool {
    let mut current = current.to_vec();
    let mut proposed = proposed.to_vec();
    current.sort_unstable();
    proposed.sort_unstable();
    current == proposed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_must_name_every_phase_exactly_once() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());

        assert!(is_permutation(&[a, b], &[b, a]));
        assert!(!is_permutation(&[a, b], &[a]));
        assert!(!is_permutation(&[a, b], &[a, a]));
        assert!(!is_permutation(&[a, b], &[a, b, Uuid::new_v4()]));
    }
}
