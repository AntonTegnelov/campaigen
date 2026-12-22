//! Clips past broadcasts with yt-dlp, which downloads only the stretch asked
//! for (through ffmpeg) at no more than 480p, enough to see and hear what
//! the creator showed.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use super::{ClipError, ClipFuture, VodClipper};

/// How much of what yt-dlp says on failure is kept, from the end.
const KEPT_OUTPUT: usize = 500;

pub struct YtDlp {
    program: PathBuf,
    timeout: Duration,
}

impl YtDlp {
    /// Runs yt-dlp as `program`, stopping a clip that takes longer than
    /// `timeout`.
    #[must_use]
    pub fn new(program: PathBuf, timeout: Duration) -> Self {
        Self { program, timeout }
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
            // In a process group of its own, so the ffmpeg it starts is
            // stopped with it.
            let child = Command::new(&self.program)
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
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .process_group(0)
                .kill_on_drop(true)
                .spawn()
                .map_err(|error| ClipError(format!("yt-dlp could not run: {error}")))?;
            let group = child.id().expect("a child just spawned has an id");
            let Ok(waited) = tokio::time::timeout(self.timeout, child.wait_with_output()).await
            else {
                stop_group(group).await;
                return Err(ClipError(format!(
                    "yt-dlp took longer than {:?}",
                    self.timeout
                )));
            };
            let output =
                waited.map_err(|error| ClipError(format!("yt-dlp could not run: {error}")))?;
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

/// Kills every process in the process group `group`.
async fn stop_group(group: u32) {
    let killed = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{group}")])
        .status()
        .await;
    if !killed.is_ok_and(|status| status.success()) {
        tracing::warn!(group, "stopping a clip that took too long failed");
    }
}
