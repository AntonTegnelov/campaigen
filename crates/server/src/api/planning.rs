use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::planning::brands::{self, Brand, BrandInput};
use crate::planning::campaigns::{self, Campaign, CampaignInput};

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/brands", get(list_brands).post(create_brand))
        .route("/brands/{id}", put(update_brand).delete(delete_brand))
        .route("/campaigns", get(list_campaigns).post(create_campaign))
        .route(
            "/campaigns/{id}",
            put(update_campaign).delete(delete_campaign),
        )
}

/// The id of the item a route acts on, beside the organisation's.
#[derive(Deserialize)]
struct ItemPath {
    id: Uuid,
}

async fn list_brands(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<Brand>>, AppError> {
    Ok(Json(brands::list(&state.db, organisation_id).await?))
}

async fn create_brand(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<BrandInput>,
) -> Result<(StatusCode, Json<Brand>), AppError> {
    let brand = brands::create(&state.db, organisation_id, &input).await?;
    Ok((StatusCode::CREATED, Json(brand)))
}

async fn update_brand(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<BrandInput>,
) -> Result<Json<Brand>, AppError> {
    Ok(Json(
        brands::update(&state.db, organisation_id, id, &input).await?,
    ))
}

async fn delete_brand(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<StatusCode, AppError> {
    brands::delete(&state.db, organisation_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_campaigns(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<Campaign>>, AppError> {
    Ok(Json(campaigns::list(&state.db, organisation_id).await?))
}

async fn create_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<CampaignInput>,
) -> Result<(StatusCode, Json<Campaign>), AppError> {
    let campaign = campaigns::create(&state.db, organisation_id, &input).await?;
    Ok((StatusCode::CREATED, Json(campaign)))
}

async fn update_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<CampaignInput>,
) -> Result<Json<Campaign>, AppError> {
    Ok(Json(
        campaigns::update(&state.db, organisation_id, id, &input).await?,
    ))
}

async fn delete_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<StatusCode, AppError> {
    campaigns::delete(&state.db, organisation_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
