//! Shorts: approved cuts rendered upright with subtitles by the worker that
//! has the video. The finished file is kept in the object store, and a
//! member accepts it or asks for another.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use campaigen_worker_api::{MAX_SHORT_BYTES, Short, Word, Work};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use ts_rs::TS;
use uuid::Uuid;

use super::jobs::{self, ReportError};
use super::workers::CurrentWorker;
use crate::storage::{Object, ObjectStore, Part, StoreError};

/// How often the files of shorts that belong to no cut are deleted.
const DELETE_PERIOD: Duration = Duration::from_hours(1);

/// How a short is framed.
#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct ShortInput {
    /// Where the part of the picture that is kept lies, in thousandths of
    /// the way from the left or the top; null to show the whole picture over
    /// a blurred copy of itself.
    pub crop_at: Option<u16>,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct ShortAcceptance {
    pub accepted: bool,
}

/// The finished short of a cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct VideoShort {
    pub id: Uuid,
    pub crop_at: Option<i32>,
    #[ts(type = "number")]
    pub size_bytes: i64,
    pub accepted: bool,
}

/// A short that is not finished. Once it is, it takes the place of the one
/// the cut has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ShortRender {
    pub crop_at: Option<i32>,
    /// Why rendering it failed; null while the worker renders it, or will
    /// when it runs.
    pub failure: Option<String>,
}

/// What a cut was and is rendered as.
#[derive(Debug, Default)]
pub(super) struct CutShorts {
    pub finished: Option<VideoShort>,
    pub unfinished: Option<ShortRender>,
}

/// Where a short's file is in the object store.
fn key(id: Uuid) -> String {
    format!("shorts/{id}.mp4")
}

#[derive(Debug, thiserror::Error)]
pub enum ShortsError {
    #[error("not found")]
    NotFound,
    #[error("where to crop is between 0 and 1000")]
    InvalidCrop,
    #[error("the video is being transcribed; its subtitles come from the transcript")]
    NoTranscript,
    #[error("no computer has the video; add it again with campaigen-worker add")]
    NoWorker,
    /// Only an approved cut is rendered.
    #[error("the cut is not approved")]
    NotApproved,
    #[error("the short is being rendered")]
    AlreadyWorking,
    /// An accepted short is replaced only once that is taken back.
    #[error("the short was accepted")]
    Accepted,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has the worker that has the video render an approved cut; returns the
/// cut's video. The short the cut has stays until this one is finished. The ends and the words are
/// settled now, so a transcript made anew meanwhile changes nothing.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    cut_id: Uuid,
    input: ShortInput,
) -> Result<Uuid, ShortsError> {
    if input.crop_at.is_some_and(|at| at > 1000) {
        return Err(ShortsError::InvalidCrop);
    }
    let mut tx = db.begin().await?;
    let cut = sqlx::query!(
        r#"select c.source_id, c.from_ms, c.to_ms, c.status, s.worker_id, s.content_hash,
                  exists (select 1 from transcripts t
                          where t.source_id = s.id and t.finished_at is not null)
                      as "transcribed!"
           from video_cuts c join video_sources s on s.id = c.source_id
           where c.organisation_id = $1 and c.id = $2
           for update of c"#,
        organisation_id,
        cut_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    if cut.status != "approved" {
        return Err(ShortsError::NotApproved);
    }
    if !cut.transcribed {
        return Err(ShortsError::NoTranscript);
    }
    let worker_id = cut.worker_id.ok_or(ShortsError::NoWorker)?;
    let others = sqlx::query!(
        r#"select r.accepted_at is not null as "accepted!",
                  exists (select 1 from worker_jobs j
                          where j.work->>'kind' = 'render' and j.work->>'render_id' = r.id::text
                            and j.status in ('waiting', 'claimed')) as "working!"
           from short_renders r where r.cut_id = $1 for update"#,
        cut_id
    )
    .fetch_all(&mut *tx)
    .await?;
    if others.iter().any(|other| other.accepted) {
        return Err(ShortsError::Accepted);
    }
    if others.iter().any(|other| other.working) {
        return Err(ShortsError::AlreadyWorking);
    }
    sqlx::query!(
        "update short_renders set cut_id = null where cut_id = $1 and size_bytes is null",
        cut_id
    )
    .execute(&mut *tx)
    .await?;
    let render_id = sqlx::query_scalar!(
        "insert into short_renders (organisation_id, cut_id, crop_at) values ($1, $2, $3)
         returning id",
        organisation_id,
        cut_id,
        input.crop_at.map(i32::from)
    )
    .fetch_one(&mut *tx)
    .await?;
    let short = Short {
        from_ms: moment(cut.from_ms),
        to_ms: moment(cut.to_ms),
        crop_at: input.crop_at,
        words: said_in(&mut tx, cut.source_id, cut.from_ms, cut.to_ms).await?,
    };
    let work = Work::Render {
        source_id: cut.source_id,
        content_hash: cut.content_hash,
        render_id,
        short,
    };
    jobs::ask_worker(
        &mut tx,
        organisation_id,
        worker_id,
        Some(cut.source_id),
        &work,
    )
    .await?;
    tx.commit().await?;
    Ok(cut.source_id)
}

/// A stored moment as the worker takes it.
fn moment(ms: i64) -> u64 {
    u64::try_from(ms).expect("a check keeps moments from being negative")
}

/// The words said between two moments of a video, in order. A word belongs
/// where its middle is, since a corrected one may reach over a cut's end.
async fn said_in(
    db: &mut PgConnection,
    source_id: Uuid,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<Word>, sqlx::Error> {
    let words = sqlx::query_scalar!(
        r#"select w as "word!: Json<Word>"
           from transcript_lines l, jsonb_array_elements(l.words) with ordinality as said (w, i)
           where l.source_id = $1 and l.from_ms < $3 and l.to_ms > $2
             and ((w->>'from_ms')::bigint + (w->>'to_ms')::bigint) / 2 between $2 and $3
           order by (w->>'from_ms')::bigint, i"#,
        source_id,
        from_ms,
        to_ms
    )
    .fetch_all(db)
    .await?;
    Ok(words.into_iter().map(|word| word.0).collect())
}

/// The shorts of a video's cuts, by cut.
pub(super) async fn of_source(
    db: &PgPool,
    source_id: Uuid,
) -> Result<HashMap<Uuid, CutShorts>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select c.id as cut_id, r.id, r.crop_at, r.size_bytes,
                  r.accepted_at is not null as "accepted!", j.id as "job?", j.failure
           from video_cuts c
           join short_renders r on r.cut_id = c.id
           left join worker_jobs j
             on j.work->>'kind' = 'render' and j.work->>'render_id' = r.id::text
           where c.source_id = $1"#,
        source_id
    )
    .fetch_all(db)
    .await?;
    let mut shorts: HashMap<Uuid, CutShorts> = HashMap::new();
    for row in rows {
        let of_cut = shorts.entry(row.cut_id).or_default();
        if let Some(size_bytes) = row.size_bytes {
            of_cut.finished = Some(VideoShort {
                id: row.id,
                crop_at: row.crop_at,
                size_bytes,
                accepted: row.accepted,
            });
        } else {
            of_cut.unfinished = Some(ShortRender {
                crop_at: row.crop_at,
                failure: match row.job {
                    Some(_) => row.failure,
                    // A worker's jobs go with it.
                    None => Some("The worker that was to render it was removed.".to_owned()),
                },
            });
        }
    }
    Ok(shorts)
}

