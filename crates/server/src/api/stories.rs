use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use campaigen_graphics::{MOVING_MS, Shape};
use campaigen_worker_api::graphics::Graphic;
use serde::Deserialize;
use uuid::Uuid;

use super::{AtQuery, ItemPath, JsonBody, MemberOf, jpeg};
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::error::AppError;
use crate::video::films::{self, FilmInput};
use crate::video::moments::{self, MomentBoard, MomentDecision, MomentsError};
use crate::video::plans::{self, PartInput, PartOrder, PlanBoard, PlanInput, PlansError};
use crate::video::shorts::{self, Accepted, ShortAcceptance, ShortsError};
use crate::video::stories::{self, Story, StoryInput};

/// Routes relative to `/api/v1/organisations/{organisation_id}`. Every
/// change answers with the refreshed stories, or moments or plan of
/// the story.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/stories", get(list_stories).post(add_story))
        .route("/stories/{id}", put(update_story).delete(delete_story))
        .route("/stories/{id}/preparation", post(prepare_story))
        .route(
            "/stories/{id}/moments",
            get(moment_board).post(search_moments),
        )
        .route("/story-moments/{id}/decision", put(decide_moment))
        .route("/stories/{id}/plan", get(plan_board).post(plan_story))
        .route("/stories/{id}/plan/order", put(reorder_parts))
        .route("/stories/{id}/parts", post(add_part))
        .route("/stories/{id}/film", post(render_film))
        .route("/story-films/{id}/acceptance", put(accept_film))
        .route("/story-parts/{id}", put(update_part).delete(delete_part))
        .route("/video-sources/{id}/frame", get(video_frame))
        .route("/graphic", get(graphic_picture))
}

async fn fresh(state: &AppState, organisation_id: Uuid) -> Result<Json<Vec<Story>>, AppError> {
    Ok(Json(stories::list(&state.db, organisation_id).await?))
}

async fn list_stories(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
) -> Result<Json<Vec<Story>>, AppError> {
    fresh(&state, organisation_id).await
}

async fn add_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    JsonBody(input): JsonBody<StoryInput>,
) -> Result<(StatusCode, Json<Vec<Story>>), AppError> {
    stories::add(&state.db, organisation_id, &input).await?;
    Ok((StatusCode::CREATED, fresh(&state, organisation_id).await?))
}

async fn update_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<StoryInput>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::update(&state.db, organisation_id, id, &input).await?;
    fresh(&state, organisation_id).await
}

async fn delete_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::delete(&state.db, organisation_id, id).await?;
    fresh(&state, organisation_id).await
}

async fn moment_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<MomentBoard>, AppError> {
    Ok(Json(moments::board(&state.db, organisation_id, id).await?))
}

/// Has the story's footage gone through, and answers with its moments.
async fn search_moments(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<MomentBoard>, AppError> {
    if !state.has_language_model {
        return Err(MomentsError::NoReader.into());
    }
    moments::search(&state.db, organisation_id, id).await?;
    Ok(Json(moments::board(&state.db, organisation_id, id).await?))
}

async fn decide_moment(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(decision): JsonBody<MomentDecision>,
) -> Result<Json<MomentBoard>, AppError> {
    let story_id = moments::decide(&state.db, organisation_id, id, decision).await?;
    Ok(Json(
        moments::board(&state.db, organisation_id, story_id).await?,
    ))
}

async fn fresh_plan(
    state: &AppState,
    organisation_id: Uuid,
    story_id: Uuid,
) -> Result<Json<PlanBoard>, AppError> {
    Ok(Json(
        plans::board(&state.db, organisation_id, story_id).await?,
    ))
}

async fn plan_board(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<PlanBoard>, AppError> {
    fresh_plan(&state, organisation_id, id).await
}

async fn plan_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PlanInput>,
) -> Result<Json<PlanBoard>, AppError> {
    if !state.has_language_model {
        return Err(PlansError::NoEditor.into());
    }
    plans::ask(&state.db, organisation_id, id, &input.comment).await?;
    fresh_plan(&state, organisation_id, id).await
}

async fn reorder_parts(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(order): JsonBody<PartOrder>,
) -> Result<Json<PlanBoard>, AppError> {
    plans::reorder(&state.db, organisation_id, id, &order).await?;
    fresh_plan(&state, organisation_id, id).await
}

async fn add_part(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PartInput>,
) -> Result<(StatusCode, Json<PlanBoard>), AppError> {
    plans::add_part(&state.db, organisation_id, id, &input).await?;
    let plan = fresh_plan(&state, organisation_id, id).await?;
    Ok((StatusCode::CREATED, plan))
}

async fn update_part(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<PartInput>,
) -> Result<Json<PlanBoard>, AppError> {
    let story_id = plans::update_part(&state.db, organisation_id, id, &input).await?;
    fresh_plan(&state, organisation_id, story_id).await
}

async fn delete_part(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<PlanBoard>, AppError> {
    let story_id = plans::delete_part(&state.db, organisation_id, id).await?;
    fresh_plan(&state, organisation_id, story_id).await
}

/// Has the story rendered from its plan, and answers with the plan.
async fn render_film(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(input): JsonBody<FilmInput>,
) -> Result<Json<PlanBoard>, AppError> {
    films::ask(&state.db, organisation_id, id, input).await?;
    fresh_plan(&state, organisation_id, id).await
}

async fn accept_film(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    session: CurrentSession,
    Path(ItemPath { id }): Path<ItemPath>,
    JsonBody(acceptance): JsonBody<ShortAcceptance>,
) -> Result<Json<PlanBoard>, AppError> {
    let accepted =
        shorts::accept(&state.db, organisation_id, id, session.user_id, acceptance).await?;
    let Accepted::OfStory(story_id) = accepted else {
        return Err(ShortsError::NotFound.into());
    };
    fresh_plan(&state, organisation_id, story_id).await
}

/// How wide the picture of a graphic on a page is.
const GRAPHIC_WIDTH: u32 = 960;

#[derive(Deserialize)]
struct GraphicQuery {
    /// The graphic as JSON.
    of: String,
}

/// A graphic as it looks once it stands still. What it shows is all in the
/// address, but how it is drawn may change, so a browser keeps it only for a
/// while.
async fn graphic_picture(
    MemberOf(_): MemberOf,
    Query(query): Query<GraphicQuery>,
) -> Result<Response, AppError> {
    let graphic: Graphic =
        serde_json::from_str(&query.of).map_err(|_| PlansError::InvalidGraphic)?;
    plans::check_graphic(&graphic)?;
    let png = tokio::task::spawn_blocking(move || {
        campaigen_graphics::paint(&graphic, Shape::Wide, MOVING_MS, GRAPHIC_WIDTH).png()
    })
    .await
    .expect("painting a graphic that can be drawn does not panic");
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, max-age=300"),
    ];
    Ok((headers, png).into_response())
}

/// A frame of a video from the moment asked for.
async fn video_frame(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
    Query(query): Query<AtQuery>,
) -> Result<Response, AppError> {
    Ok(jpeg(
        moments::frame(&state.db, organisation_id, id, query.at).await?,
    ))
}

/// Has what could not be done with the story's videos tried again.
async fn prepare_story(
    State(state): State<AppState>,
    MemberOf(organisation_id): MemberOf,
    Path(ItemPath { id }): Path<ItemPath>,
) -> Result<Json<Vec<Story>>, AppError> {
    stories::prepare(&state.db, organisation_id, id).await?;
    fresh(&state, organisation_id).await
}
