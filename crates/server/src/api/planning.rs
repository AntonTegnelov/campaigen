use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::planning::brands::{self, Brand, BrandInput};
use crate::planning::campaigns::{self, Campaign, CampaignInput};
use crate::planning::groups::{self, GroupInput};
use crate::planning::phases::{self, PhaseInput, PhaseOrder};
use crate::planning::{CampaignDetail, campaign_detail};

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/brands", get(list_brands).post(create_brand))
        .route("/brands/{id}", put(update_brand).delete(delete_brand))
        .route("/campaigns", get(list_campaigns).post(create_campaign))
        .route(
            "/campaigns/{id}",
            get(get_campaign)
                .put(update_campaign)
                .delete(delete_campaign),
        )
        .route("/campaigns/{id}/phases", post(create_phase))
        .route("/campaigns/{id}/phase-order", put(reorder_phases))
        .route("/phases/{id}", put(update_phase).delete(delete_phase))
        .route("/campaigns/{id}/groups", post(create_group))
        .route("/groups/{id}", put(update_group).delete(delete_group))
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

async fn detail(
    state: &AppState,
    organisation_id: Uuid,
    campaign_id: Uuid,
) -> Result<Json<CampaignDetail>, AppError> {
    Ok(Json(
        campaign_detail(&state.db, organisation_id, campaign_id).await?,
    ))
}

async fn get_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CampaignDetail>, AppError> {
    detail(&state, organisation_id, id).await
}

async fn create_phase(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: campaign_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PhaseInput>,
) -> Result<(StatusCode, Json<CampaignDetail>), AppError> {
    phases::create(&state.db, organisation_id, campaign_id, &input).await?;
    let detail = detail(&state, organisation_id, campaign_id).await?;
    Ok((StatusCode::CREATED, detail))
}

async fn reorder_phases(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: campaign_id }): Path<ItemPath>,
    JsonBody(order): JsonBody<PhaseOrder>,
) -> Result<Json<CampaignDetail>, AppError> {
    phases::reorder(&state.db, organisation_id, campaign_id, &order).await?;
    detail(&state, organisation_id, campaign_id).await
}

async fn update_phase(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PhaseInput>,
) -> Result<Json<CampaignDetail>, AppError> {
    let campaign_id = phases::update(&state.db, organisation_id, id, &input).await?;
    detail(&state, organisation_id, campaign_id).await
}

async fn delete_phase(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CampaignDetail>, AppError> {
    let campaign_id = phases::delete(&state.db, organisation_id, id).await?;
    detail(&state, organisation_id, campaign_id).await
}

async fn create_group(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: campaign_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<GroupInput>,
) -> Result<(StatusCode, Json<CampaignDetail>), AppError> {
    groups::create(&state.db, organisation_id, campaign_id, &input).await?;
    let detail = detail(&state, organisation_id, campaign_id).await?;
    Ok((StatusCode::CREATED, detail))
}

async fn update_group(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<GroupInput>,
) -> Result<Json<CampaignDetail>, AppError> {
    let campaign_id = groups::update(&state.db, organisation_id, id, &input).await?;
    detail(&state, organisation_id, campaign_id).await
}

async fn delete_group(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CampaignDetail>, AppError> {
    let campaign_id = groups::delete(&state.db, organisation_id, id).await?;
    detail(&state, organisation_id, campaign_id).await
}
