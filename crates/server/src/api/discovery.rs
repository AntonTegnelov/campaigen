use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::discovery::{self, DiscoveryCriteria, DiscoveryCriteriaInput, TwitchCategory};
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/groups/{id}/discovery",
            get(get_criteria).put(set_criteria),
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
