//! Clips that keep a deliverable's evidence after Twitch deletes the past
//! broadcast. Confirming a deliverable as delivered by its streams leaves a
//! clip waiting for each stretch of a stream that counted; the server clips
//! them from the past broadcast into the object store.

pub mod ytdlp;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use crate::contracts::ContractsError;
use crate::discovery::sampling::VOD_DAYS;
use crate::storage::{Object, ObjectStore, Part, StoreError};
use crate::video::readings;
use crate::video::transcripts::TranscriptState;

/// A stretch of a stream, in seconds into its broadcast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub stream_id: String,
    pub from_seconds: u32,
    pub to_seconds: u32,
}

/// Why a stretch could not be clipped, as the tool that clips said.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ClipError(pub String);

pub type ClipFuture<'a> = Pin<Box<dyn Future<Output = Result<(), ClipError>> + Send + 'a>>;

pub trait VodClipper: Send + Sync {
    /// Writes the part of the past broadcast at `vod_url` from `from_seconds`
    /// to `to_seconds` into a video file at `into`.
    fn clip<'a>(
        &'a self,
        vod_url: &'a str,
        from_seconds: u32,
        to_seconds: u32,
        into: &'a Path,
    ) -> ClipFuture<'a>;
}

/// How many times clipping a stretch fails before its clip is lost.
pub const MAX_CLIP_ATTEMPTS: i32 = 8;

/// How long clipping one stretch may take.
pub const CLIP_TIMEOUT: std::time::Duration = std::time::Duration::from_hours(2);

/// How often the server clips the clips that wait.
pub const CLIP_PERIOD: std::time::Duration = std::time::Duration::from_mins(15);

/// A clip of a confirmed deliverable's evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct EvidenceClip {
    pub id: Uuid,
    pub deliverable_id: Uuid,
    pub stream_id: String,
    pub from_seconds: u32,
    pub to_seconds: u32,
    pub state: ClipState,
    /// How far a worker went through it, once a member asked for that.
    pub reading: Option<TranscriptState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
#[ts(export)]
pub enum ClipState {
    Waiting {
        /// Why the last try failed, when one did.
        last_failure: Option<String>,
    },
    Kept {
        #[ts(type = "number")]
        size_bytes: u64,
    },
    Lost {
        reason: String,
    },
}

