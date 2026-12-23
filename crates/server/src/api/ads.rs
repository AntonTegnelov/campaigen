use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::ads::spend::{self, AdCampaignLink, AdCampaignSummary};
use crate::ads::{self, AdAccountSummary};
use crate::app::AppState;
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed ad campaigns.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/ad-accounts", get(list_accounts))
        .route("/ad-campaigns", get(list_campaigns))
        .route(
            "/ad-campaigns/{id}/link",
            put(link_campaign).delete(unlink_campaign),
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
