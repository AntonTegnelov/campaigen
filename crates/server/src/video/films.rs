//! Films: stories rendered from their plans by the worker that has their
//! videos. The finished film is uploaded for a member to watch and accept.
//! Without its captions it stays on that computer as a video of its own,
//! which can be narrated.

use std::collections::HashSet;

use campaigen_worker_api::{Shows, StoryPiece, Storyline, Work};
use serde::Deserialize;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::guides;
use super::plans::{PartContent, PlansError, lock};
use super::shorts::{Owner, ShortsError, make_room, moment};
use super::workers::CurrentWorker;

/// How long a film is.
const LENGTH_MS: std::ops::RangeInclusive<u64> = 3_000..=300_000;

/// How long the part a narration is spoken over is at most.
const NARRATED_MS: i64 = 240_000;

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct FilmInput {
    /// Whether it is as wide as videos are on YouTube, in place of upright.
    pub wide: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum FilmsError {
    #[error("not found")]
    NotFound,
    #[error("a story is rendered at a length of 3 seconds to 5 minutes")]
    InvalidLength,
    #[error(
        "no computer has every video of the plan; add them all on one with campaigen-worker add"
    )]
    NoWorker,
    #[error("choose the videos the story is made from first")]
    NoVideos,
    #[error(transparent)]
    Render(#[from] ShortsError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has the worker that has every video of a story's plan render it. The film
/// there is stays until this one is finished.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
    input: FilmInput,
) -> Result<(), FilmsError> {
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, story_id)
        .await
        .map_err(|error| match error {
            PlansError::Database(error) => FilmsError::Database(error),
            _ => FilmsError::NotFound,
        })?;
    let story = sqlx::query!(
        "select y.title, b.name as brand
         from stories y
         join story_videos v on v.story_id = y.id
         join video_sources s on s.id = v.source_id
         join brands b on b.id = s.brand_id
         where y.id = $1 limit 1",
        story_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(FilmsError::NoVideos)?;
    let (pieces, workers) = pieces(&mut tx, story_id).await?;
    let length_ms: u64 = pieces.iter().map(|piece| piece.shown_ms).sum();
    if !LENGTH_MS.contains(&length_ms) {
        return Err(FilmsError::InvalidLength);
    }
    let worker_id = workers.iter().next().copied();
    if workers.len() > 1 {
        return Err(FilmsError::NoWorker);
    }
    if worker_id.is_none() {
        // Graphics alone can be rendered on any computer.
        sqlx::query_scalar!(
            "select id from equipped_workers where organisation_id = $1 limit 1",
            organisation_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(FilmsError::NoWorker)?;
    }
    make_room(&mut tx, Owner::Story(story_id)).await?;
    let render_id = sqlx::query_scalar!(
        "insert into short_renders (organisation_id, story_id, wide) values ($1, $2, $3)
         returning id",
        organisation_id,
        story_id,
        input.wide
    )
    .fetch_one(&mut *tx)
    .await?;
    let work = Work::RenderStory {
        render_id,
        title: story.title,
        brand: story.brand,
        story: Storyline {
            wide: input.wide,
            pieces,
        },
    };
    sqlx::query!(
        "insert into worker_jobs (organisation_id, for_worker_id, story_id, work)
         values ($1, $2, $3, $4)",
        organisation_id,
        worker_id,
        story_id,
        Json(&work) as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The pieces of a story in order, and the workers that have its footage.
async fn pieces(
    db: &mut PgConnection,
    story_id: Uuid,
) -> Result<(Vec<StoryPiece>, HashSet<Uuid>), FilmsError> {
    let parts = sqlx::query!(
        r#"select p.content as "content: Json<PartContent>", p.line, s.worker_id,
                  s.content_hash as "content_hash?", s.has_sound as "has_sound?"
           from story_parts p left join video_sources s on s.id = p.source_id
           where p.story_id = $1 order by p.position"#,
        story_id
    )
    .fetch_all(db)
    .await?;
    let mut workers = HashSet::new();
    let mut pieces = Vec::new();
    for part in parts {
        let shown_ms = moment(part.content.shown_ms());
        let shows = match part.content.0 {
            PartContent::Footage {
                video_id,
                from_ms,
                to_ms,
                speed,
            } => {
                workers.insert(part.worker_id.ok_or(FilmsError::NoWorker)?);
                Shows::Footage {
                    source_id: video_id,
                    content_hash: part.content_hash.expect("footage is of a video"),
                    has_sound: part.has_sound.expect("footage is of a video"),
                    from_ms: moment(from_ms),
                    to_ms: moment(to_ms),
                    speed,
                }
            }
            PartContent::Graphic { graphic, .. } => Shows::Graphic { graphic },
        };
        pieces.push(StoryPiece {
            shows,
            shown_ms,
            line: part.line,
        });
    }
    Ok((pieces, workers))
}

/// Gives an open film to a worker that by now has every video of its plan,
/// one of which it just added.
pub(super) async fn follow(
    db: &mut PgConnection,
    worker: CurrentWorker,
    source_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update worker_jobs j set for_worker_id = $2
         where j.work->>'kind' = 'render_story' and j.status in ('waiting', 'claimed')
           and j.story_id in (select story_id from story_parts where source_id = $1)
           and not exists (select 1 from story_parts p
                           join video_sources s on s.id = p.source_id
                           where p.story_id = j.story_id
                             and s.worker_id is distinct from $2)",
        source_id,
        worker.id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes in that a film was rendered and is the video `source_id` on the
/// worker's computer. That gets a narration with the story's lines as its
/// script. The video of the film before is forgotten, unless a member made
/// something of it. Returns whether there is such a video.
pub(super) async fn finish(
    db: &mut PgConnection,
    worker: CurrentWorker,
    render_id: Uuid,
    source_id: Uuid,
    title: &str,
    story: &Storyline,
) -> Result<bool, sqlx::Error> {
    let duration_ms = sqlx::query_scalar!(
        "select duration_ms from video_sources
         where organisation_id = $1 and worker_id = $2 and id = $3",
        worker.organisation_id,
        worker.id,
        source_id
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some(duration_ms) = duration_ms else {
        return Ok(false);
    };
    sqlx::query!(
        "delete from video_sources s
         using stories y join short_renders r on r.story_id = y.id
         where r.id = $1 and s.id = y.film_id and s.id <> $2
           and not exists (select 1 from video_cuts
                           where source_id = s.id and status = 'approved')
           and not exists (select 1 from story_videos where source_id = s.id)
           and not exists (select 1 from narrations n
                           where n.source_id = s.id
                             and (not n.from_story
                                  or exists (select 1 from narration_takes
                                             where narration_id = n.id)))",
        render_id,
        source_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "update stories y set film_id = $2 from short_renders r
         where r.id = $1 and y.id = r.story_id",
        render_id,
        source_id
    )
    .execute(&mut *db)
    .await?;
    let script: Vec<&str> = story
        .pieces
        .iter()
        .map(|piece| piece.line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    write_script(
        db,
        worker,
        source_id,
        (title, &script.join("\n")),
        duration_ms,
    )
    .await?;
    Ok(true)
}

/// Gives a film's video a narration with the story's lines, or the lines to
/// the one it has from before. One that a member wrote or recorded for is
/// left alone.
async fn write_script(
    db: &mut PgConnection,
    worker: CurrentWorker,
    source_id: Uuid,
    (title, script): (&str, &str),
    duration_ms: i64,
) -> Result<(), sqlx::Error> {
    if script.is_empty() {
        return Ok(());
    }
    let before = sqlx::query!(
        "select id, script from narrations
         where source_id = $1 and from_story
           and not exists (select 1 from narration_takes where narration_id = narrations.id)
         for no key update",
        source_id
    )
    .fetch_optional(&mut *db)
    .await?;
    if let Some(before) = before {
        if before.script != script {
            guides::forget(db, before.id).await?;
            sqlx::query!(
                "update narrations set title = $2, script = $3 where id = $1",
                before.id,
                title,
                script
            )
            .execute(db)
            .await?;
        }
        return Ok(());
    }
    sqlx::query!(
        "insert into narrations
             (organisation_id, source_id, title, from_ms, to_ms, script, from_story)
         select $1, $2, $3, 0, $4, $5, true
         where not exists (select 1 from narrations where source_id = $2)",
        worker.organisation_id,
        source_id,
        title,
        duration_ms.min(NARRATED_MS),
        script
    )
    .execute(db)
    .await?;
    Ok(())
}
