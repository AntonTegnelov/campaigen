use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::planning::timeline::{self, BrandTimeline, CampaignStart, DueOn, LaneOrder, Pinned};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed timeline of the brand it touched.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/brands/{id}/timeline", get(get_timeline))
        .route("/brands/{id}/lane-order", put(order_lane))
        .route("/campaigns/{id}/start", put(move_campaign))
        .route("/campaigns/{id}/pinned", put(pin_campaign))
        .route("/tasks/{id}/due-on", put(move_task))
        .route("/tasks/{id}/pinned", put(pin_task))
        .route("/releases/{id}/due-on", put(move_release))
        .route("/releases/{id}/pinned", put(pin_release))
}

async fn fresh_timeline(
    state: &AppState,
    organisation_id: Uuid,
    brand_id: Uuid,
) -> Result<Json<BrandTimeline>, AppError> {
    Ok(Json(
        timeline::brand_timeline(&state.db, organisation_id, brand_id).await?,
    ))
}

async fn get_timeline(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<BrandTimeline>, AppError> {
    fresh_timeline(&state, organisation_id, id).await
}

async fn order_lane(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(order): JsonBody<LaneOrder>,
) -> Result<Json<BrandTimeline>, AppError> {
    timeline::order_lane(&state.db, organisation_id, id, &order).await?;
    fresh_timeline(&state, organisation_id, id).await
}

async fn move_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<CampaignStart>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::move_campaign(&state.db, organisation_id, id, input.starts_on).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}

async fn pin_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<Pinned>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::pin_campaign(&state.db, organisation_id, id, input.pinned).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}

async fn move_task(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<DueOn>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::move_task(&state.db, organisation_id, id, input.on).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}

async fn pin_task(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<Pinned>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::pin_task(&state.db, organisation_id, id, input.pinned).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}

async fn move_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<DueOn>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::move_release(&state.db, organisation_id, id, input.on).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}

async fn pin_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<Pinned>,
) -> Result<Json<BrandTimeline>, AppError> {
    let brand_id = timeline::pin_release(&state.db, organisation_id, id, input.pinned).await?;
    fresh_timeline(&state, organisation_id, brand_id).await
}
