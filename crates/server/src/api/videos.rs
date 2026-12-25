use std::path::PathBuf;

use axum::body::Body;
use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use campaigen_worker_api::{CLAIM_PATH, NewSource, RegisteredSource, Report, SOURCES_PATH};
use futures_util::TryStreamExt;
use serde::Deserialize;
use tokio_util::io::StreamReader;
use uuid::Uuid;

use super::{AtQuery, ItemPath, JsonBody, MemberOf, asked_part, jpeg, mp4, played};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::error::AppError;
use crate::storage::{Object, Part};
use crate::video::corrections::{self, LineCorrection};
use crate::video::cuts::{self, CutBoard, CutDecision, CutInput, CutsError};
use crate::video::guides::{self, GuideInput};
use crate::video::jobs;
use crate::video::narrated::{self, NarratedInput};
use crate::video::narrations::{self, Narration, NarrationInput};
use crate::video::previews;
use crate::video::readings;
use crate::video::shorts::{self, Accepted, ShortAcceptance, ShortInput, ShortsError};
use crate::video::sources::{self, VideoSource};
use crate::video::stills;
use crate::video::takes::{self, NewTake, TakesError};
use crate::video::transcripts::{self, TranscriptInput, TranscriptLine, TranscriptPage};
use crate::video::workers::{self, AddedWorker, CurrentWorker, WorkerInput, WorkerSummary};

/// How large the form with a take is at most: its sound, which has a limit of
/// its own, its script and what is around them.
const MAX_TAKE_FORM_BYTES: usize = 41_000_000;

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed workers, videos, or cuts or narrations of
/// the video.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/workers", get(list_workers).post(add_worker))
        .route("/workers/{id}", delete(remove_worker))
        .route("/workers/{id}/check", post(check_worker))
        .route("/video-sources", get(list_sources))
        .route("/video-sources/{id}", delete(delete_source))
        .route(
            "/video-sources/{id}/transcript",
            get(read_transcript).post(start_transcript),
        )
        .route("/video-sources/{id}/cuts", get(cut_board).post(search_cuts))
        .route("/video-sources/{id}/transcript/line", put(correct_line))
        .route(
            "/video-sources/{id}/narrations",
            get(narrations_of_source).post(add_narration),
        )
        .route(
            "/narrations/{id}",
            put(update_narration).delete(delete_narration),
        )
        .route("/narrations/{id}/preview", post(ask_for_preview))
        .route("/narrations/{id}/video", post(narrate))
        .route("/narrated-videos/{id}/acceptance", put(accept_narrated))
        .route("/narration-previews/{id}", get(preview_video))
        .route(
            "/narrations/{id}/takes",
            post(add_take).layer(DefaultBodyLimit::max(MAX_TAKE_FORM_BYTES)),
        )
        .route("/narration-takes/{id}", get(take_sound).delete(delete_take))
        .route("/narration-takes/{id}/choice", put(choose_take))
        .route(
            "/narrations/{id}/guide",
            get(guide_sound).post(ask_for_guide),
        )
        .route("/video-cuts/{id}", put(update_cut))
        .route("/video-cuts/{id}/lines", get(lines_of_cut))
        .route("/video-cuts/{id}/decision", put(decide_cut))
        .route("/video-cuts/{id}/still", get(cut_still))
        .route("/video-sources/{id}/stills", post(ask_for_stills))
        .route("/video-cuts/{id}/short", post(render_short))
        .route("/video-shorts/{id}", get(short_video))
        .route("/video-shorts/{id}/acceptance", put(accept_short))
}

/// The routes of the workers themselves, which sign in with their token.
pub fn worker_router() -> Router<AppState> {
    Router::new()
        .route(CLAIM_PATH, post(claim))
        .route(SOURCES_PATH, get(sources_of_worker).post(register_source))
        .route("/api/worker/v1/claims/{claim_id}", post(report))
        .route("/api/worker/v1/claims/{claim_id}/short", put(receive_short))
        .route(
            "/api/worker/v1/claims/{claim_id}/preview",
            put(receive_preview),
        )
        .route("/api/worker/v1/claims/{claim_id}/take", get(fetch_take))
        .route("/api/worker/v1/claims/{claim_id}/clip", get(fetch_clip))
}