/// Leaves a clip waiting for each stretch, for `deliverable_id`, in place
/// of the clips it had from being confirmed before: those are left without
/// a deliverable, for the next round to delete with their objects.
///
/// # Errors
///
/// Fails when the database does.
///
/// # Panics
///
/// Never: a broadcast lasts far less than a century.
pub async fn leave_waiting(
    tx: &mut sqlx::PgConnection,
    organisation_id: Uuid,
    deliverable_id: Uuid,
    stretches: &[Stretch],
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update evidence_clips set deliverable_id = null where deliverable_id = $1",
        deliverable_id
    )
    .execute(&mut *tx)
    .await?;
    for stretch in stretches {
        sqlx::query!(
            "insert into evidence_clips
               (id, organisation_id, deliverable_id, stream_id, from_seconds, to_seconds)
             values ($1, $2, $3, $4, $5, $6)",
            Uuid::new_v4(),
            organisation_id,
            deliverable_id,
            stretch.stream_id,
            i32::try_from(stretch.from_seconds).expect("a broadcast lasts far less than a century"),
            i32::try_from(stretch.to_seconds).expect("a broadcast lasts far less than a century"),
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// The clips of a contract's deliverables, each deliverable's in the order
/// they were left waiting.
///
/// # Errors
///
/// [`ContractsError::NotFound`] when the organisation has no such contract.
///
/// # Panics
///
/// Never: the table keeps seconds and sizes from being negative, and the
/// state's columns consistent.
pub async fn of_contract(
    db: &PgPool,
    organisation_id: Uuid,
    contract_id: Uuid,
) -> Result<Vec<EvidenceClip>, ContractsError> {
    let mut tx = db.begin().await?;
    let exists = sqlx::query_scalar!(
        r#"select 1 as "one!" from contracts where organisation_id = $1 and id = $2"#,
        organisation_id,
        contract_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    if exists.is_none() {
        return Err(ContractsError::NotFound);
    }
    let rows = sqlx::query!(
        r#"select c.id, c.deliverable_id as "deliverable_id!", c.stream_id, c.from_seconds,
                  c.to_seconds, c.status, c.size_bytes, c.failure,
                  r.finished_at is not null as "read!", r.clip_id as "reading?",
                  j.failure as "reading_failure?"
           from evidence_clips c
           join deliverables d on d.id = c.deliverable_id
           left join clip_readings r on r.clip_id = c.id
           left join lateral (select failure from worker_jobs
                              where clip_id = c.id
                              order by created_at desc limit 1) j on true
           where c.organisation_id = $1 and d.contract_id = $2
           order by c.deliverable_id, c.created_at, c.from_seconds, c.stream_id"#,
        organisation_id,
        contract_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|row| EvidenceClip {
            reading: row
                .reading
                .map(|_| readings::state(row.read, row.reading_failure)),
            id: row.id,
            deliverable_id: row.deliverable_id,
            stream_id: row.stream_id,
            from_seconds: u32::try_from(row.from_seconds).expect("seconds are not negative"),
            to_seconds: u32::try_from(row.to_seconds).expect("seconds are not negative"),
            state: match row.status.as_str() {
                "waiting" => ClipState::Waiting {
                    last_failure: row.failure,
                },
                "kept" => ClipState::Kept {
                    size_bytes: u64::try_from(row.size_bytes.expect("a kept clip has a size"))
                        .expect("sizes are not negative"),
                },
                "lost" => ClipState::Lost {
                    reason: row.failure.expect("a lost clip says why"),
                },
                other => unreachable!("the table allows no clip status {other}"),
            },
        })
        .collect())
}

#[derive(Debug, thiserror::Error)]
pub enum OpenClipError {
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// A kept clip of the organisation's, to be read.
///
/// # Errors
///
/// [`OpenClipError::NotFound`] when the organisation has no such clip, or it
/// is not kept.
pub async fn open(
    db: &PgPool,
    store: &dyn ObjectStore,
    organisation_id: Uuid,
    clip_id: Uuid,
    part: Part,
) -> Result<Object, OpenClipError> {
    let key = sqlx::query_scalar!(
        r#"select object_key as "object_key!" from evidence_clips
           where organisation_id = $1 and id = $2 and status = 'kept'
             and deliverable_id is not null"#,
        organisation_id,
        clip_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(OpenClipError::NotFound)?;
    Ok(store.get(&key, part).await?)
}

/// What one round of clipping did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClipRound {
    pub kept: usize,
    /// Tries that failed, including those after which a clip was lost.
    pub failed: usize,
    /// Clips lost because there is no past broadcast to clip them from.
    pub without_broadcast: usize,
    /// Clips of deleted deliverables, deleted with their objects.
    pub deleted: usize,
}

/// Deletes the clips of deleted deliverables, loses the clips no past
/// broadcast is left to clip from, and clips the rest that wait, using
/// `scratch` for the files on their way to the store. A failed try leaves a
/// clip waiting for the next round, until it has failed
/// [`MAX_CLIP_ATTEMPTS`] times.
///
/// # Errors
///
/// Fails when the database or the scratch directory does; a failed clip or
/// store is counted instead.
///
/// # Panics
///
/// Never: the table keeps seconds from being negative, and a clip is far
/// smaller than 8 EiB.
pub async fn clip_round(
    db: &PgPool,
    clipper: &dyn VodClipper,
    store: &dyn ObjectStore,
    scratch: &Path,
) -> Result<ClipRound, ClipRoundError> {
    let mut round = ClipRound {
        deleted: delete_orphaned(db, store).await?,
        without_broadcast: lose_without_broadcast(db).await?,
        ..ClipRound::default()
    };
    tokio::fs::create_dir_all(scratch).await?;
    let waiting = sqlx::query!(
        r#"select c.id, c.from_seconds, c.to_seconds, v.url as "url!"
           from evidence_clips c
           join stream_vods v on v.stream_id = c.stream_id
           where c.status = 'waiting' and v.url is not null
           order by c.created_at, c.id"#
    )
    .fetch_all(db)
    .await?;
    for clip in waiting {
        let file = scratch.join(format!("{}.mp4", clip.id));
        let kept = keep(
            clipper,
            store,
            &clip.url,
            (clip.from_seconds, clip.to_seconds),
            &file,
            clip.id,
        )
        .await;
        match tokio::fs::remove_file(&file).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error.into());
            }
            _ => {}
        }
        match kept {
            Ok((key, size_bytes)) => {
                sqlx::query!(
                    "update evidence_clips
                     set status = 'kept', object_key = $2, size_bytes = $3, kept_at = now(),
                         failure = null
                     where id = $1",
                    clip.id,
                    key,
                    i64::try_from(size_bytes).expect("a clip is far smaller than 8 EiB")
                )
                .execute(db)
                .await?;
                round.kept += 1;
            }
            Err(failure) => {
                tracing::warn!(clip = %clip.id, %failure, "clipping failed");
                sqlx::query!(
                    "update evidence_clips
                     set attempts = attempts + 1, failure = $2,
                         status = case when attempts + 1 >= $3 then 'lost' else 'waiting' end
                     where id = $1",
                    clip.id,
                    failure,
                    MAX_CLIP_ATTEMPTS
                )
                .execute(db)
                .await?;
                round.failed += 1;
            }
        }
    }
    Ok(round)
}

