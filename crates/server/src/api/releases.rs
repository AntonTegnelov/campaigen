use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::planning::releases::{self, Publication, ReleaseBoard, ReleaseInput};
use crate::planning::schedule::{self, ScheduleProposal, TakenSchedule};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed releases of the campaign.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/campaigns/{id}/releases",
            get(get_board).post(create_release),
        )
        .route("/campaigns/{id}/schedule-proposal", get(propose_schedule))
        .route("/campaigns/{id}/schedule", post(take_schedule))
        .route("/releases/{id}", put(update_release).delete(delete_release))
        .route("/releases/{id}/publication", put(publish_release))
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

async fn fresh_board(
    state: &AppState,
    organisation_id: Uuid,
    campaign_id: Uuid,
) -> Result<Json<ReleaseBoard>, AppError> {
    Ok(Json(
        releases::board(&state.db, organisation_id, campaign_id, today()).await?,
    ))
}

async fn get_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ReleaseBoard>, AppError> {
    fresh_board(&state, organisation_id, id).await
}

async fn create_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<ReleaseInput>,
) -> Result<(StatusCode, Json<ReleaseBoard>), AppError> {
    releases::create(&state.db, organisation_id, id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_board(&state, organisation_id, id).await?,
    ))
}

async fn update_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<ReleaseInput>,
) -> Result<Json<ReleaseBoard>, AppError> {
    let campaign_id = releases::update(&state.db, organisation_id, id, &input).await?;
    fresh_board(&state, organisation_id, campaign_id).await
}

async fn publish_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(publication): JsonBody<Publication>,
) -> Result<Json<ReleaseBoard>, AppError> {
    let campaign_id = releases::publish(&state.db, organisation_id, id, &publication).await?;
    fresh_board(&state, organisation_id, campaign_id).await
}

async fn delete_release(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ReleaseBoard>, AppError> {
    let campaign_id = releases::delete(&state.db, organisation_id, id).await?;
    fresh_board(&state, organisation_id, campaign_id).await
}

async fn propose_schedule(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ScheduleProposal>, AppError> {
    Ok(Json(
        schedule::propose(&state.db, organisation_id, id, today()).await?,
    ))
}

async fn take_schedule(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(taken): JsonBody<TakenSchedule>,
) -> Result<Json<ReleaseBoard>, AppError> {
    schedule::take(&state.db, organisation_id, id, &taken).await?;
    fresh_board(&state, organisation_id, id).await
}
