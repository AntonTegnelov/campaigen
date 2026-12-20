use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::attention::{self, Attention};
use crate::contacts::{self, Party, PartyInput, PartyStage, SearchHit, SearchInput};
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/parties", get(list_parties).post(create_party))
        .route(
            "/parties/{id}",
            get(get_party).put(update_party).delete(delete_party),
        )
        .route("/parties/{id}/pipeline-stage", put(set_stage))
        .route("/contacts/search", post(search))
        .route("/attention", get(attention))
}

/// What needs attention today, by the server's UTC date.
async fn attention(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Attention>, AppError> {
    let today = time::OffsetDateTime::now_utc().date();
    Ok(Json(
        attention::of_organisation(&state.db, organisation_id, today).await?,
    ))
}

async fn search(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<SearchInput>,
) -> Result<Json<Vec<SearchHit>>, AppError> {
    Ok(Json(
        contacts::search(&state.db, organisation_id, &input).await?,
    ))
}

async fn list_parties(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<Party>>, AppError> {
    Ok(Json(contacts::list(&state.db, organisation_id).await?))
}

async fn create_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<PartyInput>,
) -> Result<(StatusCode, Json<Party>), AppError> {
    let id = contacts::create(&state.db, organisation_id, &input).await?;
    let party = contacts::get(&state.db, organisation_id, id).await?;
    Ok((StatusCode::CREATED, Json(party)))
}

async fn get_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Party>, AppError> {
    Ok(Json(contacts::get(&state.db, organisation_id, id).await?))
}

async fn update_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PartyInput>,
) -> Result<Json<Party>, AppError> {
    contacts::update(&state.db, organisation_id, id, &input).await?;
    Ok(Json(contacts::get(&state.db, organisation_id, id).await?))
}

/// Answers with every party, for the pipeline board the change is made on.
async fn set_stage(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PartyStage>,
) -> Result<Json<Vec<Party>>, AppError> {
    contacts::set_stage(&state.db, organisation_id, id, input.pipeline_stage).await?;
    Ok(Json(contacts::list(&state.db, organisation_id).await?))
}

async fn delete_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<StatusCode, AppError> {
    contacts::delete(&state.db, organisation_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
