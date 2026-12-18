//! Brands: the indefinite subjects of marketing (a game, the studio itself)
//! that campaigns sit under.

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgExecutor, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::{PlanningError, violates};
use crate::text::Name;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Brand {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct BrandInput {
    #[ts(as = "String")]
    pub name: Name,
}

/// The organisation's brands, ordered by name.
pub async fn list(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
) -> Result<Vec<Brand>, sqlx::Error> {
    sqlx::query_as!(
        Brand,
        "select id, name from brands where organisation_id = $1 order by name",
        organisation_id
    )
    .fetch_all(db)
    .await
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &BrandInput,
) -> Result<Brand, PlanningError> {
    sqlx::query_as!(
        Brand,
        "insert into brands (organisation_id, name) values ($1, $2) returning id, name",
        organisation_id,
        input.name.as_str()
    )
    .fetch_one(db)
    .await
    .map_err(name_taken_or_database)
}

pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &BrandInput,
) -> Result<Brand, PlanningError> {
    sqlx::query_as!(
        Brand,
        "update brands set name = $3 where organisation_id = $1 and id = $2 returning id, name",
        organisation_id,
        id,
        input.name.as_str()
    )
    .fetch_optional(db)
    .await
    .map_err(name_taken_or_database)?
    .ok_or(PlanningError::NotFound)
}

/// Deletes a brand that has no campaigns left.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), PlanningError> {
    let deleted = sqlx::query!(
        "delete from brands where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::ForeignKeyViolation) {
            PlanningError::InUse
        } else {
            PlanningError::Database(error)
        }
    })?;
    if deleted.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    Ok(())
}

fn name_taken_or_database(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::UniqueViolation) {
        PlanningError::BrandNameTaken
    } else {
        PlanningError::Database(error)
    }
}
