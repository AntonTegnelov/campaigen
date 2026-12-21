use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::discovery::suggestions::{self, Suggestions};
use crate::discovery::youtube_suggestions::{self, YouTubeSuggestions};
use crate::discovery::{self, DiscoveryCriteria, DiscoveryCriteriaInput, TwitchCategory};
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/groups/{id}/discovery",
            get(get_criteria).put(set_criteria),
        )
        .route("/groups/{id}/suggestions", get(get_suggestions))
        .route(
            "/groups/{id}/suggestions/{channel_id}/dismiss",
            post(dismiss),
        )
        .route(
            "/groups/{id}/suggestions/{channel_id}/lead",
            post(add_as_lead),
        )
        .route(
            "/groups/{id}/youtube-suggestions",
            get(get_youtube_suggestions),
        )
        .route(
            "/groups/{id}/youtube-suggestions/{channel_id}/dismiss",
            post(dismiss_youtube),
        )
        .route(
            "/groups/{id}/youtube-suggestions/{channel_id}/lead",
            post(add_youtube_lead),
        )
        .route("/twitch-categories", get(search_categories))
}

async fn get_criteria(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<DiscoveryCriteria>, AppError> {
    Ok(Json(
        discovery::criteria(&state.db, organisation_id, id).await?,
    ))
}

async fn set_criteria(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<DiscoveryCriteriaInput>,
) -> Result<Json<DiscoveryCriteria>, AppError> {
    discovery::set_criteria(&state.db, organisation_id, id, &input).await?;
    Ok(Json(
        discovery::criteria(&state.db, organisation_id, id).await?,
    ))
}

async fn get_suggestions(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Suggestions>, AppError> {
    Ok(Json(
        suggestions::suggestions(&state.db, organisation_id, id).await?,
    ))
}

#[derive(Deserialize)]
struct SuggestionPath {
    id: Uuid,
    channel_id: String,
}

/// Leaves the channel out of the group's suggestions, and returns them.
async fn dismiss(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(SuggestionPath { id, channel_id }): Path<SuggestionPath>,
) -> Result<Json<Suggestions>, AppError> {
    suggestions::dismiss(&state.db, organisation_id, id, &channel_id).await?;
    Ok(Json(
        suggestions::suggestions(&state.db, organisation_id, id).await?,
    ))
}

/// Makes the channel a contact at stage lead, and returns the group's
/// suggestions, which now show it as one.
async fn add_as_lead(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(SuggestionPath { id, channel_id }): Path<SuggestionPath>,
) -> Result<Json<Suggestions>, AppError> {
    suggestions::add_as_lead(&state.db, organisation_id, id, &channel_id).await?;
    Ok(Json(
        suggestions::suggestions(&state.db, organisation_id, id).await?,
    ))
}

async fn get_youtube_suggestions(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<YouTubeSuggestions>, AppError> {
    Ok(Json(
        youtube_suggestions::youtube_suggestions(&state.db, organisation_id, id).await?,
    ))
}

/// Leaves the YouTube channel out of the group's suggestions, and returns
/// them.
async fn dismiss_youtube(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(SuggestionPath { id, channel_id }): Path<SuggestionPath>,
) -> Result<Json<YouTubeSuggestions>, AppError> {
    youtube_suggestions::dismiss(&state.db, organisation_id, id, &channel_id).await?;
    Ok(Json(
        youtube_suggestions::youtube_suggestions(&state.db, organisation_id, id).await?,
    ))
}

/// Makes the YouTube channel a contact at stage lead, and returns the
/// group's YouTube suggestions, which now show it as one.
async fn add_youtube_lead(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(SuggestionPath { id, channel_id }): Path<SuggestionPath>,
) -> Result<Json<YouTubeSuggestions>, AppError> {
    youtube_suggestions::add_as_lead(&state.db, organisation_id, id, &channel_id).await?;
    Ok(Json(
        youtube_suggestions::youtube_suggestions(&state.db, organisation_id, id).await?,
    ))
}

#[derive(Deserialize)]
struct CategoryQuery {
    query: String,
}

/// Twitch's categories matching the query; a member of any organisation
/// may search.
async fn search_categories(
    State(state): State<AppState>,
    MemberOf(_): MemberOf,
    Query(CategoryQuery { query }): Query<CategoryQuery>,
) -> Result<Json<Vec<TwitchCategory>>, AppError> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(state.directory.search_categories(query).await?))
}
