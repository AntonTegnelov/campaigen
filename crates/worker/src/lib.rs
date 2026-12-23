//! The video worker: claims jobs from a Campaigen server and does them on
//! the machine it runs on.

pub mod library;
pub mod media;
pub mod server;
pub mod tools;

use std::path::{Path, PathBuf};
use std::time::Duration;

use campaigen_worker_api::{ClaimedJob, NewSource, Outcome, REPORT_PERIOD, Report, Work};
use uuid::Uuid;

use library::{Library, LibraryError};
use media::MediaError;
use server::{Server, ServerError};
use tools::Tools;

/// How long the worker waits before it asks for a job again when there was
/// none, or when the server could not be reached.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10);

/// How many times the end of a job is reported before it is given up; the
/// server then hands the job out again.
const END_REPORT_ATTEMPTS: u32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error("{0:?} is not a name this can remember; rename the file or its folder")]
    UnreadableName(PathBuf),
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error(transparent)]
    Library(#[from] LibraryError),
}

/// Registers the video at `file` with the server, about the brand named
/// `brand`, and remembers where it is. Adding a file that was moved or
/// renamed since finds the same video again.
///
/// # Errors
///
/// When the file is not a video, or the server does not take it.
pub async fn add(
    server: &Server,
    library: &Library,
    ffprobe: &Path,
    file: &Path,
    brand: &str,
) -> Result<Uuid, AddError> {
    let file = std::path::absolute(file).map_err(|error| MediaError::File(file.into(), error))?;
    let path = file
        .to_str()
        .ok_or_else(|| AddError::UnreadableName(file.clone()))?
        .to_owned();
    let media = media::probe(ffprobe, &file).await?;
    let name = file.file_stem().unwrap_or(file.as_os_str());
    let name = name.to_string_lossy().into_owned();
    let source = NewSource {
        brand: brand.to_owned(),
        name,
        content_hash: media::content_hash(&file)?,
        duration_ms: media.duration_ms,
        width: media.width,
        height: media.height,
        frame_rate: media.frame_rate,
        has_sound: media.has_sound,
    };
    // Opened first, so a list that cannot be kept stops the video from being
    // registered as on this computer.
    let list = library.open()?;
    let id = server.register(&source).await?;
    list.remember(id, &path)?;
    Ok(id)
}

/// Claims a job and does it. Returns whether there was one.
///
/// # Errors
///
/// When the server cannot be reached or refuses the worker. A job that
/// fails is reported to the server, and is no error here.
pub async fn work_once(server: &Server, tools: &dyn Tools) -> Result<bool, ServerError> {
    let Some(job) = server.claim().await? else {
        return Ok(false);
    };
    tracing::info!(claim = %job.claim_id, work = ?job.work, "working");
    let report = tokio::select! {
        done = work_on(&job, tools) => match done {
            Ok(outcome) => Report::Done { outcome },
            Err(reason) => Report::Failed { reason },
        },
        lost = keep_claim(server, &job) => {
            tracing::warn!(claim = %job.claim_id, error = %lost, "stopped: the job is not ours any more");
            return Ok(true);
        }
    };
    if let Report::Failed { reason } = &report {
        tracing::warn!(claim = %job.claim_id, reason, "the job failed");
    }
    end(server, &job, &report).await?;
    Ok(true)
}

async fn work_on(job: &ClaimedJob, tools: &dyn Tools) -> Result<Outcome, String> {
    match job.work {
        Work::CheckTools => Ok(Outcome::Tools {
            tools: tools.check().await,
        }),
    }
}

/// Says that the job is worked on until the server says it is not this
/// worker's any more. A server that cannot be reached for a while is not
/// that: the claim lasts until the server gives it away.
async fn keep_claim(server: &Server, job: &ClaimedJob) -> ServerError {
    loop {
        tokio::time::sleep(REPORT_PERIOD).await;
        match server.report(job.claim_id, &Report::Working).await {
            Ok(()) => {}
            Err(error @ (ServerError::ClaimLost | ServerError::Refused)) => return error,
            Err(error) => tracing::warn!(%error, "the server was not reached"),
        }
    }
}

/// Reports how the job ended, more than once if the server is not reached.
async fn end(server: &Server, job: &ClaimedJob, report: &Report) -> Result<(), ServerError> {
    let mut attempt = 1;
    loop {
        match server.report(job.claim_id, report).await {
            Err(error @ ServerError::Unreachable(_)) if attempt < END_REPORT_ATTEMPTS => {
                tracing::warn!(%error, attempt, "reporting the end of the job failed");
                tokio::time::sleep(Duration::from_secs(2_u64.pow(attempt))).await;
                attempt += 1;
            }
            // The first try may have arrived, or the job was given away.
            Err(ServerError::ClaimLost) => {
                tracing::warn!(claim = %job.claim_id, "the job had ended or was given away");
                return Ok(());
            }
            ended => return ended,
        }
    }
}

/// Does jobs until the server refuses the worker.
pub async fn work(server: &Server, tools: &dyn Tools) -> ServerError {
    loop {
        match work_once(server, tools).await {
            Ok(true) => {}
            Ok(false) => tokio::time::sleep(ASK_AGAIN_AFTER).await,
            Err(ServerError::Refused) => return ServerError::Refused,
            Err(error) => {
                tracing::warn!(%error, "asking for a job failed");
                tokio::time::sleep(ASK_AGAIN_AFTER).await;
            }
        }
    }
}
