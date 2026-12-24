//! The part of a video a narration is spoken over, as a small silent video
//! that a browser plays while a person records.

use std::path::Path;

use campaigen_worker_api::{MAX_PREVIEW_BYTES, Work};
use serde::Serialize;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use tokio::io::AsyncRead;
use ts_rs::TS;
use uuid::Uuid;

use super::jobs;
use super::shorts::moment;
use super::uploads::{ReceiveError, delete_files, take_in_mp4};
use super::workers::CurrentWorker;
use crate::storage::{Object, ObjectStore, Part, StoreError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum NarrationPreview {
    /// The worker that has the video makes it, or will when it runs.
    Working,
    Stopped {
        reason: String,
    },
    Ready {
        id: Uuid,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum PreviewsError {
    #[error("not found")]
    NotFound,
    #[error("no computer has the video; add it again with campaigen-worker add")]
    NoWorker,
    #[error("the picture is being made")]
    AlreadyWorking,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Where a preview's file is in the object store.
fn key(id: Uuid) -> String {
    format!("previews/{id}.mp4")
}

/// Has the worker that has the video make the narration's preview, unless
/// it has one; returns its video.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    narration_id: Uuid,
) -> Result<Uuid, PreviewsError> {
    let mut tx = db.begin().await?;
    let narration = sqlx::query!(
        "select n.source_id, n.from_ms, n.to_ms, s.worker_id, s.content_hash
         from narrations n join video_sources s on s.id = n.source_id
         where n.organisation_id = $1 and n.id = $2
         for no key update of n",
        organisation_id,
        narration_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PreviewsError::NotFound)?;
    match of_narration(&mut tx, narration_id).await? {
        Some(NarrationPreview::Ready { .. }) => return Ok(narration.source_id),
        Some(NarrationPreview::Working) => return Err(PreviewsError::AlreadyWorking),
        Some(NarrationPreview::Stopped { .. }) | None => {}
    }
    let worker_id = narration.worker_id.ok_or(PreviewsError::NoWorker)?;
    forget(&mut tx, narration_id).await?;
    let preview_id = sqlx::query_scalar!(
        "insert into narration_previews (organisation_id, narration_id) values ($1, $2)
         returning id",
        organisation_id,
        narration_id
    )
    .fetch_one(&mut *tx)
    .await?;
    let work = Work::Preview {
        source_id: narration.source_id,
        content_hash: narration.content_hash,
        preview_id,
        from_ms: moment(narration.from_ms),
        to_ms: moment(narration.to_ms),
    };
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

/// How a narration's preview stands.
pub(super) async fn of_narration(
    db: &mut PgConnection,
    narration_id: Uuid,
) -> Result<Option<NarrationPreview>, sqlx::Error> {
    let preview = sqlx::query!(
        r#"select p.id, p.size_bytes is not null as "ready!", j.id as "job?", j.failure as "failure?"
           from narration_previews p
           left join worker_jobs j
             on j.work->>'kind' = 'preview' and j.work->>'preview_id' = p.id::text
           where p.narration_id = $1"#,
        narration_id
    )
    .fetch_optional(db)
    .await?;
    Ok(preview.map(|row| match (row.job, row.failure) {
        _ if row.ready => NarrationPreview::Ready { id: row.id },
        (_, Some(reason)) => NarrationPreview::Stopped { reason },
        (Some(_), None) => NarrationPreview::Working,
        // A worker's jobs go with it.
        (None, None) => NarrationPreview::Stopped {
            reason: "The worker that was to make it was removed.".to_owned(),
        },
    }))
}

/// Drops the preview of a part that changed, and the work on it. The job
/// goes first: a worker that uploads locks it first too.
pub(super) async fn forget(db: &mut PgConnection, narration_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "delete from worker_jobs where narration_id = $1 and work->>'kind' = 'preview'",
        narration_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "update narration_previews set narration_id = null where narration_id = $1",
        narration_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes in the preview a worker made, unless it is there already.
pub async fn receive(
    db: &PgPool,
    store: &dyn ObjectStore,
    scratch: &Path,
    worker: CurrentWorker,
    claim_id: Uuid,
    upload: impl AsyncRead + Unpin,
) -> Result<(), ReceiveError> {
    // Asked first, so nothing is taken in from a worker without a claim.
    jobs::previewing(&mut *db.acquire().await?, worker, claim_id).await?;
    let upload = take_in_mp4(scratch, upload, MAX_PREVIEW_BYTES).await?;
    let mut tx = db.begin().await?;
    // The job stays locked until the file has its place in the database, so
    // a preview that is dropped meanwhile is dropped with its file.
    let preview_id = jobs::previewing(&mut tx, worker, claim_id).await?;
    if is_finished(&mut tx, preview_id).await? {
        return Ok(());
    }
    store.put(&key(preview_id), upload.path()).await?;
    sqlx::query!(
        "update narration_previews set size_bytes = $2 where id = $1",
        preview_id,
        upload.size_bytes
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Whether the file of a preview was uploaded.
pub(super) async fn is_finished(
    db: &mut PgConnection,
    preview_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select exists (select 1 from narration_previews
                          where id = $1 and size_bytes is not null) as "finished!""#,
        preview_id
    )
    .fetch_one(db)
    .await
}

/// The file of a preview.
pub async fn open(
    db: &PgPool,
    store: &dyn ObjectStore,
    organisation_id: Uuid,
    id: Uuid,
    part: Part,
) -> Result<Object, PreviewsError> {
    let id = sqlx::query_scalar!(
        "select id from narration_previews
         where organisation_id = $1 and id = $2 and narration_id is not null
           and size_bytes is not null",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PreviewsError::NotFound)?;
    Ok(store.get(&key(id), part).await?)
}

/// Deletes the previews that belong to no narration any more, and their
/// files; returns how many.
pub async fn delete_dropped(db: &PgPool, store: &dyn ObjectStore) -> Result<usize, sqlx::Error> {
    let dropped =
        sqlx::query_scalar!("select id from narration_previews where narration_id is null")
            .fetch_all(db)
            .await?;
    let gone = delete_files(store, dropped.into_iter().map(|id| (id, key(id)))).await;
    sqlx::query!("delete from narration_previews where id = any($1)", &gone)
        .execute(db)
        .await?;
    Ok(gone.len())
}
