//! The programs on this machine that work on videos.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use campaigen_worker_api::Tool;
use tokio::process::Command;

use crate::speak::voice_name;

/// How long a program may take to say which version it is. Starting one takes
/// long while the computer is busy.
const VERSION_TIMEOUT: Duration = Duration::from_mins(1);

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
    /// The speech model whisper.cpp hears with.
    pub model: Option<PathBuf>,
    /// The model it tells speech from silence with.
    pub voice_model: Option<PathBuf>,
    pub sherpa: PathBuf,
    /// The folder of the voice scripts are read with.
    pub guide_voice: Option<PathBuf>,
}

impl Tools for InstalledTools {
    fn check(&self) -> Pin<Box<dyn Future<Output = Vec<Tool>> + Send + '_>> {
        Box::pin(async move {
            let programs = [
                ("ffmpeg", &self.ffmpeg, "-version"),
                ("ffprobe", &self.ffprobe, "-version"),
                ("whisper.cpp", &self.whisper, "--version"),
            ];
            let mut tools = Vec::new();
            for (name, program, option) in programs {
                tools.push(Tool {
                    name: name.to_owned(),
                    version: version(name, program, option).await,
                    optional: false,
                });
            }
            for (name, model) in [
                ("speech model", &self.model),
                ("voice model", &self.voice_model),
            ] {
                tools.push(Tool {
                    name: name.to_owned(),
                    version: model.as_deref().and_then(model_name),
                    optional: false,
                });
            }
            // The names the server looks for before it asks for a guide.
            tools.push(Tool {
                name: "sherpa-onnx".to_owned(),
                version: version("sherpa-onnx", &self.sherpa, "--help").await,
                optional: true,
            });
            tools.push(Tool {
                name: "guide voice".to_owned(),
                version: self.guide_voice.as_deref().and_then(voice_name),
                optional: true,
            });
            tools
        })
    }
}

/// The name of a model's file, if it is there.
fn model_name(model: &Path) -> Option<String> {
    if model.is_file() {
        return Some(model.file_name()?.to_string_lossy().into_owned());
    }
    tracing::warn!(model = %model.display(), "the model is not there");
    None
}

/// What `program` says its version is when run with `option`; none, with the
/// reason in the log, when it does not run. Anything else it says may name
/// places on this computer and stays here.
async fn version(name: &str, program: &Path, option: &str) -> Option<String> {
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
    let said = String::from_utf8_lossy(&output.stdout);
    let version = said
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(&format!("{name} version")))
        .map(|line| line.chars().take(100).collect());
    Some(version.unwrap_or_else(|| "runs, but does not say which version it is".to_owned()))
}
