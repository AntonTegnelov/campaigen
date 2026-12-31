use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use uuid::Uuid;

use super::{ItemPath, JsonBody, MemberOf};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::channels::discord::{self, DiscordFiling, DiscordPaste, PastePreview};
use crate::channels::discord_servers::{self, DiscordPersonInput, DiscordServer};
use crate::channels::drafts::{self, MailDraft, MailDraftInput};
use crate::channels::inbox::{self, InboxItem};
use crate::channels::mail::{self, MailboxSummary};
use crate::channels::twitch::{self, TwitchAccountSummary};
use crate::channels::whispers::{self, WhisperDraft, WhisperDraftInput};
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
        .route("/mailboxes", get(list_mailboxes))
        .route("/twitch-accounts", get(list_twitch_accounts))
        .route(
            "/parties/{id}/discord-paste/preview",
            post(preview_discord_paste),
        )
        .route("/parties/{id}/discord-paste", post(file_discord_paste))
        .route(
            "/parties/{id}/discord-servers",
            get(discord_servers_of_party),
        )
        .route("/discord-servers/{id}", delete(disconnect_discord_server))
        .route(
            "/discord-servers/{id}/people/{user_id}",
            put(set_discord_person),
        )
        .route(
            "/parties/{id}/mail-drafts",
            get(drafts_of_party).post(create_draft),
        )
        .route("/mail-drafts/{id}", put(update_draft).delete(delete_draft))
        .route("/mail-drafts/{id}/send", post(send_draft))
        .route(
            "/parties/{id}/whisper-drafts",
            get(whispers_of_party).post(create_whisper),
        )
        .route(
            "/whisper-drafts/{id}",
            put(update_whisper).delete(delete_whisper),
        )
        .route("/whisper-drafts/{id}/send", post(send_whisper))
        .route("/inbox", get(inbox))
}

