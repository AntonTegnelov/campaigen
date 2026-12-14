//! The planning hierarchy below an organisation: brands, their campaigns,
//! and each campaign's phases and groups.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

pub mod brands;
pub mod campaigns;
pub mod days;
pub mod groups;
pub mod phases;
pub mod tasks;

use serde::Serialize;
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use ts_rs::TS;
use uuid::Uuid;

use campaigns::Campaign;
use groups::Group;
use phases::Phase;

#[derive(Debug, thiserror::Error)]
pub enum PlanningError {
    #[error("not found")]
    NotFound,
    #[error("a brand with that name already exists")]
    BrandNameTaken,
    /// Something else still refers to it: campaigns under a brand, or
    /// recorded spend, which the append-only ledger keeps for good.
    #[error("still in use")]
    InUse,
    #[error("a group with that name already exists in the campaign")]
    GroupNameTaken,
    #[error("the order must list each of the campaign's phases once")]
    NotEveryPhaseOnce,
    #[error("only a campaign task can be due on a campaign day")]
    CampaignDayWithoutCampaign,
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

fn violates(error: &sqlx::Error, kind: &ErrorKind) -> bool {
    error
        .as_database_error()
        .is_some_and(|database_error| database_error.kind() == *kind)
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
