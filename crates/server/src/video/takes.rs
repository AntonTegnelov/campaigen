//! Takes: a person saying a narration, recorded in their browser against
//! its preview and guide. One of them is used.

use std::path::Path;

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::io::AsyncRead;
use ts_rs::TS;
use uuid::Uuid;

use super::readings::FetchError;
use super::uploads::{Format, ReceiveError, delete_files, take_in};
use super::workers::CurrentWorker;
use super::{jobs, narrations};
use crate::storage::{Object, ObjectStore, Part, StoreError};
use crate::text::Body;

/// How large a take is at most: five minutes at any rate a browser records
/// speech with, and much room.
const MAX_TAKE_BYTES: u64 = 40_000_000;

/// How long a browser may record before the video starts.
const MAX_OFFSET_MS: i32 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct NarrationTake {
    pub id: Uuid,
    /// How much of it was recorded before the video started.
    pub offset_ms: i32,
    /// Who recorded it; null when they are no member any more.
    pub recorded_by: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub recorded_at: OffsetDateTime,
    /// Whether it is the one that is used.
    pub chosen: bool,
    /// Whether the script changed since.
    pub outdated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TakesError {
    #[error("not found")]
    NotFound,
    #[error("the video starts at most ten seconds into a take")]
    InvalidOffset,
    #[error("a video is being made of the take")]
    InUse,
    #[error("a take is sent with its script and then its sound")]
    Incomplete,
    #[error(transparent)]
    Receive(#[from] ReceiveError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn key(id: Uuid) -> String {
    format!("takes/{id}")
}

/// A script as it is said, whatever spaces and blank lines it is written
/// with.
fn as_said(script: &str) -> String {
    let words = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    narrations::lines(script)
        .map(words)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The takes of a narration with the script it has now, latest first.
pub(super) async fn of_narration(
    db: &PgPool,
    narration_id: Uuid,
    script: &str,
) -> Result<Vec<NarrationTake>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select t.id, t.offset_ms, t.script, t.recorded_at, u.email as "recorded_by?",
                  coalesce(n.take_id = t.id, false) as "chosen!"
           from narration_takes t
           join narrations n on n.id = t.narration_id
           left join users u on u.id = t.recorded_by
           where t.narration_id = $1
           order by t.recorded_at desc, t.id"#,
        narration_id
    )
    .fetch_all(db)
    .await?;
    let script = as_said(script);
    Ok(rows
        .into_iter()
        .map(|row| NarrationTake {
            id: row.id,
            offset_ms: row.offset_ms,
            recorded_by: row.recorded_by,
            recorded_at: row.recorded_at,
            chosen: row.chosen,
            outdated: row.script != script,
        })
        .collect())
}

/// What a browser says about a take it recorded.
#[derive(Debug, Clone)]
pub struct NewTake {
    /// How far into it the video started.
    pub offset_ms: i32,
    /// The lines that were shown to be said.
    pub script: Body,
}

/// Keeps a take of a narration that `user_id` recorded; returns the
/// narration's video. The first take is used until another is chosen.
pub async fn add(
    db: &PgPool,
    store: &dyn ObjectStore,
    scratch: &Path,
    (organisation_id, narration_id, user_id): (Uuid, Uuid, Uuid),
    take: &NewTake,
    upload: impl AsyncRead + Unpin,
) -> Result<Uuid, TakesError> {
    if !(0..=MAX_OFFSET_MS).contains(&take.offset_ms) {
        return Err(TakesError::InvalidOffset);
    }
    // Asked first, so nothing is taken in for a narration there is not.
    let source_id = sqlx::query_scalar!(
        "select source_id from narrations where organisation_id = $1 and id = $2",
        organisation_id,
        narration_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(TakesError::NotFound)?;
    let upload = take_in(scratch, upload, MAX_TAKE_BYTES).await?;
    // There before its file is, so a file that is not followed by the rest
    // is found and deleted.
    let id = sqlx::query_scalar!(
        "insert into narration_takes
             (organisation_id, offset_ms, format, size_bytes, script, recorded_by, language)
         values ($1, $2, $3, $4, $5, $6,
                 coalesce((select language from narration_guides where narration_id = $7), 'auto'))
         returning id",
        organisation_id,
        take.offset_ms,
        match upload.format {
            Format::Mp4 => "mp4",
            Format::WebM => "webm",
        },
        upload.size_bytes,
        as_said(take.script.as_str()),
        user_id,
        narration_id
    )
    .fetch_one(db)
    .await?;
    store.put(&key(id), upload.path()).await?;
    let mut tx = db.begin().await?;
    sqlx::query!(
        "select id from narrations where id = $1 for no key update",
        narration_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TakesError::NotFound)?;
    let kept = sqlx::query!(
        "update narration_takes set narration_id = $2 where id = $1",
        id,
        narration_id
    )
    .execute(&mut *tx)
    .await?;
    if kept.rows_affected() == 0 {
        return Err(TakesError::NotFound);
    }
    sqlx::query!(
        "update narrations set take_id = $2 where id = $1 and take_id is null",
        narration_id,
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(source_id)
}

/// Uses a take from now on; returns the narration's video.
pub async fn choose(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, TakesError> {
    sqlx::query_scalar!(
        "update narrations n set take_id = t.id
         from narration_takes t
         where t.organisation_id = $1 and t.id = $2 and n.id = t.narration_id
         returning n.source_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(TakesError::NotFound)
}

/// Deletes a take; returns the narration's video. Its file follows.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, TakesError> {
    let mut tx = db.begin().await?;
    let narration = sqlx::query!(
        "select n.id, n.source_id from narration_takes t join narrations n on n.id = t.narration_id
         where t.organisation_id = $1 and t.id = $2 for no key update of n",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TakesError::NotFound)?;
    let used = sqlx::query_scalar!(
        r#"select exists (select 1 from worker_jobs
                          where source_id = $1 and work->>'kind' = 'narrate'
                            and work->>'take_id' = $2::uuid::text
                            and status in ('waiting', 'claimed')) as "used!""#,
        narration.source_id,
        id
    )
    .fetch_one(&mut *tx)
    .await?;
    if used {
        return Err(TakesError::InUse);
    }
    sqlx::query!(
        "update narrations set take_id = null where id = $1 and take_id = $2",
        narration.id,
        id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "update narration_takes set narration_id = null where id = $1",
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(narration.source_id)
}

/// The take the worker holds a claim to lay over a video.
pub async fn fetch(
    db: &PgPool,
    store: &dyn ObjectStore,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Object, FetchError> {
    let take_id = jobs::narrating(&mut *db.acquire().await?, worker, claim_id).await?;
    Ok(store.get(&key(take_id), Part::Whole).await?)
}

/// The file of a take, and what kind of sound it is.
pub async fn open(
    db: &PgPool,
    store: &dyn ObjectStore,
    organisation_id: Uuid,
    id: Uuid,
    part: Part,
) -> Result<(&'static str, Object), TakesError> {
    let format = sqlx::query_scalar!(
        "select format from narration_takes
         where organisation_id = $1 and id = $2 and narration_id is not null",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(TakesError::NotFound)?;
    let content_type = match format.as_str() {
        "mp4" => "audio/mp4",
        "webm" => "audio/webm",
        other => unreachable!("the table allows no format {other}"),
    };
    Ok((content_type, store.get(&key(id), part).await?))
}

/// Deletes the takes that belong to no narration any more, and their files;
/// returns how many.
pub async fn delete_dropped(db: &PgPool, store: &dyn ObjectStore) -> Result<usize, sqlx::Error> {
    let dropped = sqlx::query_scalar!("select id from narration_takes where narration_id is null")
        .fetch_all(db)
        .await?;
    let gone = delete_files(store, dropped.into_iter().map(|id| (id, key(id)))).await;
    sqlx::query!("delete from narration_takes where id = any($1)", &gone)
        .execute(db)
        .await?;
    Ok(gone.len())
}