/// Takes the shorts away from a cut that is no longer approved, and the job
/// from a worker that renders one. Returns false, having changed something
/// that must not be kept, when its short was accepted.
pub(super) async fn drop_for_cut(db: &mut PgConnection, cut_id: Uuid) -> Result<bool, sqlx::Error> {
    drop_unfinished(db, cut_id).await?;
    sqlx::query!(
        "update short_renders set cut_id = null where cut_id = $1 and accepted_at is null",
        cut_id
    )
    .execute(&mut *db)
    .await?;
    let accepted = sqlx::query_scalar!(
        r#"select exists (select 1 from short_renders where cut_id = $1) as "accepted!""#,
        cut_id
    )
    .fetch_one(db)
    .await?;
    Ok(!accepted)
}

/// Takes the short that is not finished away from its cut, and its job from
/// the worker. The job goes first: a worker that uploads locks it first too.
async fn drop_unfinished(db: &mut PgConnection, cut_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "delete from worker_jobs
         where work->>'kind' = 'render'
           and work->>'render_id' in (select id::text from short_renders
                                      where cut_id = $1 and size_bytes is null)",
        cut_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "update short_renders set cut_id = null where cut_id = $1 and size_bytes is null",
        cut_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes in the file a worker uploads for the short it renders, which then
/// takes the place of the one its cut has. The file waits in `scratch` until
/// all of it has arrived. A short that has its file already keeps that one,
/// since a member may have accepted it.
pub async fn receive(
    db: &PgPool,
    store: &dyn ObjectStore,
    scratch: &Path,
    worker: CurrentWorker,
    claim_id: Uuid,
    upload: impl AsyncRead + Unpin,
) -> Result<(), ReceiveError> {
    // Asked first, so nothing is taken in from a worker without a claim.
    jobs::rendering(&mut *db.acquire().await?, worker, claim_id).await?;
    tokio::fs::create_dir_all(scratch).await?;
    let file = TemporaryFile(scratch.join(format!("{}.mp4", Uuid::new_v4())));
    let size_bytes = write_upload(&file.0, upload).await?;
    let mut tx = db.begin().await?;
    // The job stays locked until the file has its place in the database, so
    // a short that is dropped meanwhile is dropped with its file.
    let render_id = jobs::rendering(&mut tx, worker, claim_id).await?;
    if is_finished(&mut tx, render_id).await? {
        return Ok(());
    }
    store.put(&key(render_id), &file.0).await?;
    sqlx::query!(
        "update short_renders set cut_id = null
         where size_bytes is not null
           and cut_id = (select cut_id from short_renders where id = $1)",
        render_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "update short_renders set size_bytes = $2 where id = $1",
        render_id,
        size_bytes
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Writes an MP4 file of at most [`MAX_SHORT_BYTES`], and returns its size.
async fn write_upload(path: &Path, upload: impl AsyncRead + Unpin) -> Result<i64, ReceiveError> {
    let mut start = Vec::new();
    let mut upload = upload.take(MAX_SHORT_BYTES + 1);
    (&mut upload)
        .take(8)
        .read_to_end(&mut start)
        .await
        .map_err(ReceiveError::BrokenOff)?;
    if start.get(4..8) != Some(b"ftyp") {
        return Err(ReceiveError::NotAnMp4);
    }
    let mut file = tokio::fs::File::create(path).await?;
    file.write_all(&start).await?;
    let mut size = 8;
    let mut piece = vec![0; 64 * 1024];
    loop {
        let read = upload
            .read(&mut piece)
            .await
            .map_err(ReceiveError::BrokenOff)?;
        if read == 0 {
            break;
        }
        file.write_all(&piece[..read]).await?;
        size += read as u64;
    }
    file.flush().await?;
    if size > MAX_SHORT_BYTES {
        return Err(ReceiveError::TooLarge);
    }
    Ok(i64::try_from(size).expect("it is within the limit"))
}

/// A file that is deleted when it is done with, also when the upload ends
/// early.
struct TemporaryFile(PathBuf);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.0) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(file = %self.0.display(), %error, "an upload was left");
            }
            _ => {}
        }
    }
}

