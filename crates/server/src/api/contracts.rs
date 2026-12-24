use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{AtQuery, ItemPath, JsonBody, MemberOf, asked_part, jpeg, mp4};
use crate::app::AppState;
use crate::attention::{self, Attention};
use crate::auth::CurrentSession;
use crate::clips::checks::{self, ChecksError, FindingDecision};
use crate::clips::{self, EvidenceClip};
use crate::contracts::{self, Contract, ContractBoard, ContractInput, DeliverableInput};
use crate::error::AppError;
use crate::verification::{self, ContractStreams};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed contract board.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/contracts", get(get_board).post(create_contract))
        .route(
            "/contracts/{id}",
            put(update_contract).delete(delete_contract),
        )
        .route("/contracts/{id}/deliverables", post(add_deliverable))
        .route("/contracts/{id}/streams", get(streams_of_contract))
        .route("/contracts/{id}/clips", get(clips_of_contract))
        .route("/clips/{id}", get(clip_video))
        .route("/clips/{id}/check", post(check_clip))
        .route("/clips/{id}/frame", get(clip_frame))
        .route("/clip-findings/{id}/decision", put(decide_finding))
        .route("/deliverables/{id}/confirm", post(confirm_proposal))
        .route(
            "/deliverables/{id}",
            put(update_deliverable).delete(delete_deliverable),
        )
        .route("/parties/{id}/contracts", get(contracts_of_party))
}

async fn fresh_board(
    state: &AppState,
    organisation_id: Uuid,
) -> Result<Json<ContractBoard>, AppError> {
    Ok(Json(contracts::board(&state.db, organisation_id).await?))
}

async fn get_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<ContractBoard>, AppError> {
    fresh_board(&state, organisation_id).await
}

async fn contracts_of_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Contract>>, AppError> {
    Ok(Json(
        contracts::of_party(&state.db, organisation_id, id).await?,
    ))
}

async fn streams_of_contract(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ContractStreams>, AppError> {
    Ok(Json(
        verification::contract_streams(&state.db, organisation_id, id).await?,
    ))
}

async fn clips_of_contract(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<EvidenceClip>>, AppError> {
    Ok(Json(
        clips::of_contract(&state.db, organisation_id, id).await?,
    ))
}

/// Has a clip checked against its contract, and answers with the contract's
/// clips.
async fn check_clip(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<EvidenceClip>>, AppError> {
    if !state.has_language_model {
        return Err(ChecksError::NoReviewer.into());
    }
    let contract_id = checks::ask(&state.db, organisation_id, id).await?;
    Ok(Json(
        clips::of_contract(&state.db, organisation_id, contract_id).await?,
    ))
}

/// Confirms or dismisses a finding, and answers with the contract's clips.
async fn decide_finding(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(decision): JsonBody<FindingDecision>,
) -> Result<Json<Vec<EvidenceClip>>, AppError> {
    let contract_id = checks::decide(
        &state.db,
        organisation_id,
        id,
        session.user_id,
        decision.status,
    )
    .await?;
    Ok(Json(
        clips::of_contract(&state.db, organisation_id, contract_id).await?,
    ))
}

/// A frame of a clip that a finding points at.
async fn clip_frame(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<AtQuery>,
) -> Result<Response, AppError> {
    Ok(jpeg(
        checks::frame(&state.db, organisation_id, id, query.at).await?,
    ))
}

/// A kept clip's video.
async fn clip_video(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let part = asked_part(&headers);
    let clip = clips::open(&state.db, state.store.as_ref(), organisation_id, id, part).await?;
    Ok(mp4(clip, part))
}

/// Confirms what the streams propose for a deliverable, and answers with
/// what needs attention afterwards, by the server's UTC date.
async fn confirm_proposal(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Attention>, AppError> {
    let today = OffsetDateTime::now_utc().date();
    verification::confirm_proposal(&state.db, organisation_id, id, today).await?;
    Ok(Json(
        attention::of_organisation(&state.db, organisation_id, today).await?,
    ))
}

async fn create_contract(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<ContractInput>,
) -> Result<(StatusCode, Json<ContractBoard>), AppError> {
    contracts::create(&state.db, organisation_id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_board(&state, organisation_id).await?,
    ))
}

async fn update_contract(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<ContractInput>,
) -> Result<Json<ContractBoard>, AppError> {
    contracts::update(&state.db, organisation_id, id, &input).await?;
    fresh_board(&state, organisation_id).await
}

async fn delete_contract(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ContractBoard>, AppError> {
    contracts::delete(&state.db, organisation_id, id).await?;
    fresh_board(&state, organisation_id).await
}

async fn add_deliverable(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: contract_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<DeliverableInput>,
) -> Result<(StatusCode, Json<ContractBoard>), AppError> {
    contracts::add_deliverable(&state.db, organisation_id, contract_id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_board(&state, organisation_id).await?,
    ))
}

async fn update_deliverable(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<DeliverableInput>,
) -> Result<Json<ContractBoard>, AppError> {
    contracts::update_deliverable(&state.db, organisation_id, id, &input).await?;
    fresh_board(&state, organisation_id).await
}

async fn delete_deliverable(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<ContractBoard>, AppError> {
    contracts::delete_deliverable(&state.db, organisation_id, id).await?;
    fresh_board(&state, organisation_id).await
}
