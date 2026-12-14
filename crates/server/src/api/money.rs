use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{JsonBody, MemberOf};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::error::AppError;
use crate::money::budget_lines::{self, BudgetLineInput};
use crate::money::ledger::{self, LedgerEntryInput};
use crate::money::overview::{self, BudgetOverview};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed budget overview.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/budget", get(get_overview))
        .route("/budget-lines", post(create_line))
        .route("/budget-lines/{id}", put(update_line).delete(delete_line))
        .route("/ledger", post(record_entry))
}

#[derive(Deserialize)]
struct ItemPath {
    id: Uuid,
}

async fn fresh_overview(
    state: &AppState,
    organisation_id: Uuid,
) -> Result<Json<BudgetOverview>, AppError> {
    Ok(Json(overview::overview(&state.db, organisation_id).await?))
}

async fn get_overview(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<BudgetOverview>, AppError> {
    fresh_overview(&state, organisation_id).await
}

async fn create_line(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<BudgetLineInput>,
) -> Result<(StatusCode, Json<BudgetOverview>), AppError> {
    budget_lines::create(&state.db, organisation_id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_overview(&state, organisation_id).await?,
    ))
}

async fn update_line(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<BudgetLineInput>,
) -> Result<Json<BudgetOverview>, AppError> {
    budget_lines::update(&state.db, organisation_id, id, &input).await?;
    fresh_overview(&state, organisation_id).await
}

async fn delete_line(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<BudgetOverview>, AppError> {
    budget_lines::delete(&state.db, organisation_id, id).await?;
    fresh_overview(&state, organisation_id).await
}

async fn record_entry(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    JsonBody(input): JsonBody<LedgerEntryInput>,
) -> Result<(StatusCode, Json<BudgetOverview>), AppError> {
    ledger::record(&state.db, organisation_id, session.user_id, &input).await?;
    Ok((
        StatusCode::CREATED,
        fresh_overview(&state, organisation_id).await?,
    ))
}
