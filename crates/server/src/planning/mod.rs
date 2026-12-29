//! The planning hierarchy below an organisation: brands, their campaigns,
//! and each campaign's phases and groups.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

pub mod brands;
pub mod campaigns;
pub mod days;
pub mod groups;
pub mod phases;
pub mod releases;
pub mod schedule;
pub mod tasks;
pub mod timeline;

use serde::Serialize;
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::Date;
use ts_rs::TS;
use uuid::Uuid;

use crate::db::violates;
use campaigns::Campaign;
use days::{Days, PlanDate};
use groups::Group;
use phases::Phase;

#[derive(Debug, thiserror::Error)]
pub enum PlanningError {
    #[error("not found")]
    NotFound,
    #[error("a brand with that name already exists")]
    BrandNameTaken,
    /// Something else still refers to it: campaigns under a brand,
    /// contracts, or recorded spend, which the append-only ledger keeps for
    /// good.
    #[error("still in use")]
    InUse,
    #[error("a group with that name already exists in the campaign")]
    GroupNameTaken,
    #[error("the order must list each of the campaign's phases once")]
    NotEveryPhaseOnce,
    #[error("only a campaign task can be due on a campaign day")]
    CampaignDayWithoutCampaign,
    #[error("it is pinned")]
    Pinned,
    /// A task was moved to another campaign while it was being moved in time.
    #[error("it changed while it was being moved")]
    ChangedMeanwhile,
    #[error("what is due on a campaign day moves only to days 1 to 65535 of its campaign")]
    OutsideCampaignDays,
    #[error("the order must list each of the brand's duration-only campaigns once")]
    NotEveryLaneCampaignOnce,
    #[error("choose an accepted video of the campaign's brand")]
    NotAccepted,
    #[error("the campaign releases that video on that platform already")]
    ReleasedTwice,
    #[error("give the campaign a length first")]
    WithoutLength,
    #[error("the campaign has no days left")]
    CampaignOver,
    #[error("it is published")]
    Published,
    #[error("a link starts with https://")]
    InvalidLink,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Maps a failed delete: a foreign key violation means something still
/// refers to the deleted row.
fn in_use_or_database(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::ForeignKeyViolation) {
        PlanningError::InUse
    } else {
        PlanningError::Database(error)
    }
}

/// Maps a failed write that names other rows: a foreign key violation means
/// one of them does not exist in this organisation (or campaign).
fn missing_reference_or_database(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::ForeignKeyViolation) {
        PlanningError::NotFound
    } else {
        PlanningError::Database(error)
    }
}

/// The number of the campaign day that falls on `on`, day 1 being
/// `campaign_start`.
fn campaign_day(campaign_start: Date, on: PlanDate) -> Result<Days, PlanningError> {
    let day = (on.date() - campaign_start).whole_days() + 1;
    let day = u16::try_from(day).map_err(|_| PlanningError::OutsideCampaignDays)?;
    Days::new(day).ok_or(PlanningError::OutsideCampaignDays)
}

/// Whether `proposed` names every id of `current` exactly once.
fn is_permutation(current: &[Uuid], proposed: &[Uuid]) -> bool {
    let mut current = current.to_vec();
    let mut proposed = proposed.to_vec();
    current.sort_unstable();
    proposed.sort_unstable();
    current == proposed
}

/// A campaign with everything planned inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CampaignDetail {
    pub campaign: Campaign,
    pub phases: Vec<Phase>,
    pub groups: Vec<Group>,
}

pub async fn campaign_detail(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
) -> Result<CampaignDetail, PlanningError> {
    let campaign = campaigns::get(db, organisation_id, campaign_id).await?;
    Ok(CampaignDetail {
        phases: phases::list(db, organisation_id, campaign_id, campaign.timing).await?,
        groups: groups::list(db, organisation_id, campaign_id).await?,
        campaign,
    })
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn an_order_must_name_every_item_exactly_once() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());

        assert!(is_permutation(&[a, b], &[b, a]));
        assert!(!is_permutation(&[a, b], &[a]));
        assert!(!is_permutation(&[a, b], &[a, a]));
        assert!(!is_permutation(&[a, b], &[a, b, Uuid::new_v4()]));
    }

    #[test]
    fn the_campaign_start_is_day_one() {
        let start = date!(2027 - 03 - 01);

        assert_eq!(
            campaign_day(start, PlanDate::new(start).unwrap()).unwrap(),
            Days::MIN
        );
        assert_eq!(
            campaign_day(start, PlanDate::new(date!(2027 - 03 - 10)).unwrap()).unwrap(),
            Days::new(10).unwrap()
        );
    }

    #[test]
    fn a_day_before_the_campaign_start_is_no_campaign_day() {
        let start = date!(2027 - 03 - 01);

        let before = campaign_day(start, PlanDate::new(date!(2027 - 02 - 28)).unwrap());

        assert!(matches!(before, Err(PlanningError::OutsideCampaignDays)));
    }
}
