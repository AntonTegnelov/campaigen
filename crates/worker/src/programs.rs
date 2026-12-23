//! Running the programs that work on videos.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// How long one program may run.
const TIMEOUT: Duration = Duration::from_hours(6);

/// Runs a program to its end, and returns what it writes. The reason for a
/// failure is one the server may know.
pub(crate) async fn run(name: &str, command: &mut Command) -> Result<Vec<u8>, String> {
    let running = command.stdin(Stdio::null()).kill_on_drop(true).output();
    let output = match tokio::time::timeout(TIMEOUT, running).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(kept_here(&format!("{name} could not run"), &error)),
        Err(late) => return Err(kept_here(&format!("{name} took too long"), &late)),
    };
    if output.status.success() {
        return Ok(output.stdout);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let detail = format!("{}: {}", output.status, said.trim());
    Err(kept_here(&format!("{name} failed"), &detail))
}

/// Logs what went wrong in full on this computer, and returns what the
/// server may know: programs and the system name files in their errors.
pub(crate) fn kept_here(what: &str, detail: &dyn std::fmt::Display) -> String {
    tracing::warn!(%detail, "{what}");
    format!("On the worker's computer, {what}. Its log says why.")
}

/// A folder for the files of one job, gone with them when dropped.
pub(crate) struct ScratchFolder(PathBuf);

impl ScratchFolder {
    /// Makes the folder `name` in `scratch`.
    pub(crate) fn make(scratch: &Path, name: &str) -> Result<Self, String> {
        let folder = scratch.join(name);
        std::fs::create_dir_all(&folder)
            .map_err(|error| kept_here("the worker's folder cannot be written to", &error))?;
        Ok(Self(folder))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchFolder {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(folder = %self.0.display(), %error, "a scratch folder was left");
        }
    }
}

/// A moment or length as `ffmpeg` reads it.
pub(crate) fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}
