//! Clips past broadcasts with yt-dlp, which downloads only the stretch asked
//! for (through ffmpeg) at no more than 480p, enough to see and hear what
//! the creator showed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

use super::{ClipError, ClipFuture, VodClipper};

/// How long one clip may take before yt-dlp is stopped.
const CLIP_TIMEOUT: Duration = Duration::from_hours(2);

/// How much of what yt-dlp says on failure is kept, from the end.
const KEPT_OUTPUT: usize = 500;

pub struct YtDlp {
    program: PathBuf,
}

impl YtDlp {
    /// Runs yt-dlp as `program`.
    #[must_use]
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }
}

impl VodClipper for YtDlp {
    fn clip<'a>(
        &'a self,
        vod_url: &'a str,
        from_seconds: u32,
        to_seconds: u32,
        into: &'a Path,
    ) -> ClipFuture<'a> {
        Box::pin(async move {
            let run = Command::new(&self.program)
                .args([
                    "--quiet",
                    "--no-warnings",
                    "--no-progress",
                    "--no-part",
                    "--force-overwrites",
                    "--format",
                    "best[height<=480]/worst",
                    "--download-sections",
                    &format!("*{from_seconds}-{to_seconds}"),
                    "--output",
                ])
                .arg(into)
                .args(["--", vod_url])
                .kill_on_drop(true)
                .output();
            let output = tokio::time::timeout(CLIP_TIMEOUT, run)
                .await
                .map_err(|_| ClipError(format!("yt-dlp took longer than {CLIP_TIMEOUT:?}")))?
                .map_err(|error| ClipError(format!("yt-dlp could not run: {error}")))?;
            if output.status.success() {
                Ok(())
            } else {
                let said = String::from_utf8_lossy(&output.stderr);
                let said = said.trim();
                let start = said
                    .char_indices()
                    .rev()
                    .nth(KEPT_OUTPUT - 1)
                    .map_or(0, |(index, _)| index);
                Err(ClipError(format!(
                    "yt-dlp {}: {}",
                    output.status,
                    &said[start..]
                )))
            }
        })
    }
}
