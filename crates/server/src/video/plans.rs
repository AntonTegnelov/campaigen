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

use campaigen_graphics::unwritable;
use campaigen_worker_api::graphics::Graphic;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::moments::StoryBrief;
use super::narrations;
use super::shorts::{self, ShortRender, VideoShort};
use crate::agents::AgentError;
use crate::text::Note;

/// How long a part is shown.
const SHOWN_MS: std::ops::RangeInclusive<i64> = 500..=60_000;

/// How many times faster footage is shown at most.
pub(crate) const MAX_SPEED: u32 = 5_000;

/// How many parts a story has at most.
pub(crate) const MAX_PARTS: usize = 80;

/// How long a line is at most, in characters.
pub(crate) const MAX_LINE_CHARS: usize = 300;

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
    pub(super) fn shown_ms(&self) -> i64 {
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

/// A part of the plan there is, by its place in the request.
#[derive(Debug, Clone, PartialEq)]
pub struct LastPart {
    pub id: Uuid,
    pub content: PartContent,
    /// The name of the video its footage is from.
    pub video: Option<String>,
    pub line: String,
    /// Whether a member made or changed it, so it has to stay.
    pub edited: bool,
}

/// What a plan is made from.
#[derive(Debug, Clone, Copy)]
pub struct PlanRequest<'a> {
    pub brief: &'a StoryBrief,
    pub moments: &'a [UsableMoment],
    /// The plan there is; empty before the first.
    pub last: &'a [LastPart],
    /// What the member asked to be different; may be empty.
    pub comment: &'a str,
}

/// A part of a proposed plan.
#[derive(Debug, Clone, PartialEq)]
pub enum PlannedPart {
    /// One of the plan there is, as it is.
    Last(usize),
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
    /// The story's parts in order. Every part a member changed is among them
    /// once.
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
    /// The finished film of it.
    pub video: Option<VideoShort>,
    /// The one it is being rendered as, or could not be.
    pub rendering: Option<ShortRender>,
    /// The film without captions as a video of its own, to be narrated.
    pub film_id: Option<Uuid>,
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
        "a graphic is shown for half a second to a minute, its texts have at most 60 characters, and \
         values that are compared are 2 to 6 and not below zero"
    )]
    InvalidGraphic,
    #[error("graphics cannot be written with \"{0}\"; their font has no such letter")]
    UnknownLetter(char),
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
        r#"select y.length_ms, y.film_id, p.status as "status?", p.failure as "failure?"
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
    let renders = shorts::of_story(db, story_id).await?;
    Ok(PlanBoard {
        state,
        video: renders.finished,
        rendering: renders.unfinished,
        film_id: story.film_id,
        shown_ms: parts.iter().map(|part| part.shown_ms).sum(),
        length_ms: story.length_ms,
        parts,
    })
}