async fn list_workers(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<WorkerSummary>>, AppError> {
    Ok(Json(workers::list(&state.db, organisation_id).await?))
}

async fn add_worker(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    JsonBody(input): JsonBody<WorkerInput>,
) -> Result<(StatusCode, Json<AddedWorker>), AppError> {
    let token = workers::add(&state.db, organisation_id, session.user_id, &input.name).await?;
    let workers = workers::list(&state.db, organisation_id).await?;
    Ok((StatusCode::CREATED, Json(AddedWorker { token, workers })))
}

async fn remove_worker(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<WorkerSummary>>, AppError> {
    workers::remove(&state.db, organisation_id, id).await?;
    Ok(Json(workers::list(&state.db, organisation_id).await?))
}

async fn check_worker(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<WorkerSummary>>, AppError> {
    workers::check(&state.db, organisation_id, id).await?;
    Ok(Json(workers::list(&state.db, organisation_id).await?))
}

async fn claim(State(state): State<AppState>, worker: CurrentWorker) -> Result<Response, AppError> {
    Ok(match jobs::claim(&state.db, worker).await? {
        Some(job) => Json(job).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

async fn report(
    State(state): State<AppState>,
    worker: CurrentWorker,
    Path(claim_id): Path<Uuid>,
    JsonBody(said): JsonBody<Report>,
) -> Result<StatusCode, AppError> {
    jobs::report(&state.db, worker, claim_id, said).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn receive_short(
    State(state): State<AppState>,
    worker: CurrentWorker,
    Path(claim_id): Path<Uuid>,
    body: Body,
) -> Result<StatusCode, AppError> {
    let upload = StreamReader::new(body.into_data_stream().map_err(std::io::Error::other));
    let store = state.store.as_ref();
    shorts::receive(&state.db, store, &uploads_dir(), worker, claim_id, upload).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn receive_preview(
    State(state): State<AppState>,
    worker: CurrentWorker,
    Path(claim_id): Path<Uuid>,
    body: Body,
) -> Result<StatusCode, AppError> {
    let upload = StreamReader::new(body.into_data_stream().map_err(std::io::Error::other));
    let store = state.store.as_ref();
    previews::receive(&state.db, store, &uploads_dir(), worker, claim_id, upload).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where uploads wait until all of them has arrived.
fn uploads_dir() -> PathBuf {
    std::env::temp_dir().join("campaigen-uploads")
}

async fn fetch_take(
    State(state): State<AppState>,
    worker: CurrentWorker,
    Path(claim_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let take = takes::fetch(&state.db, state.store.as_ref(), worker, claim_id).await?;
    Ok(played("application/octet-stream", take, Part::Whole))
}

async fn fetch_clip(
    State(state): State<AppState>,
    worker: CurrentWorker,
    Path(claim_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let clip = readings::fetch(&state.db, state.store.as_ref(), worker, claim_id).await?;
    Ok(mp4(clip, Part::Whole))
}

async fn list_sources(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<VideoSource>>, AppError> {
    Ok(Json(sources::list(&state.db, organisation_id).await?))
}

async fn delete_source(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<VideoSource>>, AppError> {
    sources::delete(&state.db, organisation_id, id).await?;
    Ok(Json(sources::list(&state.db, organisation_id).await?))
}

async fn sources_of_worker(
    State(state): State<AppState>,
    worker: CurrentWorker,
) -> Result<Json<Vec<Uuid>>, AppError> {
    Ok(Json(sources::of_worker(&state.db, worker).await?))
}

async fn register_source(
    State(state): State<AppState>,
    worker: CurrentWorker,
    JsonBody(source): JsonBody<NewSource>,
) -> Result<Json<RegisteredSource>, AppError> {
    let id = sources::register(&state.db, worker, &source).await?;
    Ok(Json(RegisteredSource { id }))
}

async fn start_transcript(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<TranscriptInput>,
) -> Result<Json<Vec<VideoSource>>, AppError> {
    transcripts::start(&state.db, organisation_id, id, &input.language).await?;
    Ok(Json(sources::list(&state.db, organisation_id).await?))
}

#[derive(Deserialize)]
struct TranscriptQuery {
    #[serde(default)]
    from_ms: i64,
    #[serde(default)]
    search: String,
}

async fn read_transcript(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<TranscriptQuery>,
) -> Result<Json<TranscriptPage>, AppError> {
    Ok(Json(
        transcripts::read(
            &state.db,
            organisation_id,
            id,
            query.from_ms,
            query.search.trim(),
        )
        .await?,
    ))
}

async fn narrations_of_source(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Narration>>, AppError> {
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, id).await?,
    ))
}

async fn add_narration(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<NarrationInput>,
) -> Result<(StatusCode, Json<Vec<Narration>>), AppError> {
    narrations::add(&state.db, organisation_id, id, &input).await?;
    Ok((
        StatusCode::CREATED,
        Json(narrations::of_source(&state.db, organisation_id, id).await?),
    ))
}

async fn update_narration(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<NarrationInput>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = narrations::update(&state.db, organisation_id, id, &input).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

async fn delete_narration(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = narrations::delete(&state.db, organisation_id, id).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

/// Has a narration's script read aloud, and answers with the video's
/// narrations.
async fn ask_for_guide(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<GuideInput>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = guides::ask(&state.db, organisation_id, id, &input.language).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

/// The script read aloud. It changes with the script, so no browser keeps
/// it.
async fn guide_sound(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let part = asked_part(&headers);
    let sound = guides::sound(&state.db, organisation_id, id).await?;
    let fresh = [(header::CACHE_CONTROL, "no-store")];
    Ok((fresh, played("audio/mp4", Object::of(sound, part), part)).into_response())
}

/// Has a narration's preview made, and answers with the video's narrations.
async fn ask_for_preview(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = previews::ask(&state.db, organisation_id, id).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

/// Has a narration's take laid over its video, and answers with the video's
/// narrations.
async fn narrate(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<NarratedInput>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = narrated::ask(&state.db, organisation_id, id, input).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

async fn accept_narrated(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(acceptance): JsonBody<ShortAcceptance>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let accepted =
        shorts::accept(&state.db, organisation_id, id, session.user_id, acceptance).await?;
    let Accepted::OfVideo(source_id) = accepted else {
        return Err(ShortsError::NotFound.into());
    };
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

async fn preview_video(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let part = asked_part(&headers);
    let video = previews::open(&state.db, state.store.as_ref(), organisation_id, id, part).await?;
    Ok(mp4(video, part))
}

#[derive(Deserialize)]
struct TakeQuery {
    /// How much was recorded before the video started.
    offset_ms: i32,
}

/// Keeps a recording as a take, and answers with the video's narrations. The
/// form has the `script` it was read from, and then the `sound`.
async fn add_take(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<TakeQuery>,
    mut form: Multipart,
) -> Result<(StatusCode, Json<Vec<Narration>>), AppError> {
    let script = next_field(&mut form, "script").await?;
    let script = script.text().await.map_err(|_| TakesError::Incomplete)?;
    let take = NewTake {
        offset_ms: query.offset_ms,
        script: script.try_into().map_err(|_| TakesError::Incomplete)?,
    };
    let sound = next_field(&mut form, "sound").await?;
    let source_id = takes::add(
        &state.db,
        state.store.as_ref(),
        &uploads_dir(),
        (organisation_id, id, session.user_id),
        &take,
        StreamReader::new(sound.map_err(std::io::Error::other)),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(narrations::of_source(&state.db, organisation_id, source_id).await?),
    ))
}

/// The next field of a form, which has to have this name.
async fn next_field<'a>(form: &'a mut Multipart, name: &str) -> Result<Field<'a>, TakesError> {
    form.next_field()
        .await
        .ok()
        .flatten()
        .filter(|field| field.name() == Some(name))
        .ok_or(TakesError::Incomplete)
}

async fn take_sound(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let part = asked_part(&headers);
    let store = state.store.as_ref();
    let (content_type, take) = takes::open(&state.db, store, organisation_id, id, part).await?;
    Ok(played(content_type, take, part))
}

async fn choose_take(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = takes::choose(&state.db, organisation_id, id).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

async fn delete_take(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Narration>>, AppError> {
    let source_id = takes::delete(&state.db, organisation_id, id).await?;
    Ok(Json(
        narrations::of_source(&state.db, organisation_id, source_id).await?,
    ))
}

async fn cut_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CutBoard>, AppError> {
    Ok(Json(cuts::board(&state.db, organisation_id, id).await?))
}

async fn search_cuts(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CutBoard>, AppError> {
    if !state.has_language_model {
        return Err(CutsError::NoFinder.into());
    }
    cuts::search(&state.db, organisation_id, id).await?;
    Ok(Json(cuts::board(&state.db, organisation_id, id).await?))
}

async fn update_cut(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<CutInput>,
) -> Result<Json<CutBoard>, AppError> {
    let source_id = cuts::update(&state.db, organisation_id, id, &input).await?;
    Ok(Json(
        cuts::board(&state.db, organisation_id, source_id).await?,
    ))
}

async fn decide_cut(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(decision): JsonBody<CutDecision>,
) -> Result<Json<CutBoard>, AppError> {
    let source_id = cuts::decide(
        &state.db,
        organisation_id,
        id,
        session.user_id,
        decision.status,
    )
    .await?;
    Ok(Json(
        cuts::board(&state.db, organisation_id, source_id).await?,
    ))
}

async fn ask_for_stills(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<CutBoard>, AppError> {
    stills::ask_again(&state.db, organisation_id, id).await?;
    Ok(Json(cuts::board(&state.db, organisation_id, id).await?))
}

/// A cut's still frame from the moment asked for.
async fn cut_still(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<AtQuery>,
) -> Result<Response, AppError> {
    Ok(jpeg(
        stills::read(&state.db, organisation_id, id, query.at).await?,
    ))
}

async fn render_short(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<ShortInput>,
) -> Result<Json<CutBoard>, AppError> {
    let source_id = shorts::ask(&state.db, organisation_id, id, input).await?;
    Ok(Json(
        cuts::board(&state.db, organisation_id, source_id).await?,
    ))
}

async fn accept_short(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(acceptance): JsonBody<ShortAcceptance>,
) -> Result<Json<CutBoard>, AppError> {
    let accepted =
        shorts::accept(&state.db, organisation_id, id, session.user_id, acceptance).await?;
    let Accepted::OfVideo(source_id) = accepted else {
        return Err(ShortsError::NotFound.into());
    };
    Ok(Json(
        cuts::board(&state.db, organisation_id, source_id).await?,
    ))
}

/// A rendered short's video.
async fn short_video(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let part = asked_part(&headers);
    let video = shorts::open(&state.db, state.store.as_ref(), organisation_id, id, part).await?;
    Ok(mp4(video, part))
}

async fn lines_of_cut(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<TranscriptLine>>, AppError> {
    Ok(Json(
        corrections::lines_of_cut(&state.db, organisation_id, id).await?,
    ))
}

/// Answers with the line as it is now; null when it was left without words.
async fn correct_line(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(correction): JsonBody<LineCorrection>,
) -> Result<Json<Option<TranscriptLine>>, AppError> {
    Ok(Json(
        corrections::correct(&state.db, organisation_id, id, &correction).await?,
    ))
}
