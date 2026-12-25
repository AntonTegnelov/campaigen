//! The videos shorts are made from. A worker registers a file on its own
//! computer; only what describes it comes here.

use campaigen_worker_api::NewSource;
use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use super::transcripts::{TranscriptState, TranscriptSummary};
use super::workers::CurrentWorker;
use super::{films, stills, stories};
use crate::text::Name;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct VideoSource {
    pub id: Uuid,
    pub name: String,
    pub brand: String,
    #[ts(type = "number")]
    pub duration_ms: i64,
    pub width: i32,
    pub height: i32,
    pub has_sound: bool,
    /// The name of the worker whose computer has the file; null when that
    /// worker was removed, until a worker adds the file again.
    pub worker: Option<String>,
    /// Null when nobody asked for one.
    pub transcript: Option<TranscriptSummary>,
}

#[derive(Debug, thiserror::Error)]
pub enum SourcesError {
    #[error("not found")]
    NotFound,
    #[error("no brand is named {name:?}; the brands are: {}", known.join(", "))]
    UnknownBrand { name: String, known: Vec<String> },
    #[error("the video's description is not valid: {0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The organisation's videos, latest first.
pub async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<VideoSource>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select s.id, s.name, b.name as brand, s.duration_ms, s.width, s.height, s.has_sound,
                  w.name as "worker?", t.language as "language?", t.done_ms as "done_ms?",
                  t.finished_at as "finished_at?", j.status as "status?",
                  j.failure as "failure?"
           from video_sources s
           join brands b on b.id = s.brand_id
           left join workers w on w.id = s.worker_id
           left join transcripts t on t.source_id = s.id
           left join lateral (select status, failure from worker_jobs
                              where source_id = s.id and work->>'kind' = 'transcribe'
                              order by created_at desc limit 1) j on true
           where s.organisation_id = $1
           order by s.created_at desc, s.id"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| VideoSource {
            transcript: row.language.zip(row.done_ms).map(|(language, done_ms)| {
                let state = match (row.finished_at, row.status.as_deref()) {
                    (Some(_), _) => TranscriptState::Finished,
                    (None, Some("waiting" | "claimed")) => TranscriptState::Working,
                    (None, _) => TranscriptState::Stopped {
                        reason: row
                            .failure
                            .unwrap_or_else(|| "The worker that was on it was removed.".to_owned()),
                    },
                };
                TranscriptSummary {
                    language,
                    done_ms,
                    state,
                }
            }),
            id: row.id,
            name: row.name,
            brand: row.brand,
            duration_ms: row.duration_ms,
            width: row.width,
            height: row.height,
            has_sound: row.has_sound,
            worker: row.worker,
        })
        .collect())
}

/// Registers a video the worker has, and returns its id. The same content
/// registered before is the same video: it takes the new name and brand,
/// and is the worker's that registered it last, as are the jobs about it:
/// a worker that is on one ends it, and this one takes it over if that one
/// is silent.
pub async fn register(
    db: &PgPool,
    worker: CurrentWorker,
    source: &NewSource,
) -> Result<Uuid, SourcesError> {
    let name =
        Name::parse(&source.name).map_err(|_| SourcesError::Invalid("its name is not a name"))?;
    let duration_ms = i64::try_from(source.duration_ms)
        .ok()
        .filter(|ms| *ms > 0)
        .ok_or(SourcesError::Invalid("its length"))?;
    let positive = |value: u32, what| {
        i32::try_from(value)
            .ok()
            .filter(|value| *value > 0)
            .ok_or(SourcesError::Invalid(what))
    };
    let is_hash = source.content_hash.len() == 64
        && source
            .content_hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !is_hash {
        return Err(SourcesError::Invalid("its content hash"));
    }
    let brands = sqlx::query!(
        "select id, name from brands where organisation_id = $1 order by name",
        worker.organisation_id
    )
    .fetch_all(db)
    .await?;
    // Brands may differ only in case, so a name typed exactly comes first.
    let wanted = source.brand.trim();
    let Some(brand_id) = brands
        .iter()
        .find(|brand| brand.name == wanted)
        .or_else(|| {
            let wanted = wanted.to_lowercase();
            brands
                .iter()
                .find(|brand| brand.name.to_lowercase() == wanted)
        })
        .map(|brand| brand.id)
    else {
        return Err(SourcesError::UnknownBrand {
            name: source.brand.clone(),
            known: brands.into_iter().map(|brand| brand.name).collect(),
        });
    };
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "insert into video_sources
             (organisation_id, brand_id, worker_id, name, content_hash, duration_ms, width,
              height, frame_rate_numerator, frame_rate_denominator, has_sound)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         on conflict (organisation_id, content_hash)
         do update set brand_id = excluded.brand_id, worker_id = excluded.worker_id,
                       name = excluded.name
         returning id",
        worker.organisation_id,
        brand_id,
        worker.id,
        name.as_str(),
        source.content_hash,
        duration_ms,
        positive(source.width, "its width")?,
        positive(source.height, "its height")?,
        positive(source.frame_rate.numerator, "its frame rate")?,
        positive(source.frame_rate.denominator, "its frame rate")?,
        source.has_sound
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "update worker_jobs set for_worker_id = $2
         where source_id = $1 and status in ('waiting', 'claimed')",
        id,
        worker.id
    )
    .execute(&mut *tx)
    .await?;
    films::follow(&mut tx, worker, id).await?;
    // Stills and what a story needs may have waited for a worker that has
    // the video.
    stills::ask(&mut tx, worker.organisation_id, id).await?;
    let in_story = sqlx::query_scalar!(
        r#"select exists (select 1 from story_videos where source_id = $1) as "in_story!""#,
        id
    )
    .fetch_one(&mut *tx)
    .await?;
    if in_story {
        stories::prepare_video(&mut tx, worker.organisation_id, id).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// The videos a worker has.
pub async fn of_worker(db: &PgPool, worker: CurrentWorker) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "select id from video_sources where worker_id = $1",
        worker.id
    )
    .fetch_all(db)
    .await
}

/// Forgets a video. The file on the worker's computer is not touched.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), SourcesError> {
    let deleted = sqlx::query!(
        "delete from video_sources where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(SourcesError::NotFound);
    }
    Ok(())
}
