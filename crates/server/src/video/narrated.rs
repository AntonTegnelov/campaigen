//! The narrated video: a narration's chosen take laid over its part of the
//! video, with the script as subtitles.

use campaigen_worker_api::{Framing, Narrated, Work};
use serde::Deserialize;
use sqlx::PgPool;
use sqlx::types::Json;
use ts_rs::TS;
use uuid::Uuid;

use super::shorts::{Owner, ShortsError, make_room, moment};

/// How a narrated video is made.
#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct NarratedInput {
    pub framing: FramingInput,
    /// Whether the video's own sound is heard low beneath the narration.
    pub original_sound: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum FramingInput {
    /// Upright, with the whole picture over a blurred copy of itself.
    Whole,
    /// Upright, with only a part of the picture.
    Cropped {
        /// Where that part lies, in thousandths of the way from the left or
        /// the top.
        at: u16,
    },
    /// As wide as videos are on YouTube.
    Wide,
}

/// Has the worker that has the video lay the chosen take over its part;
/// returns the video. The narrated video there is stays until this one is
/// finished.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    narration_id: Uuid,
    input: NarratedInput,
) -> Result<Uuid, ShortsError> {
    let (framing, crop_at) = match input.framing {
        FramingInput::Whole => (Framing::Whole, None),
        FramingInput::Cropped { at } if at <= 1000 => (Framing::Cropped { at }, Some(at)),
        FramingInput::Cropped { .. } => return Err(ShortsError::InvalidCrop),
        FramingInput::Wide => (Framing::Wide, None),
    };
    let mut tx = db.begin().await?;
    let narration = sqlx::query!(
        "select n.source_id, n.from_ms, n.to_ms, n.take_id, s.worker_id, s.content_hash,
                s.has_sound, b.name as brand
         from narrations n
         join video_sources s on s.id = n.source_id
         join brands b on b.id = s.brand_id
         where n.organisation_id = $1 and n.id = $2
         for no key update of n",
        organisation_id,
        narration_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    let take_id = narration.take_id.ok_or(ShortsError::NoTake)?;
    let take = sqlx::query!(
        "select offset_ms, script, language from narration_takes where id = $1",
        take_id
    )
    .fetch_one(&mut *tx)
    .await?;
    let worker_id = narration.worker_id.ok_or(ShortsError::NoWorker)?;
    make_room(&mut tx, Owner::Narration(narration_id)).await?;
    let original_sound = input.original_sound && narration.has_sound;
    let render_id = sqlx::query_scalar!(
        "insert into short_renders (organisation_id, narration_id, crop_at, wide, original_sound)
         values ($1, $2, $3, $4, $5) returning id",
        organisation_id,
        narration_id,
        crop_at.map(i32::from),
        framing == Framing::Wide,
        original_sound
    )
    .fetch_one(&mut *tx)
    .await?;
    let work = Work::Narrate {
        source_id: narration.source_id,
        content_hash: narration.content_hash,
        render_id,
        take_id,
        narrated: Narrated {
            from_ms: moment(narration.from_ms),
            to_ms: moment(narration.to_ms),
            framing,
            original_sound,
            offset_ms: moment(i64::from(take.offset_ms)),
            script: take.script,
            language: take.language,
            brand: narration.brand,
        },
    };
    // With its narration, so it goes with it.
    sqlx::query!(
        "insert into worker_jobs (organisation_id, for_worker_id, source_id, narration_id, work)
         values ($1, $2, $3, $4, $5)",
        organisation_id,
        worker_id,
        narration.source_id,
        narration_id,
        Json(&work) as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(narration.source_id)
}
