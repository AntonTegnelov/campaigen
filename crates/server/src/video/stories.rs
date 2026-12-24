//! Stories: short videos edited from a day's footage and what the person who
//! did the work writes about it. Before a story is planned, its videos are
//! transcribed and looked at.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::looks;
use super::readings;
use super::transcripts::{self, Language, TranscriptState, TranscriptsError};
use crate::text::{Body, Name};

/// How long a story can be.
const LENGTH_MS: std::ops::RangeInclusive<i64> = 20_000..=240_000;

/// How many videos a story is made from at most.
const MAX_VIDEOS: usize = 20;

/// A video a story is made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct StoryVideo {
    pub id: Uuid,
    pub name: String,
    #[ts(type = "number")]
    pub duration_ms: i64,
    pub has_sound: bool,
    /// The worker whose computer has it; null when that was removed.
    pub worker: Option<String>,
    /// How far taking its frames has come; null when that waits for a
    /// computer that has it.
    pub look: Option<TranscriptState>,
    /// How far its transcript has come; null when nobody asked for one.
    pub transcript: Option<TranscriptState>,
}

impl StoryVideo {
    fn is_ready(&self) -> bool {
        self.look == Some(TranscriptState::Finished)
            && (!self.has_sound || self.transcript == Some(TranscriptState::Finished))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Story {
    pub id: Uuid,
    pub title: String,
    /// What was done and why, in the words of who did it.
    pub account: String,
    /// How long it should be.
    #[ts(type = "number")]
    pub length_ms: i64,
    /// In the order they were filmed.
    pub videos: Vec<StoryVideo>,
    /// Whether every video was looked at and listened to.
    pub ready: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct StoryInput {
    #[ts(as = "String")]
    pub title: Name,
    #[ts(as = "String")]
    pub account: Body,
    #[ts(type = "number")]
    pub length_ms: i64,
    pub video_ids: Vec<Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoriesError {
    #[error("not found")]
    NotFound,
    #[error("a story is between 20 seconds and 4 minutes long")]
    InvalidLength,
    #[error("a story is made from 1 to {MAX_VIDEOS} of the videos, each once, of one brand")]
    InvalidVideos,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The organisation's stories, latest first.
pub async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<Story>, sqlx::Error> {
    let rows = sqlx::query!(
        "select id, title, account, length_ms from stories
         where organisation_id = $1 order by created_at desc, id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    let mut stories = Vec::new();
    for row in rows {
        let videos = videos_of(db, row.id).await?;
        stories.push(Story {
            ready: !videos.is_empty() && videos.iter().all(StoryVideo::is_ready),
            id: row.id,
            title: row.title,
            account: row.account,
            length_ms: row.length_ms,
            videos,
        });
    }
    Ok(stories)
}

async fn videos_of(db: &PgPool, story_id: Uuid) -> Result<Vec<StoryVideo>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select s.id, s.name, s.duration_ms, s.has_sound, w.name as "worker?",
                  l.source_id as "look?", l.finished_at is not null as "looked!",
                  lj.failure as "look_failure?", t.source_id as "transcript?",
                  t.finished_at is not null as "transcribed!",
                  tj.failure as "transcript_failure?"
           from story_videos v
           join video_sources s on s.id = v.source_id
           left join workers w on w.id = s.worker_id
           left join source_looks l on l.source_id = s.id
           left join transcripts t on t.source_id = s.id
           left join lateral (select failure from worker_jobs
                              where source_id = s.id and work->>'kind' = 'look'
                              order by created_at desc limit 1) lj on true
           left join lateral (select failure from worker_jobs
                              where source_id = s.id and work->>'kind' = 'transcribe'
                              order by created_at desc limit 1) tj on true
           where v.story_id = $1
           order by v.position"#,
        story_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| StoryVideo {
            id: row.id,
            name: row.name,
            duration_ms: row.duration_ms,
            has_sound: row.has_sound,
            worker: row.worker,
            look: row
                .look
                .map(|_| readings::state(row.looked, row.look_failure)),
            transcript: row
                .transcript
                .map(|_| readings::state(row.transcribed, row.transcript_failure)),
        })
        .collect())
}

/// Adds a story and has its videos looked at and transcribed; returns it.
pub async fn add(
    db: &PgPool,
    organisation_id: Uuid,
    input: &StoryInput,
) -> Result<Uuid, StoriesError> {
    check(db, organisation_id, input).await?;
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "insert into stories (organisation_id, title, account, length_ms)
         values ($1, $2, $3, $4) returning id",
        organisation_id,
        input.title.as_str(),
        input.account.as_str(),
        input.length_ms
    )
    .fetch_one(&mut *tx)
    .await?;
    set_videos(&mut tx, id, &input.video_ids).await?;
    tx.commit().await?;
    prepare(db, organisation_id, id).await?;
    Ok(id)
}

pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &StoryInput,
) -> Result<(), StoriesError> {
    check(db, organisation_id, input).await?;
    let mut tx = db.begin().await?;
    let updated = sqlx::query!(
        "update stories set title = $3, account = $4, length_ms = $5
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        input.title.as_str(),
        input.account.as_str(),
        input.length_ms
    )
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(StoriesError::NotFound);
    }
    set_videos(&mut tx, id, &input.video_ids).await?;
    tx.commit().await?;
    prepare(db, organisation_id, id).await
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), StoriesError> {
    let deleted = sqlx::query!(
        "delete from stories where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(StoriesError::NotFound);
    }
    Ok(())
}