async fn inbox(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<InboxItem>>, AppError> {
    Ok(Json(
        inbox::of_organisation(&state.db, organisation_id).await?,
    ))
}

/// What filing a pasted Discord conversation on the party would file.
async fn preview_discord_paste(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
    JsonBody(paste): JsonBody<DiscordPaste>,
) -> Result<Json<PastePreview>, AppError> {
    Ok(Json(
        discord::preview(&state.db, organisation_id, party_id, &paste).await?,
    ))
}

/// Files previewed Discord messages on the party and answers with its
/// conversation.
async fn file_discord_paste(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
    JsonBody(filing): JsonBody<DiscordFiling>,
) -> Result<Json<Vec<Message>>, AppError> {
    discord::file(
        &state.db,
        organisation_id,
        party_id,
        session.user_id,
        &filing,
    )
    .await?;
    Ok(Json(
        channels::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

/// The Discord servers shared with a party and its conversation, which what
/// is written there is part of.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct DiscordServersAndConversation {
    pub servers: Vec<DiscordServer>,
    pub messages: Vec<Message>,
}

async fn discord_servers_and_conversation(
    state: &AppState,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Json<DiscordServersAndConversation>, AppError> {
    Ok(Json(DiscordServersAndConversation {
        servers: discord_servers::of_party(&state.db, organisation_id, party_id).await?,
        messages: channels::of_party(&state.db, organisation_id, party_id).await?,
    }))
}

async fn discord_servers_of_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
) -> Result<Json<Vec<DiscordServer>>, AppError> {
    Ok(Json(
        discord_servers::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

#[derive(serde::Deserialize)]
struct DiscordPersonPath {
    id: Uuid,
    user_id: String,
}

/// Says whether someone in a server is one of the organisation's own.
async fn set_discord_person(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(DiscordPersonPath { id, user_id }): Path<DiscordPersonPath>,
    JsonBody(input): JsonBody<DiscordPersonInput>,
) -> Result<Json<DiscordServersAndConversation>, AppError> {
    let party_id =
        discord_servers::set_person(&state.db, organisation_id, id, &user_id, input).await?;
    discord_servers_and_conversation(&state, organisation_id, party_id).await
}

/// Takes the bot out of a server and deletes what was read from it.
async fn disconnect_discord_server(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<DiscordServersAndConversation>, AppError> {
    let party_id =
        discord_servers::disconnect(&state.db, state.discord.as_ref(), organisation_id, id).await?;
    discord_servers_and_conversation(&state, organisation_id, party_id).await
}

async fn list_twitch_accounts(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<TwitchAccountSummary>>, AppError> {
    Ok(Json(twitch::accounts(&state.db, organisation_id).await?))
}

async fn list_mailboxes(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<MailboxSummary>>, AppError> {
    Ok(Json(mail::mailboxes(&state.db, organisation_id).await?))
}

/// A party's unsent drafts and its conversation, which a sent draft joins.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct DraftsAndConversation {
    pub drafts: Vec<MailDraft>,
    pub messages: Vec<Message>,
}

async fn drafts_of_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
) -> Result<Json<Vec<MailDraft>>, AppError> {
    Ok(Json(
        drafts::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

async fn create_draft(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<MailDraftInput>,
) -> Result<(StatusCode, Json<Vec<MailDraft>>), AppError> {
    drafts::create(
        &state.db,
        organisation_id,
        party_id,
        Some(session.user_id),
        &input,
    )
    .await?;
    let drafts = drafts::of_party(&state.db, organisation_id, party_id).await?;
    Ok((StatusCode::CREATED, Json(drafts)))
}

async fn update_draft(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<MailDraftInput>,
) -> Result<Json<Vec<MailDraft>>, AppError> {
    let party_id = drafts::update(&state.db, organisation_id, id, &input).await?;
    Ok(Json(
        drafts::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

async fn delete_draft(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<MailDraft>>, AppError> {
    let party_id = drafts::delete(&state.db, organisation_id, id).await?;
    Ok(Json(
        drafts::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

/// Approves a draft and sends it.
async fn send_draft(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<DraftsAndConversation>, AppError> {
    // Its own task, so a client that disconnects cannot cut the send short
    // between handing the mail to the provider and recording the outcome.
    let db = state.db.clone();
    let provider = Arc::clone(&state.mail);
    let party_id = tokio::spawn(async move {
        drafts::approve(&db, provider.as_ref(), organisation_id, id, session.user_id).await
    })
    .await
    .expect("sending a draft does not panic")?;
    Ok(Json(DraftsAndConversation {
        drafts: drafts::of_party(&state.db, organisation_id, party_id).await?,
        messages: channels::of_party(&state.db, organisation_id, party_id).await?,
    }))
}

/// A party's unsent whispers and its conversation, which a sent whisper
/// joins.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct WhispersAndConversation {
    pub whispers: Vec<WhisperDraft>,
    pub messages: Vec<Message>,
}

async fn whispers_of_party(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
) -> Result<Json<Vec<WhisperDraft>>, AppError> {
    Ok(Json(
        whispers::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

async fn create_whisper(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id: party_id }): Path<ItemPath>,
    JsonBody(input): JsonBody<WhisperDraftInput>,
) -> Result<(StatusCode, Json<Vec<WhisperDraft>>), AppError> {
    whispers::create(
        &state.db,
        organisation_id,
        party_id,
        Some(session.user_id),
        &input,
    )
    .await?;
    let whispers = whispers::of_party(&state.db, organisation_id, party_id).await?;
    Ok((StatusCode::CREATED, Json(whispers)))
}

async fn update_whisper(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<WhisperDraftInput>,
) -> Result<Json<Vec<WhisperDraft>>, AppError> {
    let party_id = whispers::update(&state.db, organisation_id, id, &input).await?;
    Ok(Json(
        whispers::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

async fn delete_whisper(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<WhisperDraft>>, AppError> {
    let party_id = whispers::delete(&state.db, organisation_id, id).await?;
    Ok(Json(
        whispers::of_party(&state.db, organisation_id, party_id).await?,
    ))
}

/// Approves a whisper and sends it.
async fn send_whisper(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<WhispersAndConversation>, AppError> {
    // Its own task, so a client that disconnects cannot cut the send short
    // between handing the whisper to Twitch and recording the outcome.
    let db = state.db.clone();
    let provider = Arc::clone(&state.twitch);
    let party_id = tokio::spawn(async move {
        whispers::approve(&db, provider.as_ref(), organisation_id, id, session.user_id).await
    })
    .await
    .expect("sending a whisper does not panic")?;
    Ok(Json(WhispersAndConversation {
        whispers: whispers::of_party(&state.db, organisation_id, party_id).await?,
        messages: channels::of_party(&state.db, organisation_id, party_id).await?,
    }))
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
