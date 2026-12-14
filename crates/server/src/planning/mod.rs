//! The planning hierarchy below an organisation: brands, their campaigns,
//! and each campaign's phases and groups.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

pub mod brands;
pub mod campaigns;
pub mod days;
pub mod groups;
pub mod phases;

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
    #[error("the brand still has campaigns")]
    BrandHasCampaigns,
    #[error("a group with that name already exists in the campaign")]
    GroupNameTaken,
    #[error("the order must list each of the campaign's phases once")]
    NotEveryPhaseOnce,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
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
