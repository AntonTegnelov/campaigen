use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::channels::{self, Message, MessageInput};
use crate::error::AppError;

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the party's refreshed messages.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/parties/{id}/messages",
            get(messages_of_party).post(log_message),
        )
        .route("/messages/{id}", delete(delete_message))
}

async fn messages_of_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
) -> Result<Json<Vec<Message>>, AppError> {
    Ok(Json(
        channels::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

async fn log_message(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<MessageInput>,
) -> Result<(StatusCode, Json<Vec<Message>>), AppError> {
    channels::log(
        &state.db,
        organisation_id,
        party_id,
        session.user_id,
        &input,
    )
    .await?;
    let messages = channels::of_party(&state.db, organisation_id, party_id).await?;
    Ok((StatusCode::CREATED, Json(messages)))
}

async fn delete_message(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Message>>, AppError> {
    let party_id = channels::delete(&state.db, organisation_id, id).await?;
    Ok(Json(
        channels::of_party(&state.db, organisation_id, party_id).await?,
    ))
}
