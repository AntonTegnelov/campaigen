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
mod stories;
mod tasks;
mod timeline;
mod videos;

use axum::body::Body;
use axum::extract::{FromRequest, FromRequestParts, RawPathParams, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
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
use crate::storage::{Object, Part};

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
                .merge(stories::router())
                .merge(tasks::router())
                .merge(timeline::router())
                .merge(videos::router()),
        )
}

/// The part of a file a request asks for in its `Range` header. Players ask
/// for parts to jump in a video, and Safari plays none without.
fn asked_part(headers: &HeaderMap) -> Part {
    headers
        .get(header::RANGE)
        .and_then(|range| range.to_str().ok())
        .and_then(part_in)
        .unwrap_or(Part::Whole)
}

/// The part a `Range` header names. Several at once, and what is no range,
/// may be answered with the whole file.
fn part_in(range: &str) -> Option<Part> {
    let (first, last) = range.strip_prefix("bytes=")?.split_once('-')?;
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        return last.parse().ok().map(Part::Last);
    }
    let first = first.parse().ok()?;
    if last.is_empty() {
        return Some(Part::From(first, None));
    }
    let last = last.parse().ok().filter(|last| first <= *last)?;
    Some(Part::From(first, Some(last)))
}

/// An MP4 video, or the part of it that was asked for, as a response.
fn mp4(video: Object, asked: Part) -> Response {
    played("video/mp4", video, asked)
}

/// What a player plays, or the part of it that was asked for, as a response.
fn played(content_type: &'static str, video: Object, asked: Part) -> Response {
    let size = video.size_bytes;
    let common = [
        (header::CONTENT_TYPE, content_type),
        (header::ACCEPT_RANGES, "bytes"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    if asked != Part::Whole && video.length == 0 {
        let range = [(header::CONTENT_RANGE, format!("bytes */{size}"))];
        return (StatusCode::RANGE_NOT_SATISFIABLE, range).into_response();
    }
    let length = [(header::CONTENT_LENGTH, video.length.to_string())];
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(video.body));
    if asked == Part::Whole {
        return (common, length, body).into_response();
    }
    let last = video.from + video.length - 1;
    let range = [(
        header::CONTENT_RANGE,
        format!("bytes {}-{last}/{size}", video.from),
    )];
    (StatusCode::PARTIAL_CONTENT, common, length, range, body).into_response()
}

/// The moment a picture is asked for from, in milliseconds.
#[derive(Deserialize)]
struct AtQuery {
    at: i64,
}

/// A picture of a moment in a video as a response. That moment never
/// changes, so a browser may keep it.
fn jpeg(taken: Vec<u8>) -> Response {
    picture("image/jpeg", taken)
}

/// A picture that never changes, so a browser may keep it.
fn picture(content_type: &'static str, file: Vec<u8>) -> Response {
    let headers = [
        (header::CONTENT_TYPE, content_type),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
    ];
    (headers, file).into_response()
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

#[cfg(test)]
mod tests {
    use super::{Part, part_in};

    #[test]
    fn a_range_is_read_as_players_write_it() {
        for (range, part) in [
            ("bytes=0-1", Some(Part::From(0, Some(1)))),
            ("bytes=500-", Some(Part::From(500, None))),
            ("bytes=-200", Some(Part::Last(200))),
            ("bytes=0-1,5-6", None),
            ("bytes=5-4", None),
            ("bytes=-", None),
            ("bytes=a-b", None),
            ("lines=0-1", None),
        ] {
            assert_eq!(part_in(range), part, "{range}");
        }
    }
}