/// Whether a part can be: its footage in one of the story's videos, its
/// graphic one that can be drawn.
async fn check(
    db: &mut PgConnection,
    story_id: Uuid,
    content: &PartContent,
) -> Result<(), PlansError> {
    match content {
        PartContent::Graphic { graphic, .. } => {
            if !SHOWN_MS.contains(&content.shown_ms()) {
                return Err(PlansError::InvalidGraphic);
            }
            check_graphic(graphic)?;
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

/// A line as one says it, whatever line breaks it is written with; none when
/// it is too long.
fn as_said(line: &str) -> Option<String> {
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let fits = line.chars().count() <= MAX_LINE_CHARS && !line.chars().any(char::is_control);
    fits.then_some(line)
}

/// Whether a graphic can be drawn, with letters its font has.
pub fn check_graphic(graphic: &Graphic) -> Result<(), PlansError> {
    if !graphic.can_be_drawn() {
        return Err(PlansError::InvalidGraphic);
    }
    unwritable(graphic).map_or(Ok(()), |letter| Err(PlansError::UnknownLetter(letter)))
}

/// Locks a story of the organisation, so its parts change one at a time.
pub(super) async fn lock(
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
    let line = as_said(&input.line).ok_or(PlansError::InvalidLine)?;
    check(&mut tx, story_id, &input.content).await?;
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
    let line = as_said(&input.line).ok_or(PlansError::InvalidLine)?;
    check(&mut tx, story_id, &input.content).await?;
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
    while let Some(story_id) = sqlx::query_scalar!(
        "select story_id from story_plans where status = 'waiting' order by asked_at limit 1"
    )
    .fetch_optional(db)
    .await?
    {
        made += usize::from(make_plan(db, editor, story_id).await?);
    }
    Ok(made)
}

/// All that a plan is made from.
#[derive(Debug, PartialEq)]
struct Material {
    brief: StoryBrief,
    comment: String,
    moments: Vec<UsableMoment>,
    last: Vec<LastPart>,
}

impl Material {
    /// What there is now; none when the plan does not wait any more.
    async fn read(db: &mut PgConnection, story_id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        let story = sqlx::query!(
            r#"select y.title, y.account, y.length_ms, p.comment,
                      coalesce((select b.name from story_videos v
                                join video_sources s on s.id = v.source_id
                                join brands b on b.id = s.brand_id
                                where v.story_id = y.id limit 1), '') as "brand!"
               from story_plans p join stories y on y.id = p.story_id
               where p.status = 'waiting' and y.id = $1"#,
            story_id
        )
        .fetch_optional(&mut *db)
        .await?;
        let Some(story) = story else {
            return Ok(None);
        };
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
        .fetch_all(&mut *db)
        .await?;
        let last = sqlx::query!(
            r#"select p.id, p.content as "content: Json<PartContent>", p.line, p.edited,
                      s.name as "video?"
               from story_parts p left join video_sources s on s.id = p.source_id
               where p.story_id = $1 order by p.position"#,
            story_id
        )
        .fetch_all(db)
        .await?;
        Ok(Some(Self {
            brief: StoryBrief {
                brand: story.brand,
                title: story.title,
                account: story.account,
                length_ms: story.length_ms,
            },
            comment: story.comment,
            moments,
            last: last
                .into_iter()
                .map(|row| LastPart {
                    id: row.id,
                    content: row.content.0,
                    video: row.video,
                    line: row.line,
                    edited: row.edited,
                })
                .collect(),
        }))
    }

    fn request(&self) -> PlanRequest<'_> {
        PlanRequest {
            brief: &self.brief,
            moments: &self.moments,
            last: &self.last,
            comment: &self.comment,
        }
    }
}

/// Makes the plan of one story; returns whether it was kept. When what it
/// was made from changed meanwhile it still waits, to be made again.
async fn make_plan(
    db: &PgPool,
    editor: &dyn StoryEditor,
    story_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let Some(material) = Material::read(&mut *db.acquire().await?, story_id).await? else {
        return Ok(false);
    };
    let planned = match editor.plan(material.request()).await {
        Ok(planned) => planned,
        Err(error) => {
            stop(db, story_id, &error).await?;
            return Ok(false);
        }
    };
    let Some(parts) = usable(&planned, material.request()) else {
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
    if Material::read(&mut tx, story_id).await?.as_ref() != Some(&material) {
        return Ok(false);
    }
    sqlx::query!(
        "update story_plans set status = 'finished' where story_id = $1",
        story_id
    )
    .execute(&mut *tx)
    .await?;
    put(&mut tx, story_id, &parts).await?;
    tx.commit().await?;
    Ok(true)
}

/// Puts these parts in place of those the story has.
async fn put(db: &mut PgConnection, story_id: Uuid, parts: &[Placed]) -> Result<(), sqlx::Error> {
    let staying: Vec<Uuid> = parts
        .iter()
        .filter_map(|part| match part {
            Placed::Last(id) => Some(*id),
            Placed::New(..) => None,
        })
        .collect();
    sqlx::query!(
        "delete from story_parts where story_id = $1 and id <> all($2)",
        story_id,
        &staying
    )
    .execute(&mut *db)
    .await?;
    for (position, part) in (0_i32..).zip(parts) {
        match part {
            Placed::Last(id) => {
                sqlx::query!(
                    "update story_parts set position = $2 where id = $1",
                    id,
                    position
                )
                .execute(&mut *db)
                .await?;
            }
            Placed::New(content, line) => {
                sqlx::query!(
                    "insert into story_parts (story_id, position, content, source_id, line)
                     values ($1, $2, $3, $4, $5)",
                    story_id,
                    position,
                    Json(content) as _,
                    content.video_id(),
                    line
                )
                .execute(&mut *db)
                .await?;
            }
        }
    }
    Ok(())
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
    Last(Uuid),
    New(PartContent, String),
}

/// The parts of a plan, if each can be, none of the last plan is there twice
/// and all that a member changed are.
/// Footage that reaches over its moment is cut to it.
fn usable(planned: &[PlannedPart], request: PlanRequest<'_>) -> Option<Vec<Placed>> {
    if planned.is_empty() || planned.len() > MAX_PARTS {
        return None;
    }
    let mut staying = HashSet::new();
    let mut parts = Vec::new();
    for part in planned {
        let (content, line) = match part {
            PlannedPart::Last(place) => {
                let part = request.last.get(*place)?;
                if !staying.insert(part.id) {
                    return None;
                }
                parts.push(Placed::Last(part.id));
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
                check_graphic(graphic).ok()?;
                let content = PartContent::Graphic {
                    graphic: graphic.clone(),
                    duration_ms: *duration_ms,
                };
                (content, line)
            }
        };
        if !SHOWN_MS.contains(&content.shown_ms()) {
            return None;
        }
        parts.push(Placed::New(content, as_said(line)?));
    }
    let all_there = request
        .last
        .iter()
        .all(|part| !part.edited || staying.contains(&part.id));
    all_there.then_some(parts)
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
