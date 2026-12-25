//! A story's edit plan: its parts in order, each a stretch of footage at
//! some speed or a graphic, with a line over it. A language model proposes
//! it from the moments that were noted; its answer is checked here. A
//! member moves, changes and removes parts, and what they changed stays
//! when another plan is proposed.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use campaigen_worker_api::graphics::Graphic;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::moments::StoryBrief;
use super::narrations;
use crate::agents::AgentError;
use crate::text::Note;

/// How long a part is shown.
const SHOWN_MS: std::ops::RangeInclusive<i64> = 500..=60_000;

/// How many times faster footage is shown at most.
const MAX_SPEED: u32 = 5_000;

/// How many parts a story has at most.
const MAX_PARTS: usize = 80;

/// How long a line is at most, in characters.
const MAX_LINE_CHARS: usize = 300;

/// How often the server looks for plans that wait.
const CHECK_PERIOD: Duration = Duration::from_secs(5);

/// What a part shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum PartContent {
    /// A stretch of one of the story's videos, some whole number of times
    /// faster than it was filmed.
    Footage {
        video_id: Uuid,
        #[ts(type = "number")]
        from_ms: i64,
        #[ts(type = "number")]
        to_ms: i64,
        speed: u32,
    },
    Graphic {
        graphic: Graphic,
        #[ts(type = "number")]
        duration_ms: i64,
    },
}

impl PartContent {
    /// How long it is shown.
    fn shown_ms(&self) -> i64 {
        match self {
            Self::Footage {
                from_ms,
                to_ms,
                speed,
                ..
            } => to_ms.saturating_sub(*from_ms) / i64::from((*speed).max(1)),
            Self::Graphic { duration_ms, .. } => *duration_ms,
        }
    }

    fn video_id(&self) -> Option<Uuid> {
        match self {
            Self::Footage { video_id, .. } => Some(*video_id),
            Self::Graphic { .. } => None,
        }
    }
}

/// A moment a plan can use, by its place in the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsableMoment {
    pub video_id: Uuid,
    pub video: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub what: String,
    pub worth: i32,
}

/// A part a member made or changed, by its place in the request.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptPart {
    pub id: Uuid,
    pub content: PartContent,
    pub line: String,
}

/// What a plan is made from.
#[derive(Debug, Clone, Copy)]
pub struct PlanRequest<'a> {
    pub brief: &'a StoryBrief,
    pub moments: &'a [UsableMoment],
    pub kept: &'a [KeptPart],
    /// What the member asked to be different; may be empty.
    pub comment: &'a str,
}

/// A part of a proposed plan.
#[derive(Debug, Clone, PartialEq)]
pub enum PlannedPart {
    /// One the member changed, as it is.
    Kept(usize),
    /// A stretch of a moment.
    Moment {
        moment: usize,
        from_ms: i64,
        to_ms: i64,
        speed: u32,
        line: String,
    },
    Graphic {
        graphic: Graphic,
        duration_ms: i64,
        line: String,
    },
}

pub type PlanFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<PlannedPart>, AgentError>> + Send + 'a>>;

