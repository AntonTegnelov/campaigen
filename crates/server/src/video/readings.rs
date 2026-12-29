//! Going through the clips that keep a deliverable's evidence: any of the
//! organisation's workers fetches a clip, transcribes it and takes a still
//! frame every few seconds.

use campaigen_worker_api::{Word, Work};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::jobs::{self, ReportError};
use super::stills::small_jpeg;
use super::transcripts::{self, Language, Standing, TranscriptState};
use super::workers::CurrentWorker;
use crate::storage::{Object, ObjectStore, Part, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum ReadingsError {
    #[error("not found")]
    NotFound,
    #[error(
        "no computer with every program it takes is there to go through it; see the Videos page"
    )]
    NoWorker,
    #[error("the clip is being checked")]
    AlreadyWorking,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has a worker go through a kept clip; returns the clip's contract. One
/// that was stopped goes on from where it was, and one that was finished is
/// gone through anew.
pub async fn ask(db: &PgPool, organisation_id: Uuid, clip_id: Uuid) -> Result<Uuid, ReadingsError> {
    let mut tx = db.begin().await?;
    let clip = sqlx::query!(
        "select d.contract_id
         from evidence_clips c join deliverables d on d.id = c.deliverable_id
         where c.organisation_id = $1 and c.id = $2 and c.status = 'kept'
         for update of c",
        organisation_id,
        clip_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ReadingsError::NotFound)?;
    // Asked only once the clip is locked, to see what another request that
    // held the lock left.
    let now = sqlx::query!(
        r#"select exists (select 1 from equipped_workers where organisation_id = $1) as "worker!",
                  exists (select 1 from worker_jobs
                          where clip_id = $2 and status in ('waiting', 'claimed'))
                  or exists (select 1 from clip_checks
                             where clip_id = $2 and status = 'waiting') as "working!""#,
        organisation_id,
        clip_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !now.worker {
        return Err(ReadingsError::NoWorker);
    }
    if now.working {
        return Err(ReadingsError::AlreadyWorking);
    }
    sqlx::query!(
        "delete from clip_readings where clip_id = $1 and finished_at is not null",
        clip_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "insert into clip_readings (clip_id) values ($1) on conflict (clip_id) do nothing",
        clip_id
    )
    .execute(&mut *tx)
    .await?;
    // The rest is set to how things stand when the job is claimed.
    let work = Work::ReadClip {
        clip_id,
        language: String::new(),
        brand: String::new(),
        from_ms: 0,
    };
    sqlx::query!(
        "insert into worker_jobs (organisation_id, clip_id, work) values ($1, $2, $3)",
        organisation_id,
        clip_id,
        Json(&work) as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(clip.contract_id)
}

/// How far a clip was gone through, by why its last job failed, if it did.
pub(crate) fn state(finished: bool, failure: Option<String>) -> TranscriptState {
    match failure {
        _ if finished => TranscriptState::Finished,
        Some(reason) => TranscriptState::Stopped { reason },
        None => TranscriptState::Working,
    }
}

/// How the reading of a clip stands.
pub(super) async fn standing(
    db: &mut PgConnection,
    clip_id: Uuid,
) -> Result<Standing, sqlx::Error> {
    // A clip whose deliverable was deleted is about no brand, until it is
    // deleted too.
    let reading = sqlx::query!(
        r#"select r.done_ms, r.language, coalesce(b.name, '') as "brand!"
           from clip_readings r
           join evidence_clips c on c.id = r.clip_id
           left join deliverables d on d.id = c.deliverable_id
           left join contracts o on o.id = d.contract_id
           left join campaign_groups g on g.id = o.group_id
           left join campaigns p on p.id = g.campaign_id
           left join brands b on b.id = p.brand_id
           where r.clip_id = $1"#,
        clip_id
    )
    .fetch_one(db)
    .await?;
    Ok(Standing {
        done_ms: u64::try_from(reading.done_ms).expect("a check keeps it from being negative"),
        language: reading.language,
        brand: reading.brand,
    })
}

/// Keeps what is said in a stretch of a clip, as
/// [`transcripts::keep_stretch`] does for a video.
pub(super) async fn keep_stretch(
    db: &mut PgConnection,
    clip_id: Uuid,
    from_ms: u64,
    to_ms: u64,
    language: Option<String>,
    words: &[Word],
) -> Result<bool, sqlx::Error> {
    let done = standing(db, clip_id).await?.done_ms;
    let Ok(language) = language.map(Language::try_from).transpose() else {
        return Ok(false);
    };
    if to_ms <= done {
        return Ok(true);
    }
    let Some(lines) = transcripts::lines_of_stretch(done, from_ms, to_ms, words) else {
        return Ok(false);
    };
    for line in lines {
        sqlx::query!(
            "insert into clip_lines (clip_id, from_ms, position, to_ms, text)
             values ($1, $2, $3, $4, $5)",
            clip_id,
            line.from_ms,
            line.position,
            line.to_ms,
            line.text
        )
        .execute(&mut *db)
        .await?;
    }
    sqlx::query!(
        "update clip_readings
         set done_ms = $2,
             language = case when language = 'auto' then coalesce($3, language)
                             else language end
         where clip_id = $1",
        clip_id,
        i64::try_from(to_ms).expect("the lines of the stretch were checked"),
        language.map(|language| language.as_str().to_owned())
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// Keeps a still frame of a clip. One from a moment that has one is left
/// as it is. Returns whether it is a small JPEG.
pub(super) async fn keep_frame(
    db: &mut PgConnection,
    clip_id: Uuid,
    at_ms: u64,
    jpeg_base64: &str,
) -> Result<bool, sqlx::Error> {
    let (Some(jpeg), Ok(at_ms)) = (small_jpeg(jpeg_base64), i64::try_from(at_ms)) else {
        return Ok(false);
    };
    sqlx::query!(
        "insert into clip_frames (clip_id, at_ms, jpeg) values ($1, $2, $3)
         on conflict (clip_id, at_ms) do nothing",
        clip_id,
        at_ms,
        jpeg
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// Marks the clip as gone through, which leaves its check waiting.
pub(super) async fn finish(db: &mut PgConnection, clip_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update clip_readings set finished_at = now() where clip_id = $1",
        clip_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!("insert into clip_checks (clip_id) values ($1)", clip_id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error(transparent)]
    Claim(#[from] ReportError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The clip the worker holds a claim to go through.
pub async fn fetch(
    db: &PgPool,
    store: &dyn ObjectStore,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Object, FetchError> {
    let clip_id = jobs::reading(&mut *db.acquire().await?, worker, claim_id).await?;
    let key = sqlx::query_scalar!(
        r#"select object_key as "key!" from evidence_clips where id = $1"#,
        clip_id
    )
    .fetch_one(db)
    .await?;
    Ok(store.get(&key, Part::Whole).await?)
}