#[derive(Debug, thiserror::Error)]
pub enum ClipRoundError {
    #[error("scratch directory: {0}")]
    Scratch(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Clips a stretch into `file` and keeps it in the store; returns its key
/// and size, or why it failed.
async fn keep(
    clipper: &dyn VodClipper,
    store: &dyn ObjectStore,
    vod_url: &str,
    (from_seconds, to_seconds): (i32, i32),
    file: &Path,
    clip_id: Uuid,
) -> Result<(String, u64), String> {
    clipper
        .clip(
            vod_url,
            u32::try_from(from_seconds).expect("seconds are not negative"),
            u32::try_from(to_seconds).expect("seconds are not negative"),
            file,
        )
        .await
        .map_err(|error| format!("Clipping failed: {error}"))?;
    let size_bytes = tokio::fs::metadata(file)
        .await
        .map_err(|error| format!("The clip was not written: {error}"))?
        .len();
    let key = format!("clips/{clip_id}.mp4");
    store
        .put(&key, file)
        .await
        .map_err(|error| format!("Keeping the clip failed: {error}"))?;
    Ok((key, size_bytes))
}

/// Deletes the clips without a deliverable, and their objects; returns how
/// many. A clip whose object cannot be deleted stays for the next round.
async fn delete_orphaned(db: &PgPool, store: &dyn ObjectStore) -> Result<usize, sqlx::Error> {
    let orphaned =
        sqlx::query!("select id, object_key from evidence_clips where deliverable_id is null")
            .fetch_all(db)
            .await?;
    let mut deleted = 0;
    for clip in orphaned {
        if let Some(key) = &clip.object_key
            && let Err(error) = store.delete(key).await
        {
            tracing::warn!(clip = %clip.id, %error, "deleting a clip's object failed");
            continue;
        }
        sqlx::query!("delete from evidence_clips where id = $1", clip.id)
            .execute(db)
            .await?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Loses the waiting clips of streams Twitch kept no past broadcast of, and
/// of streams no round saw in the last [`VOD_DAYS`] days whose past
/// broadcast was never found, since sampling no longer looks for it;
/// returns how many.
async fn lose_without_broadcast(db: &PgPool) -> Result<usize, sqlx::Error> {
    let lost = sqlx::query!(
        "update evidence_clips c
         set status = 'lost',
             failure = case when v.stream_id is null
                            then 'No past broadcast of the stream was found.'
                            else 'Twitch kept no past broadcast of the stream.' end
         from (select c2.id, v2.stream_id
               from evidence_clips c2
               left join stream_vods v2 on v2.stream_id = c2.stream_id
               where c2.status = 'waiting' and c2.deliverable_id is not null
                 and (v2.video_id is null)
                 and (v2.stream_id is not null
                      or not exists (select 1 from stream_samples s
                                     join sampling_rounds r on r.id = s.round_id
                                     where s.stream_id = c2.stream_id
                                       and r.started_at > now() - make_interval(days => $1)))) v
         where c.id = v.id",
        VOD_DAYS
    )
    .execute(db)
    .await?;
    Ok(usize::try_from(lost.rows_affected()).expect("a small count"))
}

/// Runs a round of clipping every [`CLIP_PERIOD`], logging what it did.
pub async fn keep_clipping(
    db: PgPool,
    clipper: Arc<dyn VodClipper>,
    store: Arc<dyn ObjectStore>,
    scratch: std::path::PathBuf,
) {
    let mut ticks = tokio::time::interval(CLIP_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match clip_round(&db, clipper.as_ref(), store.as_ref(), &scratch).await {
            Ok(round) => tracing::info!(
                kept = round.kept,
                failed = round.failed,
                without_broadcast = round.without_broadcast,
                deleted = round.deleted,
                "clipping round done"
            ),
            Err(error) => tracing::warn!(%error, "clipping round failed"),
        }
    }
}
