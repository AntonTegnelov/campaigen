//! The versioned JSON API under `/api/v1`, used by the web app and open to
//! other systems.

mod planning;

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::accounts::{self, Organisation};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::auth::session;
use crate::error::AppError;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/me", get(me))
        .route(
            "/api/v1/session/active-organisation",
            put(switch_organisation),
        )
        .merge(planning::router())
}

/// The organisation the signed-in user is working in. Extracting it fails
/// when there is no session, or when the user has lost every membership.
pub struct ActiveOrganisation(pub Uuid);

impl FromRequestParts<AppState> for ActiveOrganisation {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let session = CurrentSession::from_request_parts(parts, state).await?;
        session
            .active_organisation_id
            .map(Self)
            .ok_or(AppError::NoActiveOrganisation)
    }
}

/// The signed-in user and the organisations they can switch between.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Me {
    pub email: String,
    pub organisations: Vec<Organisation>,
    /// `None` only when the user has lost every membership since signing in.
    pub active_organisation_id: Option<Uuid>,
}

async fn load_me(state: &AppState, user_id: Uuid, active: Option<Uuid>) -> Result<Me, AppError> {
    Ok(Me {
        email: accounts::email_of(&state.db, user_id).await?,
        organisations: accounts::organisations_of(&state.db, user_id).await?,
        active_organisation_id: active,
    })
}

async fn me(State(state): State<AppState>, current: CurrentSession) -> Result<Json<Me>, AppError> {
    let me = load_me(&state, current.user_id, current.active_organisation_id).await?;
    Ok(Json(me))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SwitchOrganisation {
    pub organisation_id: Uuid,
}

/// Makes another of the user's organisations the active one. Answers 404 for
/// an organisation the user is not a member of, so ids of other
/// organisations cannot be probed.
async fn switch_organisation(
    State(state): State<AppState>,
    current: CurrentSession,
    Json(body): Json<SwitchOrganisation>,
) -> Result<Json<Me>, AppError> {
    if !session::set_active_organisation(&state.db, &current.token_hash, body.organisation_id)
        .await?
    {
        return Err(AppError::NotFound);
    }
    let me = load_me(&state, current.user_id, Some(body.organisation_id)).await?;
    Ok(Json(me))
}
