//! A brand's timeline: its campaigns laid out by how much is known about
//! when they run, with their phases and tasks, and the moves a person makes
//! on it.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::Date;
use ts_rs::TS;
use uuid::Uuid;

use super::brands::Brand;
use super::campaigns::{self, Campaign, Timing};
use super::days::{Days, PlanDate, days_column};
use super::phases::{self, Phase};
use super::releases::{self, Release};
use super::tasks::{self, Attachment, Task};
use super::{PlanningError, is_permutation};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TimelineCampaign {
    pub campaign: Campaign,
    pub phases: Vec<Phase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct BrandTimeline {
    pub brand: Brand,
    /// Campaigns with a first day, by date: they sit on the calendar.
    pub dated: Vec<TimelineCampaign>,
    /// Campaigns with only a length, in their hand-chosen order.
    pub lane: Vec<TimelineCampaign>,
    /// Campaigns with neither, by name.
    pub undated: Vec<TimelineCampaign>,
    /// The tasks of the brand and of its campaigns, by due date.
    pub tasks: Vec<Task>,
    /// The releases of its campaigns, by when they are due.
    pub releases: Vec<Release>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CampaignStart {
    #[ts(as = "String")]
    pub starts_on: PlanDate,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct DueOn {
    #[ts(as = "String")]
    pub on: PlanDate,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct Pinned {
    pub pinned: bool,
}

/// The brand's duration-only campaigns in their new order: each of them
/// exactly once.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct LaneOrder {
    pub campaign_ids: Vec<Uuid>,
}

pub async fn brand_timeline(
    db: &PgPool,
    organisation_id: Uuid,
    brand_id: Uuid,
) -> Result<BrandTimeline, PlanningError> {
    let brand = sqlx::query_as!(
        Brand,
        "select id, name from brands where organisation_id = $1 and id = $2",
        organisation_id,
        brand_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)?;
    let mut timeline = BrandTimeline {
        brand,
        dated: Vec::new(),
        lane: Vec::new(),
        undated: Vec::new(),
        tasks: Vec::new(),
        releases: Vec::new(),
    };
    let mut campaign_ids = Vec::new();
    for campaign in campaigns::list_for_brand(db, organisation_id, brand_id).await? {
        campaign_ids.push(campaign.id);
        let timing = campaign.timing;
        let phases = phases::list(db, organisation_id, campaign.id, timing).await?;
        let entry = TimelineCampaign { campaign, phases };
        match timing {
            Timing::Dated { .. } => timeline.dated.push(entry),
            Timing::DurationOnly { .. } => timeline.lane.push(entry),
            Timing::Undated => timeline.undated.push(entry),
        }
    }
    timeline.tasks = tasks::list(db, organisation_id)
        .await?
        .into_iter()
        .filter(|task| match task.attachment {
            Attachment::Brand { brand_id: id } => id == brand_id,
            Attachment::Campaign { campaign_id, .. } => campaign_ids.contains(&campaign_id),
        })
        .collect();
    timeline.releases = releases::list(db, organisation_id, &campaign_ids).await?;
    Ok(timeline)
}

/// Moves a campaign to start on another day, keeping its length. A
/// campaign that had no date gets one. Returns the campaign's brand.
pub async fn move_campaign(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    starts_on: PlanDate,
) -> Result<Uuid, PlanningError> {
    let mut tx = db.begin().await?;
    let campaign = campaigns::lock(&mut tx, organisation_id, id).await?;
    if campaign.pinned {
        return Err(PlanningError::Pinned);
    }
    campaigns::keep_fixed_dates(&mut tx, organisation_id, id, Some(starts_on.date())).await?;
    sqlx::query!(
        "update campaigns set starts_on = $3, lane_position = null
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        starts_on.date()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(campaign.brand_id)
}

/// Returns the campaign's brand.
pub async fn pin_campaign(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    pinned: bool,
) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "update campaigns set pinned = $3 where organisation_id = $1 and id = $2
         returning brand_id",
        organisation_id,
        id,
        pinned
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

/// Moves a task to be due on another day. A task due on a day of a dated
/// campaign stays due on a campaign day, the one that falls on `on`; any
/// other task becomes due on the date. Returns the task's brand.
pub async fn move_task(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    on: PlanDate,
) -> Result<Uuid, PlanningError> {
    let mut tx = db.begin().await?;
    // Lock the campaign before the task, as campaign moves do, so its start
    // cannot change while the campaign day is worked out from it.
    let campaign_id = sqlx::query_scalar!(
        "select campaign_id from tasks where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    let campaign_starts_on = match campaign_id {
        Some(campaign_id) => {
            sqlx::query_scalar!(
                "select starts_on from campaigns where id = $1 for share",
                campaign_id
            )
            .fetch_one(&mut *tx)
            .await?
        }
        None => None,
    };
    let task = sqlx::query!(
        r#"select t.pinned, t.due_day, t.campaign_id,
                  coalesce(t.brand_id, c.brand_id) as "brand_id!"
           from tasks t left join campaigns c on c.id = t.campaign_id
           where t.organisation_id = $1 and t.id = $2
           for update of t"#,
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    if task.campaign_id != campaign_id {
        return Err(PlanningError::ChangedMeanwhile);
    }
    if task.pinned {
        return Err(PlanningError::Pinned);
    }
    let (due_on, due_day) = moved_to(on, task.due_day, campaign_starts_on)?;
    sqlx::query!(
        "update tasks set due_on = $3, due_day = $4 where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        due_on,
        due_day
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(task.brand_id)
}

/// The due date or due day of what was due on `due_day`, if on a day of its
/// campaign, once it is moved to `on`.
fn moved_to(
    on: PlanDate,
    due_day: Option<i32>,
    campaign_starts_on: Option<Date>,
) -> Result<(Option<Date>, Option<i32>), PlanningError> {
    match (due_day, campaign_starts_on) {
        (Some(_), Some(campaign_start)) => Ok((None, Some(campaign_day(campaign_start, on)?))),
        _ => Ok((Some(on.date()), None)),
    }
}

/// Moves a release to another day, as a task is moved. Returns its brand.
pub async fn move_release(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    on: PlanDate,
) -> Result<Uuid, PlanningError> {
    let mut tx = db.begin().await?;
    // Its campaign, which stays the same, is locked first, as for a task.
    let campaign = sqlx::query!(
        "select c.brand_id, c.starts_on from releases r join campaigns c on c.id = r.campaign_id
         where r.organisation_id = $1 and r.id = $2 for share of c",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    let release = sqlx::query!(
        "select due_day, pinned, link from releases where id = $1 for update",
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    if release.link.is_some() {
        return Err(PlanningError::Published);
    }
    if release.pinned {
        return Err(PlanningError::Pinned);
    }
    let (due_on, due_day) = moved_to(on, release.due_day, campaign.starts_on)?;
    sqlx::query!(
        "update releases set due_on = $2, due_day = $3 where id = $1",
        id,
        due_on,
        due_day
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(campaign.brand_id)
}

/// Returns the release's brand.
pub async fn pin_release(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    pinned: bool,
) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "update releases r set pinned = $3 from campaigns c
         where r.organisation_id = $1 and r.id = $2 and c.id = r.campaign_id
         returning c.brand_id",
        organisation_id,
        id,
        pinned
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

/// The number of the campaign day that falls on `on`, day 1 being
/// `campaign_start`, as stored.
fn campaign_day(campaign_start: Date, on: PlanDate) -> Result<i32, PlanningError> {
    let day = (on.date() - campaign_start).whole_days() + 1;
    let day = u16::try_from(day).map_err(|_| PlanningError::OutsideCampaignDays)?;
    Days::new(day)
        .map(days_column)
        .ok_or(PlanningError::OutsideCampaignDays)
}

/// Returns the task's brand.
pub async fn pin_task(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    pinned: bool,
) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        r#"with pinned as (
               update tasks set pinned = $3 where organisation_id = $1 and id = $2
               returning brand_id, campaign_id
           )
           select coalesce(p.brand_id, c.brand_id) as "brand_id!"
           from pinned p left join campaigns c on c.id = p.campaign_id"#,
        organisation_id,
        id,
        pinned
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

/// Puts a brand's duration-only campaigns in the given order.
pub async fn order_lane(
    db: &PgPool,
    organisation_id: Uuid,
    brand_id: Uuid,
    order: &LaneOrder,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
    sqlx::query_scalar!(
        "select id from brands where organisation_id = $1 and id = $2 for update",
        organisation_id,
        brand_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    let current = sqlx::query_scalar!(
        "select id from campaigns
         where organisation_id = $1 and brand_id = $2
           and starts_on is null and duration_days is not null",
        organisation_id,
        brand_id
    )
    .fetch_all(&mut *tx)
    .await?;
    if !is_permutation(&current, &order.campaign_ids) {
        return Err(PlanningError::NotEveryLaneCampaignOnce);
    }
    sqlx::query!(
        "update campaigns set lane_position = new_order.position::integer
         from unnest($3::uuid[]) with ordinality as new_order (id, position)
         where campaigns.organisation_id = $1 and campaigns.brand_id = $2
           and campaigns.id = new_order.id",
        organisation_id,
        brand_id,
        &order.campaign_ids
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn the_campaign_start_is_day_one() {
        let start = date!(2027 - 03 - 01);

        assert_eq!(
            campaign_day(start, PlanDate::new(start).unwrap()).unwrap(),
            1
        );
        assert_eq!(
            campaign_day(start, PlanDate::new(date!(2027 - 03 - 10)).unwrap()).unwrap(),
            10
        );
    }

    #[test]
    fn a_day_before_the_campaign_start_is_no_campaign_day() {
        let start = date!(2027 - 03 - 01);

        let before = campaign_day(start, PlanDate::new(date!(2027 - 02 - 28)).unwrap());

        assert!(matches!(before, Err(PlanningError::OutsideCampaignDays)));
    }
}