pub trait StoryEditor: Send + Sync {
    /// The story's parts in order. Every kept part is among them once.
    fn plan<'a>(&'a self, request: PlanRequest<'a>) -> PlanFuture<'a>;
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct StoryPart {
    pub id: Uuid,
    pub content: PartContent,
    /// What is said or written over it; may be empty.
    pub line: String,
    /// Whether a member made or changed it.
    pub edited: bool,
    /// How long it is shown.
    #[ts(type = "number")]
    pub shown_ms: i64,
    /// About how long its line takes to say.
    #[ts(type = "number")]
    pub line_ms: i64,
    /// When the frame in the middle of its footage is from.
    #[ts(type = "number | null")]
    pub frame_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum PlanState {
    /// Nobody asked for one.
    Unplanned,
    Working,
    Finished,
    Stopped {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct PlanBoard {
    pub state: PlanState,
    pub parts: Vec<StoryPart>,
    /// How long all of it is shown, and how long it should be.
    #[ts(type = "number")]
    pub shown_ms: i64,
    #[ts(type = "number")]
    pub length_ms: i64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PlanInput {
    /// What should be different from the plan there is; may be empty.
    #[ts(as = "String")]
    pub comment: Note,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PartInput {
    pub content: PartContent,
    pub line: String,
}

/// Every part of the story, in the order they are to be in.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PartOrder {
    pub part_ids: Vec<Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlansError {
    #[error("not found")]
    NotFound,
    #[error("this server has no language model to plan stories with")]
    NoEditor,
    #[error("no moment is there to use; go through the footage first")]
    NoMoments,
    #[error("a plan is being made")]
    AlreadyWorking,
    #[error(
        "footage is a stretch of one of the story's videos, shown for half a second to a minute"
    )]
    InvalidFootage,
    #[error(
        "a graphic is shown for half a second to a minute, and its texts have at most 60 characters"
    )]
    InvalidGraphic,
    #[error("a line has at most {MAX_LINE_CHARS} characters")]
    InvalidLine,
    #[error("a story has at most {MAX_PARTS} parts")]
    TooManyParts,
    /// Somebody added or removed one meanwhile.
    #[error("the parts are others than were moved")]
    OtherParts,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has a plan proposed. Parts a member changed stay, and the others are
/// replaced once it is there.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
    comment: &Note,
) -> Result<(), PlansError> {
    let story = sqlx::query!(
        r#"select exists (select 1 from story_moments m
                          where m.story_id = y.id and not m.struck) as "moments!"
           from stories y where y.organisation_id = $1 and y.id = $2"#,
        organisation_id,
        story_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlansError::NotFound)?;
    if !story.moments {
        return Err(PlansError::NoMoments);
    }
    let asked = sqlx::query!(
        "insert into story_plans (story_id, comment) values ($1, $2)
         on conflict (story_id) do update
         set status = 'waiting', failure = null, comment = excluded.comment, asked_at = now()
         where story_plans.status <> 'waiting'",
        story_id,
        comment.as_str()
    )
    .execute(db)
    .await?;
    if asked.rows_affected() == 0 {
        return Err(PlansError::AlreadyWorking);
    }
    Ok(())
}

/// A story's plan.
pub async fn board(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
) -> Result<PlanBoard, PlansError> {
    let story = sqlx::query!(
        r#"select y.length_ms, p.status as "status?", p.failure as "failure?"
           from stories y left join story_plans p on p.story_id = y.id
           where y.organisation_id = $1 and y.id = $2"#,
        organisation_id,
        story_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlansError::NotFound)?;
    let rows = sqlx::query!(
        r#"select p.id, p.content as "content: Json<PartContent>", p.line, p.edited,
                  f.at_ms as "frame_at_ms?"
           from story_parts p
           left join lateral (select at_ms from source_frames
                              where source_id = p.source_id
                              order by abs(at_ms - ((p.content->>'from_ms')::bigint
                                                    + (p.content->>'to_ms')::bigint) / 2), at_ms
                              limit 1) f on true
           where p.story_id = $1 order by p.position"#,
        story_id
    )
    .fetch_all(db)
    .await?;
    let parts: Vec<StoryPart> = rows
        .into_iter()
        .map(|row| {
            let content = row.content.0;
            StoryPart {
                id: row.id,
                shown_ms: content.shown_ms(),
                line_ms: narrations::estimate(&row.line).1,
                content,
                line: row.line,
                edited: row.edited,
                frame_at_ms: row.frame_at_ms,
            }
        })
        .collect();
    let state = match (story.status.as_deref(), story.failure) {
        (None, _) => PlanState::Unplanned,
        (Some("waiting"), _) => PlanState::Working,
        (_, Some(reason)) => PlanState::Stopped { reason },
        (_, None) => PlanState::Finished,
    };
    Ok(PlanBoard {
        state,
        shown_ms: parts.iter().map(|part| part.shown_ms).sum(),
        length_ms: story.length_ms,
        parts,
    })
}

/// Whether a part can be: its footage in one of the story's videos, its
/// graphic one that can be drawn, its line short enough.
async fn check(
    db: &mut PgConnection,
    story_id: Uuid,
    content: &PartContent,
    line: &str,
) -> Result<(), PlansError> {
    if !is_line(line) {
        return Err(PlansError::InvalidLine);
    }
    match content {
        PartContent::Graphic { graphic, .. } => {
            if !graphic.can_be_drawn() || !SHOWN_MS.contains(&content.shown_ms()) {
                return Err(PlansError::InvalidGraphic);
            }
        }
        PartContent::Footage {
            video_id,
            from_ms,
            to_ms,
            speed,
        } => {
            let there = sqlx::query_scalar!(
                r#"select exists (select 1 from story_videos v
                                  join video_sources s on s.id = v.source_id
                                  where v.story_id = $1 and s.id = $2
                                    and s.duration_ms >= $3) as "there!""#,
                story_id,
                video_id,
                to_ms
            )
            .fetch_one(db)
            .await?;
            let can_be = there
                && *from_ms >= 0
                && (1..=MAX_SPEED).contains(speed)
                && SHOWN_MS.contains(&content.shown_ms());
            if !can_be {
                return Err(PlansError::InvalidFootage);
            }
        }
    }
    Ok(())
}

