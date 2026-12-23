use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use super::MemberOf;
use crate::ads::{self, AdAccountSummary};
use crate::app::AppState;
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`.
pub fn router() -> Router<AppState> {
    Router::new().route("/ad-accounts", get(list_accounts))
}

async fn list_accounts(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<AdAccountSummary>>, AppError> {
    Ok(Json(ads::accounts(&state.db, organisation_id).await?))
}
