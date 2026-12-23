//! Taking a still frame of a video.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use campaigen_worker_api::MAX_STILL_BYTES;
use tokio::process::Command;

use crate::programs::{run, seconds};

pub type StillFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>>;

pub trait StillTaker: Send + Sync {
    /// What the video `file` shows at `at_ms`, as a small JPEG. The reason
    /// for a failure goes to the server, so it names no place on this
    /// computer.
    fn take<'a>(&'a self, file: &'a Path, at_ms: u64) -> StillFuture<'a>;
}

/// Takes stills with ffmpeg.
pub struct FfmpegStills {
    pub ffmpeg: PathBuf,
}

impl StillTaker for FfmpegStills {
    fn take<'a>(&'a self, file: &'a Path, at_ms: u64) -> StillFuture<'a> {
        Box::pin(async move {
            let jpeg = run(
                "ffmpeg",
                Command::new(&self.ffmpeg)
                    .args(["-v", "error", "-nostdin", "-ss", &seconds(at_ms), "-i"])
                    .arg(file)
                    .args(["-frames:v", "1"])
                    // As wide as it is shown, and then at most 480 pixels.
                    .args(["-vf", "scale=iw*sar:ih,scale='min(480,iw)':-2,setsar=1"])
                    .args(["-q:v", "5", "-c:v", "mjpeg", "-f", "image2pipe", "pipe:1"]),
            )
            .await?;
            if jpeg.is_empty() || jpeg.len() > MAX_STILL_BYTES {
                return Err(format!(
                    "The video gave no picture that can be used at {} seconds.",
                    at_ms / 1000
                ));
            }
            Ok(jpeg)
        })
    }
}
