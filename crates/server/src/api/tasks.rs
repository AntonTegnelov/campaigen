use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::planning::tasks::{self, TaskBoard, TaskDone, TaskInput};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed task board.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(get_board).post(create_task))
        .route("/tasks/{id}", put(update_task).delete(delete_task))
        .route("/tasks/{id}/done", put(set_done))
}

async fn fresh_board(state: &AppState, organisation_id: Uuid) -> Result<Json<TaskBoard>, AppError> {
    Ok(Json(tasks::board(&state.db, organisation_id).await?))
}

async fn get_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<TaskBoard>, AppError> {
    fresh_board(&state, organisation_id).await
}

async fn create_task(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<TaskInput>,
) -> Result<(StatusCode, Json<TaskBoard>), AppError> {
    tasks::create(&state.db, organisation_id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_board(&state, organisation_id).await?,
    ))
}

async fn update_task(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<TaskInput>,
) -> Result<Json<TaskBoard>, AppError> {
    tasks::update(&state.db, organisation_id, id, &input).await?;
    fresh_board(&state, organisation_id).await
}

async fn set_done(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<TaskDone>,
) -> Result<Json<TaskBoard>, AppError> {
    tasks::set_done(&state.db, organisation_id, id, input.done).await?;
    fresh_board(&state, organisation_id).await
}

async fn delete_task(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<TaskBoard>, AppError> {
    tasks::delete(&state.db, organisation_id, id).await?;
    fresh_board(&state, organisation_id).await
}
