//! Groups: the "who" axis inside a campaign, such as forty small streamers
//! on one fee or one large streamer on separate terms.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use ts_rs::TS;
use uuid::Uuid;

use super::{PlanningError, violates};
use crate::text::{Name, Note};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    /// Who belongs in the group, in the planner's words.
    pub criteria: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct GroupInput {
    #[ts(as = "String")]
    pub name: Name,
    #[ts(as = "String")]
    pub criteria: Note,
}

/// The groups of a campaign, ordered by name.
pub(super) async fn list(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
) -> Result<Vec<Group>, sqlx::Error> {
    sqlx::query_as!(
        Group,
        "select id, name, criteria from campaign_groups
         where organisation_id = $1 and campaign_id = $2
         order by name",
        organisation_id,
        campaign_id
    )
    .fetch_all(db)
    .await
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    input: &GroupInput,
) -> Result<(), PlanningError> {
    sqlx::query!(
        "insert into campaign_groups (organisation_id, campaign_id, name, criteria)
         values ($1, $2, $3, $4)",
        organisation_id,
        campaign_id,
        input.name.as_str(),
        input.criteria.as_str()
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::ForeignKeyViolation) {
            PlanningError::NotFound
        } else {
            name_taken_or_database(error)
        }
    })?;
    Ok(())
}

/// Updates a group and returns the id of its campaign.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &GroupInput,
) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "update campaign_groups set name = $3, criteria = $4
         where organisation_id = $1 and id = $2
         returning campaign_id",
        organisation_id,
        id,
        input.name.as_str(),
        input.criteria.as_str()
    )
    .fetch_optional(db)
    .await
    .map_err(name_taken_or_database)?
    .ok_or(PlanningError::NotFound)
}

/// Deletes a group and returns the id of its campaign.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "delete from campaign_groups where organisation_id = $1 and id = $2
         returning campaign_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}

fn name_taken_or_database(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::UniqueViolation) {
        PlanningError::GroupNameTaken
    } else {
        PlanningError::Database(error)
    }
}
