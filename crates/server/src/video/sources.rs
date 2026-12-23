//! The videos shorts are made from. A worker registers a file on its own
//! computer; only what describes it comes here.

use campaigen_worker_api::NewSource;
use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use super::workers::CurrentWorker;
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
    sqlx::query_as!(
        VideoSource,
        r#"select s.id, s.name, b.name as brand, s.duration_ms, s.width, s.height, s.has_sound,
                  w.name as "worker?"
           from video_sources s
           join brands b on b.id = s.brand_id
           left join workers w on w.id = s.worker_id
           where s.organisation_id = $1
           order by s.created_at desc, s.id"#,
        organisation_id
    )
    .fetch_all(db)
    .await
}

/// Registers a video the worker has, and returns its id. The same content
/// registered before is the same video: it takes the new name and brand,
/// and is the worker's that registered it last.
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
    Ok(sqlx::query_scalar!(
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
    .fetch_one(db)
    .await?)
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
