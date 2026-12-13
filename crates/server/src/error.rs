use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::planning::PlanningError;

/// Errors a request handler can end with. Internal details are logged here
/// and never sent to the client.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not signed in")]
    Unauthenticated,
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Conflict(&'static str),
    #[error(transparent)]
    BadBody(#[from] JsonRejection),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body_text;
        let (status, message) = match &self {
            Self::Unauthenticated => (StatusCode::UNAUTHORIZED, "not signed in"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found"),
            Self::Conflict(message) => (StatusCode::CONFLICT, *message),
            Self::BadBody(rejection) => {
                body_text = rejection.body_text();
                (rejection.status(), body_text.as_str())
            }
            Self::Database(error) => {
                tracing::error!(%error, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<PlanningError> for AppError {
    fn from(error: PlanningError) -> Self {
        match error {
            PlanningError::NotFound => Self::NotFound,
            PlanningError::BrandNameTaken => {
                Self::Conflict("A brand with that name already exists.")
            }
            PlanningError::BrandHasCampaigns => {
                Self::Conflict("The brand still has campaigns. Move or delete them first.")
            }
            PlanningError::Database(error) => Self::Database(error),
        }
    }
}