fn is_line(line: &str) -> bool {
    line.chars().count() <= MAX_LINE_CHARS && !line.chars().any(char::is_control)
}

/// Locks a story of the organisation, so its parts change one at a time.
async fn lock(
    db: &mut PgConnection,
    organisation_id: Uuid,
    story_id: Uuid,
) -> Result<(), PlansError> {
    sqlx::query!(
        "select id from stories where organisation_id = $1 and id = $2 for no key update",
        organisation_id,
        story_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlansError::NotFound)?;
    Ok(())
}

/// Adds a part at the end, made by a member.
pub async fn add_part(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
    input: &PartInput,
) -> Result<(), PlansError> {
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, story_id).await?;
    let line = input.line.trim();
    check(&mut tx, story_id, &input.content, line).await?;
    let count = sqlx::query_scalar!(
        r#"select count(*) as "count!" from story_parts where story_id = $1"#,
        story_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if usize::try_from(count).is_ok_and(|count| count >= MAX_PARTS) {
        return Err(PlansError::TooManyParts);
    }
    sqlx::query!(
        "insert into story_parts (story_id, position, content, source_id, line, edited)
         select $1, coalesce(max(position) + 1, 0), $2, $3, $4, true
         from story_parts where story_id = $1",
        story_id,
        Json(&input.content) as _,
        input.content.video_id(),
        line
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The story of a part of the organisation's, which is locked.
async fn story_of_part(
    db: &mut PgConnection,
    organisation_id: Uuid,
    part_id: Uuid,
) -> Result<Uuid, PlansError> {
    sqlx::query_scalar!(
        "select y.id from stories y join story_parts p on p.story_id = y.id
         where y.organisation_id = $1 and p.id = $2 for no key update of y",
        organisation_id,
        part_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlansError::NotFound)
}

/// Changes a part on a member's behalf; returns its story.
pub async fn update_part(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &PartInput,
) -> Result<Uuid, PlansError> {
    let mut tx = db.begin().await?;
    let story_id = story_of_part(&mut tx, organisation_id, id).await?;
    let line = input.line.trim();
    check(&mut tx, story_id, &input.content, line).await?;
    let updated = sqlx::query!(
        "update story_parts set content = $2, source_id = $3, line = $4, edited = true
         where id = $1",
        id,
        Json(&input.content) as _,
        input.content.video_id(),
        line
    )
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        // Another plan took its place while this waited for the story.
        return Err(PlansError::NotFound);
    }
    tx.commit().await?;
    Ok(story_id)
}

/// Removes a part; returns its story.
pub async fn delete_part(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, PlansError> {
    let mut tx = db.begin().await?;
    let story_id = story_of_part(&mut tx, organisation_id, id).await?;
    sqlx::query!("delete from story_parts where id = $1", id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(story_id)
}

/// Puts a story's parts in another order.
pub async fn reorder(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
    order: &PartOrder,
) -> Result<(), PlansError> {
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, story_id).await?;
    let there: HashSet<Uuid> =
        sqlx::query_scalar!("select id from story_parts where story_id = $1", story_id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    let wanted: HashSet<Uuid> = order.part_ids.iter().copied().collect();
    if there != wanted || wanted.len() != order.part_ids.len() {
        return Err(PlansError::OtherParts);
    }
    sqlx::query!(
        "update story_parts p set position = o.place::integer - 1
         from unnest($2::uuid[]) with ordinality as o (id, place)
         where p.story_id = $1 and p.id = o.id",
        story_id,
        &order.part_ids
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Makes every plan that waits. One the editor fails at is stopped with the
/// reason, until a member asks again. Returns how many were made.
///
/// # Errors
///
/// Fails when the database does; the plans then are made the next time.
pub async fn work_on_plans(db: &PgPool, editor: &dyn StoryEditor) -> Result<usize, sqlx::Error> {
    let mut made = 0;
    while let Some(story) = sqlx::query!(
        r#"select y.id, y.title, y.account, y.length_ms, p.comment,
                  coalesce((select b.name from story_videos v
                            join video_sources s on s.id = v.source_id
                            join brands b on b.id = s.brand_id
                            where v.story_id = y.id limit 1), '') as "brand!"
           from story_plans p join stories y on y.id = p.story_id
           where p.status = 'waiting' order by p.asked_at limit 1"#
    )
    .fetch_optional(db)
    .await?
    {
        let brief = StoryBrief {
            brand: story.brand,
            title: story.title,
            account: story.account,
            length_ms: story.length_ms,
        };
        made += usize::from(make_plan(db, editor, story.id, &brief, &story.comment).await?);
    }
    Ok(made)
}

/// Makes the plan of one story; returns whether it was kept.
async fn make_plan(
    db: &PgPool,
    editor: &dyn StoryEditor,
    story_id: Uuid,
    brief: &StoryBrief,
    comment: &str,
) -> Result<bool, sqlx::Error> {
    let moments = sqlx::query_as!(
        UsableMoment,
        "select m.source_id as video_id, s.name as video, m.from_ms, m.to_ms, m.what, m.worth
         from story_moments m
         join story_videos v on v.story_id = m.story_id and v.source_id = m.source_id
         join video_sources s on s.id = m.source_id
         where m.story_id = $1 and not m.struck
         order by v.position, m.from_ms, m.id",
        story_id
    )
    .fetch_all(db)
    .await?;
    let kept = kept_parts(&mut *db.acquire().await?, story_id).await?;
    let request = PlanRequest {
        brief,
        moments: &moments,
        kept: &kept,
        comment,
    };
    let planned = match editor.plan(request).await {
        Ok(planned) => planned,
        Err(error) => {
            stop(db, story_id, &error).await?;
            return Ok(false);
        }
    };
    let Some(parts) = usable(&planned, request) else {
        let error = AgentError::Unusable("a plan with parts that cannot be".to_owned());
        stop(db, story_id, &error).await?;
        return Ok(false);
    };
    let mut tx = db.begin().await?;
    sqlx::query!(
        "select id from stories where id = $1 for no key update",
        story_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    if kept_parts(&mut tx, story_id).await? != kept {
        // A member changed one meanwhile; the plan is made again with it.
        return Ok(false);
    }
    let finished = sqlx::query!(
        "update story_plans set status = 'finished' where story_id = $1 and status = 'waiting'",
        story_id
    )
    .execute(&mut *tx)
    .await?;
    if finished.rows_affected() == 0 {
        return Ok(false);
    }
    sqlx::query!(
        "delete from story_parts where story_id = $1 and not edited",
        story_id
    )
    .execute(&mut *tx)
    .await?;
    for (position, part) in (0_i32..).zip(&parts) {
        match part {
            Placed::Kept(id) => {
                sqlx::query!(
                    "update story_parts set position = $2 where id = $1",
                    id,
                    position
                )
                .execute(&mut *tx)
                .await?;
            }
            Placed::New(content, line) => {
                // One of a video that was taken out meanwhile is left out.
                sqlx::query!(
                    "insert into story_parts (story_id, position, content, source_id, line)
                     select $1, $2, $3, $4, $5
                     where $4::uuid is null
                        or exists (select 1 from story_videos
                                   where story_id = $1 and source_id = $4)",
                    story_id,
                    position,
                    Json(content) as _,
                    content.video_id(),
                    line
                )
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(true)
}

async fn kept_parts(db: &mut PgConnection, story_id: Uuid) -> Result<Vec<KeptPart>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select id, content as "content: Json<PartContent>", line from story_parts
           where story_id = $1 and edited order by position"#,
        story_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| KeptPart {
            id: row.id,
            content: row.content.0,
            line: row.line,
        })
        .collect())
}

async fn stop(db: &PgPool, story_id: Uuid, error: &AgentError) -> Result<(), sqlx::Error> {
    tracing::warn!(story = %story_id, %error, "planning a story failed");
    sqlx::query!(
        "update story_plans set status = 'stopped', failure = $2
         where story_id = $1 and status = 'waiting'",
        story_id,
        error.to_string()
    )
    .execute(db)
    .await?;
    Ok(())
}

/// A part as it is put into the story.
#[derive(Debug, PartialEq)]
enum Placed {
    Kept(Uuid),
    New(PartContent, String),
}

/// The parts of a plan, if each can be and every kept one is there once.
/// Footage that reaches over its moment is cut to it.
fn usable(planned: &[PlannedPart], request: PlanRequest<'_>) -> Option<Vec<Placed>> {
    if planned.is_empty() || planned.len() > MAX_PARTS {
        return None;
    }
    let mut kept = HashSet::new();
    let mut parts = Vec::new();
    for part in planned {
        let (content, line) = match part {
            PlannedPart::Kept(place) => {
                let part = request.kept.get(*place)?;
                if !kept.insert(*place) {
                    return None;
                }
                parts.push(Placed::Kept(part.id));
                continue;
            }
            PlannedPart::Moment {
                moment,
                from_ms,
                to_ms,
                speed,
                line,
            } => {
                let moment = request.moments.get(*moment)?;
                let content = PartContent::Footage {
                    video_id: moment.video_id,
                    from_ms: (*from_ms).max(moment.from_ms),
                    to_ms: (*to_ms).min(moment.to_ms),
                    speed: *speed,
                };
                if !(1..=MAX_SPEED).contains(speed) {
                    return None;
                }
                (content, line)
            }
            PlannedPart::Graphic {
                graphic,
                duration_ms,
                line,
            } => {
                if !graphic.can_be_drawn() {
                    return None;
                }
                let content = PartContent::Graphic {
                    graphic: graphic.clone(),
                    duration_ms: *duration_ms,
                };
                (content, line)
            }
        };
        let line = line.trim();
        if !SHOWN_MS.contains(&content.shown_ms()) || !is_line(line) {
            return None;
        }
        parts.push(Placed::New(content, line.to_owned()));
    }
    (kept.len() == request.kept.len()).then_some(parts)
}

/// Works on the plans that wait, for as long as the server runs.
pub async fn keep_planning(db: PgPool, editor: Arc<dyn StoryEditor>) {
    let mut ticks = tokio::time::interval(CHECK_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match work_on_plans(&db, editor.as_ref()).await {
            Ok(0) => {}
            Ok(plans) => tracing::info!(plans, "stories were planned"),
            Err(error) => tracing::error!(%error, "planning stories failed"),
        }
    }
}
