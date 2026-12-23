//! The versioned JSON API under `/api/v1`, used by the web app and open to
//! other systems.

mod ads;
mod channels;
mod connections;
mod contacts;
mod contracts;
mod discovery;
mod money;
mod planning;
mod tasks;
mod timeline;
mod videos;

use axum::body::Body;
use axum::extract::{FromRequest, FromRequestParts, RawPathParams, Request, State};
use axum::http::header;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::accounts::{self, Organisation};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::auth::session;
use crate::error::AppError;
use crate::storage::Object;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/me", get(me))
        .route(
            "/api/v1/session/active-organisation",
            put(switch_organisation),
        )
        .merge(connections::router())
        .merge(videos::worker_router())
        .nest(
            "/api/v1/organisations/{organisation_id}",
            planning::router()
                .merge(ads::router())
                .merge(channels::router())
                .merge(contacts::router())
                .merge(contracts::router())
                .merge(discovery::router())
                .merge(money::router())
                .merge(tasks::router())
                .merge(timeline::router())
                .merge(videos::router()),
        )
}

/// An MP4 file of the object store as a response.
fn mp4(video: Object) -> Response {
    (
        [
            (header::CONTENT_TYPE, "video/mp4".to_owned()),
            (header::CONTENT_LENGTH, video.size_bytes.to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(video.body)),
    )
        .into_response()
}

/// The organisation named in the request path, after checking that the
/// signed-in user is a member of it. Naming the organisation in every
/// request, instead of taking it from the session, keeps a browser tab
/// working in the organisation it shows when another tab switches.
/// Organisations the user is not a member of answer 404, so their ids
/// cannot be probed.
pub struct MemberOf(pub Uuid);

impl FromRequestParts<AppState> for MemberOf {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let session = CurrentSession::from_request_parts(parts, state).await?;
        let params = RawPathParams::from_request_parts(parts, state)
            .await
            .expect("organisation routes have path parameters");
        let raw_id = params
            .iter()
            .find_map(|(name, value)| (name == "organisation_id").then_some(value))
            .expect("organisation routes are nested under /organisations/{organisation_id}");
        let organisation_id: Uuid = raw_id.parse().map_err(|_| AppError::NotFound)?;
        if !accounts::is_member(&state.db, session.user_id, organisation_id).await? {
            return Err(AppError::NotFound);
        }
        Ok(Self(organisation_id))
    }
}

/// A JSON request body. A body that does not parse answers with the same
/// `{"error": ...}` shape as every other failure.
pub struct JsonBody<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for JsonBody<T> {
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppError> {
        let Json(value) = Json::<T>::from_request(request, state).await?;
        Ok(Self(value))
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
    JsonBody(body): JsonBody<SwitchOrganisation>,
) -> Result<Json<Me>, AppError> {
    if !session::set_active_organisation(&state.db, &current.token_hash, body.organisation_id)
        .await?
    {
        return Err(AppError::NotFound);
    }
    let me = load_me(&state, current.user_id, Some(body.organisation_id)).await?;
    Ok(Json(me))
}

/// The path of a single item, such as `/phases/{id}`.
#[derive(Deserialize)]
struct ItemPath {
    id: Uuid,
}
