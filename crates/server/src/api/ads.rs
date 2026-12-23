use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::ads::budgets::{self, AdBudgetChange, AdBudgetChangeInput};
use crate::ads::spend::{self, AdCampaignLink, AdCampaignSummary};
use crate::ads::{self, AdAccountSummary};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`. A changed
/// link answers with the refreshed ad campaigns, and a budget change with
/// those not made yet.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/ad-accounts", get(list_accounts))
        .route("/ad-campaigns", get(list_campaigns))
        .route(
            "/ad-campaigns/{id}/link",
            put(link_campaign).delete(unlink_campaign),
        )
        .route("/ad-campaigns/{id}/budget-changes", post(propose_budget))
        .route("/ad-budget-changes", get(list_budget_changes))
        .route("/ad-budget-changes/{id}", delete(delete_budget_change))
        .route(
            "/ad-budget-changes/{id}/approve",
            post(approve_budget_change),
        )
}

async fn list_accounts(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<AdAccountSummary>>, AppError> {
    Ok(Json(ads::accounts(&state.db, organisation_id).await?))
}

async fn list_campaigns(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<AdCampaignSummary>>, AppError> {
    Ok(Json(spend::campaigns(&state.db, organisation_id).await?))
}

async fn link_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(link): JsonBody<AdCampaignLink>,
) -> Result<Json<Vec<AdCampaignSummary>>, AppError> {
    change_link(&state, organisation_id, id, Some(link)).await
}

async fn unlink_campaign(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<AdCampaignSummary>>, AppError> {
    change_link(&state, organisation_id, id, None).await
}

async fn change_link(
    state: &AppState,
    organisation_id: Uuid,
    id: Uuid,
    link: Option<AdCampaignLink>,
) -> Result<Json<Vec<AdCampaignSummary>>, AppError> {
    let today = OffsetDateTime::now_utc().date();
    spend::link(&state.db, organisation_id, id, link, today).await?;
    Ok(Json(spend::campaigns(&state.db, organisation_id).await?))
}

async fn open_changes(
    state: &AppState,
    organisation_id: Uuid,
) -> Result<Json<Vec<AdBudgetChange>>, AppError> {
    Ok(Json(
        budgets::open_changes(&state.db, organisation_id).await?,
    ))
}

async fn list_budget_changes(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<AdBudgetChange>>, AppError> {
    open_changes(&state, organisation_id).await
}

async fn propose_budget(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<AdBudgetChangeInput>,
) -> Result<(StatusCode, Json<Vec<AdBudgetChange>>), AppError> {
    budgets::propose(
        &state.db,
        organisation_id,
        id,
        Some(session.user_id),
        &input,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        open_changes(&state, organisation_id).await?,
    ))
}

async fn approve_budget_change(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<AdBudgetChange>>, AppError> {
    // Its own task, so a client that disconnects cannot cut the change short
    // between asking the platform for it and recording the outcome.
    let db = state.db.clone();
    let platform = Arc::clone(&state.ads);
    tokio::spawn(async move {
        budgets::approve(&db, platform.as_ref(), organisation_id, id, session.user_id).await
    })
    .await
    .expect("changing a budget does not panic")?;
    open_changes(&state, organisation_id).await
}

async fn delete_budget_change(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<AdBudgetChange>>, AppError> {
    budgets::delete(&state.db, organisation_id, id).await?;
    open_changes(&state, organisation_id).await
}