/// Whether a story can be this long and made from these videos.
async fn check(db: &PgPool, organisation_id: Uuid, input: &StoryInput) -> Result<(), StoriesError> {
    if !LENGTH_MS.contains(&input.length_ms) {
        return Err(StoriesError::InvalidLength);
    }
    let ids = &input.video_ids;
    if !(1..=MAX_VIDEOS).contains(&ids.len())
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(StoriesError::InvalidVideos);
    }
    let brands = sqlx::query_scalar!(
        "select brand_id from video_sources where organisation_id = $1 and id = any($2)",
        organisation_id,
        ids
    )
    .fetch_all(db)
    .await?;
    if brands.len() != ids.len() || brands.iter().any(|brand| *brand != brands[0]) {
        return Err(StoriesError::InvalidVideos);
    }
    Ok(())
}

async fn set_videos(
    db: &mut PgConnection,
    story_id: Uuid,
    video_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query!("delete from story_videos where story_id = $1", story_id)
        .execute(&mut *db)
        .await?;
    sqlx::query!(
        "insert into story_videos (story_id, source_id, position)
         select $1, id, place::integer - 1 from unnest($2::uuid[]) with ordinality as v (id, place)",
        story_id,
        video_ids
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Has the workers look at and transcribe what was not yet of the story's
/// videos, also after that failed. A video no computer has waits.
pub async fn prepare(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), StoriesError> {
    let videos = sqlx::query!(
        r#"select v.source_id, s.has_sound and t.finished_at is null as "unheard!"
           from stories y
           join story_videos v on v.story_id = y.id
           join video_sources s on s.id = v.source_id
           left join transcripts t on t.source_id = s.id
           where y.organisation_id = $1 and y.id = $2
           order by v.position"#,
        organisation_id,
        id
    )
    .fetch_all(db)
    .await?;
    if videos.is_empty() {
        return Err(StoriesError::NotFound);
    }
    for video in videos {
        let mut tx = db.begin().await?;
        looks::ask(&mut tx, organisation_id, video.source_id).await?;
        tx.commit().await?;
        if video.unheard {
            let language = Language::unknown();
            match transcripts::start(db, organisation_id, video.source_id, &language).await {
                // Forgotten meanwhile, or done or waited for already.
                Ok(())
                | Err(
                    TranscriptsError::AlreadyWorking
                    | TranscriptsError::NoWorker
                    | TranscriptsError::NoSound
                    | TranscriptsError::NotFound,
                ) => {}
                Err(TranscriptsError::Database(error)) => return Err(error.into()),
            }
        }
    }
    Ok(())
}