/// Why an upload was not taken in.
#[derive(Debug, thiserror::Error)]
pub enum ReceiveError {
    #[error("the file is not an MP4 video")]
    NotAnMp4,
    #[error("the file is too large")]
    TooLarge,
    #[error("the file did not arrive whole: {0}")]
    BrokenOff(std::io::Error),
    #[error(transparent)]
    Claim(#[from] ReportError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("an upload could not be written: {0}")]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Whether the file of a render was uploaded.
pub(super) async fn is_finished(
    db: &mut PgConnection,
    render_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select exists (select 1 from short_renders where id = $1 and size_bytes is not null)
               as "finished!""#,
        render_id
    )
    .fetch_one(db)
    .await
}

/// Accepts a finished short, or takes that back; returns its video. Another
/// that is being rendered for its cut is dropped when it is accepted.
pub async fn accept(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
    acceptance: ShortAcceptance,
) -> Result<Uuid, ShortsError> {
    let mut tx = db.begin().await?;
    let cut_id = sqlx::query_scalar!(
        r#"select cut_id as "cut_id!" from short_renders
           where organisation_id = $1 and id = $2 and cut_id is not null"#,
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    if acceptance.accepted {
        drop_unfinished(&mut tx, cut_id).await?;
    }
    let source_id = sqlx::query_scalar!(
        "update short_renders r
         set accepted_by = $2, accepted_at = case when $2::uuid is null then null else now() end
         from video_cuts c
         where r.id = $1 and r.size_bytes is not null and c.id = r.cut_id
         returning c.source_id",
        id,
        acceptance.accepted.then_some(user_id)
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    tx.commit().await?;
    Ok(source_id)
}

/// The file of a rendered short.
pub async fn open(
    db: &PgPool,
    store: &dyn ObjectStore,
    organisation_id: Uuid,
    id: Uuid,
    part: Part,
) -> Result<Object, ShortsError> {
    let id = sqlx::query_scalar!(
        "select id from short_renders
         where organisation_id = $1 and id = $2 and cut_id is not null
           and size_bytes is not null",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ShortsError::NotFound)?;
    Ok(store.get(&key(id), part).await?)
}

/// Deletes the shorts that belong to no cut any more, and their files;
/// returns how many. One whose file cannot be deleted stays for the next
/// round.
pub async fn delete_dropped(db: &PgPool, store: &dyn ObjectStore) -> Result<usize, sqlx::Error> {
    let dropped = sqlx::query_scalar!("select id from short_renders where cut_id is null")
        .fetch_all(db)
        .await?;
    let mut deleted = 0;
    for id in dropped {
        // Also of one without a size: its upload may have been cut short.
        if let Err(error) = store.delete(&key(id)).await {
            tracing::warn!(short = %id, %error, "deleting a short's file failed");
            continue;
        }
        sqlx::query!("delete from short_renders where id = $1", id)
            .execute(db)
            .await?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Deletes dropped shorts every hour.
pub async fn keep_deleting_dropped(db: PgPool, store: Arc<dyn ObjectStore>) {
    let mut rounds = tokio::time::interval(DELETE_PERIOD);
    loop {
        rounds.tick().await;
        match delete_dropped(&db, store.as_ref()).await {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "dropped shorts were deleted"),
            Err(error) => tracing::error!(%error, "deleting dropped shorts failed"),
        }
    }
}
