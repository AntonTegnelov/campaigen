//! Files that arrive over the network for the object store: what workers
//! make, and what browsers record.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use super::jobs::ReportError;
use super::{previews, shorts, takes};
use crate::storage::{ObjectStore, StoreError};

/// How often the files that belong to nothing are deleted.
const DELETE_PERIOD: Duration = Duration::from_hours(1);

/// How a file starts, which tells what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Mp4,
    WebM,
}

impl Format {
    fn of(start: &[u8]) -> Option<Self> {
        if start.get(4..8) == Some(b"ftyp") {
            Some(Self::Mp4)
        } else if start.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
            Some(Self::WebM)
        } else {
            None
        }
    }
}

/// Why an upload was not taken in.
#[derive(Debug, thiserror::Error)]
pub enum ReceiveError {
    #[error("the file is not an MP4 video")]
    NotAnMp4,
    #[error("the file is no recording this server knows")]
    UnknownFormat,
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

/// An upload that arrived whole, in a file that is deleted when it is done
/// with.
pub(super) struct Upload {
    file: TemporaryFile,
    pub format: Format,
    pub size_bytes: i64,
}

impl Upload {
    pub fn path(&self) -> &Path {
        &self.file.0
    }
}

/// Writes an upload of at most `limit` bytes into a file in `scratch`.
pub(super) async fn take_in(
    scratch: &Path,
    upload: impl AsyncRead + Unpin,
    limit: u64,
) -> Result<Upload, ReceiveError> {
    tokio::fs::create_dir_all(scratch).await?;
    let mut start = Vec::new();
    let mut upload = upload.take(limit + 1);
    (&mut upload)
        .take(8)
        .read_to_end(&mut start)
        .await
        .map_err(ReceiveError::BrokenOff)?;
    let format = Format::of(&start).ok_or(ReceiveError::UnknownFormat)?;
    let kept = TemporaryFile(scratch.join(Uuid::new_v4().to_string()));
    let mut file = tokio::fs::File::create(&kept.0).await?;
    file.write_all(&start).await?;
    let mut size = start.len() as u64;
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
    if size > limit {
        return Err(ReceiveError::TooLarge);
    }
    Ok(Upload {
        file: kept,
        format,
        size_bytes: i64::try_from(size).expect("it is within the limit"),
    })
}

/// [`take_in`] of what has to be an MP4 file.
pub(super) async fn take_in_mp4(
    scratch: &Path,
    upload: impl AsyncRead + Unpin,
    limit: u64,
) -> Result<Upload, ReceiveError> {
    match take_in(scratch, upload, limit).await {
        Ok(upload) if upload.format == Format::Mp4 => Ok(upload),
        Ok(_) | Err(ReceiveError::UnknownFormat) => Err(ReceiveError::NotAnMp4),
        Err(error) => Err(error),
    }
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

/// Deletes files from the store; returns whose are gone. One that cannot be
/// deleted stays for the next round.
pub(super) async fn delete_files(
    store: &dyn ObjectStore,
    files: impl IntoIterator<Item = (Uuid, String)>,
) -> Vec<Uuid> {
    let mut gone = Vec::new();
    for (id, key) in files {
        match store.delete(&key).await {
            Ok(()) => gone.push(id),
            Err(error) => tracing::warn!(key, %error, "deleting a file failed"),
        }
    }
    gone
}

/// Deletes the shorts, previews and takes that belong to nothing any more,
/// with their files, every hour.
pub async fn keep_deleting_dropped(db: PgPool, store: Arc<dyn ObjectStore>) {
    let mut rounds = tokio::time::interval(DELETE_PERIOD);
    loop {
        rounds.tick().await;
        let store = store.as_ref();
        for (what, deleted) in [
            ("shorts", shorts::delete_dropped(&db, store).await),
            ("previews", previews::delete_dropped(&db, store).await),
            ("takes", takes::delete_dropped(&db, store).await),
        ] {
            match deleted {
                Ok(0) => {}
                Ok(deleted) => tracing::info!(what, deleted, "dropped files were deleted"),
                Err(error) => tracing::error!(what, %error, "deleting dropped files failed"),
            }
        }
    }
}
