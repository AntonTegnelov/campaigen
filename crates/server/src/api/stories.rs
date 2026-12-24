use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::error::AppError;
use crate::video::stories::{self, Story, StoryInput};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed stories.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/stories", get(list_stories).post(add_story))
        .route("/stories/{id}", put(update_story).delete(delete_story))
        .route("/stories/{id}/preparation", post(prepare_story))
}

async fn fresh(state: &AppState, organisation_id: Uuid) -> Result<Json<Vec<Story>>, AppError> {
    Ok(Json(stories::list(&state.db, organisation_id).await?))
}

async fn list_stories(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<Story>>, AppError> {
    fresh(&state, organisation_id).await
}

async fn add_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<StoryInput>,
) -> Result<(StatusCode, Json<Vec<Story>>), AppError> {
    stories::add(&state.db, organisation_id, &input).await?;
    Ok((StatusCode::CREATED, fresh(&state, organisation_id).await?))
}

async fn update_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<StoryInput>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::update(&state.db, organisation_id, id, &input).await?;
    fresh(&state, organisation_id).await
}

async fn delete_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::delete(&state.db, organisation_id, id).await?;
    fresh(&state, organisation_id).await
}

/// Has what could not be done with the story's videos tried again.
async fn prepare_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::prepare(&state.db, organisation_id, id).await?;
    fresh(&state, organisation_id).await
}
