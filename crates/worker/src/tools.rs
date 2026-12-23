//! The programs on this machine that work on videos.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use campaigen_worker_api::Tool;
use tokio::process::Command;

/// How long a program may take to say which version it is.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);

pub trait Tools: Send + Sync {
    /// Every program needed, and what it says about itself.
    fn check(&self) -> Pin<Box<dyn Future<Output = Vec<Tool>> + Send + '_>>;
}

/// The programs as installed on this machine: names found on the path, or
/// paths.
pub struct InstalledTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    /// The command line program of whisper.cpp.
    pub whisper: PathBuf,
}

impl Tools for InstalledTools {
    fn check(&self) -> Pin<Box<dyn Future<Output = Vec<Tool>> + Send + '_>> {
        Box::pin(async move {
            // whisper.cpp has no version option; its help says it runs.
            let programs = [
                ("ffmpeg", &self.ffmpeg, "-version"),
                ("ffprobe", &self.ffprobe, "-version"),
                ("whisper.cpp", &self.whisper, "--help"),
            ];
            let mut tools = Vec::new();
            for (name, program, option) in programs {
                tools.push(Tool {
                    name: name.to_owned(),
                    version: first_line(program, option).await,
                });
            }
            tools
        })
    }
}

/// The first line `program` writes when run with `option`, or why there is
/// none in the log.
async fn first_line(program: &PathBuf, option: &str) -> Option<String> {
    let run = Command::new(program)
        .arg(option)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(VERSION_TIMEOUT, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            tracing::warn!(program = %program.display(), %error, "the program does not run");
            return None;
        }
        Err(_) => {
            tracing::warn!(program = %program.display(), "the program does not answer");
            return None;
        }
    };
    if !output.status.success() {
        tracing::warn!(program = %program.display(), status = %output.status, "the program failed");
        return None;
    }
    let said = [output.stdout, output.stderr].concat();
    String::from_utf8_lossy(&said)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(200).collect())
}
