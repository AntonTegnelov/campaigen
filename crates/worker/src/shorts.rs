//! Rendering a part of a video as a short: upright, with subtitles.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use campaigen_worker_api::Short;
use tokio::process::Command;

use crate::programs::{kept_here, run, seconds};
use crate::subtitles;
use crate::transcribe::Stretch;

pub type RenderFuture<'a> = Pin<Box<dyn Future<Output = Result<PathBuf, String>> + Send + 'a>>;

pub trait Renderer: Send + Sync {
    /// Renders a part of the video `file` in `folder`, and returns where the
    /// MP4 file is. The reason for a failure goes to the server, so it names
    /// no place on this computer.
    fn render<'a>(&'a self, file: &'a Path, short: &'a Short, folder: &'a Path)
    -> RenderFuture<'a>;

    /// Makes a part of the video `file` small and silent, as an MP4 file in
    /// `folder`.
    fn preview<'a>(&'a self, file: &'a Path, part: Stretch, folder: &'a Path) -> RenderFuture<'a>;
}

/// Renders with an ffmpeg that has libx264 and libass.
pub struct FfmpegRenderer {
    pub ffmpeg: PathBuf,
}

/// The name of the subtitles in the folder ffmpeg runs in. A path would
/// have to be escaped for the filter.
const SUBTITLES: &str = "subtitles.ass";

/// The name of the short in that folder.
const OUTPUT: &str = "short.mp4";

impl Renderer for FfmpegRenderer {
    fn render<'a>(
        &'a self,
        file: &'a Path,
        short: &'a Short,
        folder: &'a Path,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let subtitles = subtitles::ass(&short.words, short.from_ms, short.to_ms);
            if let Some(subtitles) = &subtitles {
                std::fs::write(folder.join(SUBTITLES), subtitles)
                    .map_err(|error| kept_here("the subtitles could not be written", &error))?;
            }
            // A path to ffmpeg is from the folder the worker runs in.
            let ffmpeg = if self.ffmpeg.components().count() > 1 {
                std::path::absolute(&self.ffmpeg)
                    .map_err(|error| kept_here("ffmpeg could not be found", &error))?
            } else {
                self.ffmpeg.clone()
            };
            run(
                "ffmpeg",
                Command::new(ffmpeg)
                    .current_dir(folder)
                    .args(["-v", "error", "-nostdin", "-y"])
                    .args(["-ss", &seconds(short.from_ms), "-i"])
                    .arg(file)
                    .args(["-t", &seconds(short.to_ms - short.from_ms)])
                    .args([
                        "-filter_complex",
                        &picture(short.crop_at, subtitles.is_some()),
                    ])
                    .args(["-map", "[short]", "-map", "0:a:0?", "-map_metadata", "-1"])
                    .args(["-fpsmax", "60", "-c:v", "libx264", "-preset", "medium"])
                    .args(["-crf", "20", "-maxrate", "12M", "-bufsize", "24M"])
                    .args(["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2"])
                    .args(["-movflags", "+faststart"])
                    .arg(OUTPUT),
            )
            .await?;
            Ok(folder.join(OUTPUT))
        })
    }

    fn preview<'a>(&'a self, file: &'a Path, part: Stretch, folder: &'a Path) -> RenderFuture<'a> {
        Box::pin(async move {
            let small = folder.join("preview.mp4");
            run(
                "ffmpeg",
                Command::new(&self.ffmpeg)
                    .args(["-v", "error", "-nostdin", "-y"])
                    .args(["-ss", &seconds(part.from_ms), "-i"])
                    .arg(file)
                    .args(["-t", &seconds(part.to_ms - part.from_ms)])
                    .args(["-map", "0:V:0", "-an", "-map_metadata", "-1"])
                    .args(["-vf", PREVIEW, "-fpsmax", "30"])
                    .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "30"])
                    .args(["-maxrate", "800k", "-bufsize", "1600k"])
                    .args(["-movflags", "+faststart"])
                    .arg(&small),
            )
            .await?;
            Ok(small)
        })
    }
}

/// The filters that make a preview: at most 640 pixels on its longer side.
const PREVIEW: &str = "scale=iw*sar:ih,setsar=1,\
     scale=640:640:force_original_aspect_ratio=decrease:force_divisible_by=2,format=yuv420p";

/// The filters that make the upright picture, called `[short]`.
fn picture(crop_at: Option<u16>, with_subtitles: bool) -> String {
    let framed = match crop_at {
        Some(at) => format!(
            "scale=1080:1920:force_original_aspect_ratio=increase,\
             crop=1080:1920:(iw-ow)*{at}/1000:(ih-oh)*{at}/1000"
        ),
        // Blurred small, which looks the same and is far faster.
        None => "split[behind][whole];\
             [behind]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,\
             gblur=sigma=8,eq=brightness=-0.15,scale=1080:1920[blurred];\
             [whole]scale=1080:1920:force_original_aspect_ratio=decrease[fitted];\
             [blurred][fitted]overlay=(W-w)/2:(H-h)/2"
            .to_owned(),
    };
    let subtitles = if with_subtitles {
        format!(",ass={SUBTITLES}")
    } else {
        String::new()
    };
    // First as wide as it is shown; a cover picture is no part of the video.
    format!("[0:V:0]scale=iw*sar:ih,setsar=1,{framed}{subtitles},setsar=1,format=yuv420p[short]")
}
