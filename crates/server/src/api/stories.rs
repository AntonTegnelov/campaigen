use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use uuid::Uuid;

use super::{AtQuery, ItemPath, JsonBody, MemberOf, jpeg};
use crate::app::AppState;
use crate::error::AppError;
use crate::video::moments::{self, MomentBoard, MomentDecision, MomentsError};
use crate::video::stories::{self, Story, StoryInput};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed stories, or moments of the story.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/stories", get(list_stories).post(add_story))
        .route("/stories/{id}", put(update_story).delete(delete_story))
        .route("/stories/{id}/preparation", post(prepare_story))
        .route(
            "/stories/{id}/moments",
            get(moment_board).post(search_moments),
        )
        .route("/story-moments/{id}/decision", put(decide_moment))
        .route("/video-sources/{id}/frame", get(video_frame))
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

async fn moment_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<MomentBoard>, AppError> {
    Ok(Json(moments::board(&state.db, organisation_id, id).await?))
}

/// Has the story's footage gone through, and answers with its moments.
async fn search_moments(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<MomentBoard>, AppError> {
    if !state.has_language_model {
        return Err(MomentsError::NoReader.into());
    }
    moments::search(&state.db, organisation_id, id).await?;
    Ok(Json(moments::board(&state.db, organisation_id, id).await?))
}

async fn decide_moment(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(decision): JsonBody<MomentDecision>,
) -> Result<Json<MomentBoard>, AppError> {
    let story_id = moments::decide(&state.db, organisation_id, id, decision).await?;
    Ok(Json(
        moments::board(&state.db, organisation_id, story_id).await?,
    ))
}

/// A frame of a video from the moment asked for.
async fn video_frame(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<AtQuery>,
) -> Result<Response, AppError> {
    Ok(jpeg(
        moments::frame(&state.db, organisation_id, id, query.at).await?,
    ))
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
