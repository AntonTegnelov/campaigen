//! Rendering a part of a video as a short: upright, with subtitles.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use campaigen_worker_api::{Framing, Short, Word};
use tokio::process::Command;

use crate::films::{Film, Rendered};
use crate::programs::{kept_here, run, seconds};
use crate::subtitles::{self, Shape};
use crate::transcribe::Stretch;

pub type RenderFuture<'a> = Pin<Box<dyn Future<Output = Result<PathBuf, String>> + Send + 'a>>;

pub type VoiceFuture<'a> = Pin<Box<dyn Future<Output = Result<Voice, String>> + Send + 'a>>;

pub type FilmFuture<'a> = Pin<Box<dyn Future<Output = Result<Rendered, String>> + Send + 'a>>;

/// The voice of a take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub sound: PathBuf,
    pub duration_ms: u64,
}

/// A part of a video, and what is laid over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpokenOver {
    pub part: Stretch,
    pub framing: Framing,
    /// Whether the video's own sound is heard low beneath the voice.
    pub original_sound: bool,
    pub voice: PathBuf,
    /// What the voice says, from the start of the part.
    pub words: Vec<Word>,
    /// How long it all is; where that is longer than the part, its last
    /// picture stands still.
    pub duration_ms: u64,
}

pub trait Renderer: Send + Sync {
    /// Renders a part of the video `file` in `folder`, and returns where the
    /// MP4 file is. The reason for a failure goes to the server, so it names
    /// no place on this computer.
    fn render<'a>(&'a self, file: &'a Path, short: &'a Short, folder: &'a Path)
    -> RenderFuture<'a>;

    /// The voice in a take from `offset_ms` on, evened out, as a sound file
    /// in `folder`.
    fn voice<'a>(&'a self, take: &'a Path, offset_ms: u64, folder: &'a Path) -> VoiceFuture<'a>;

    /// Renders a part of the video `file` with a voice over it in `folder`,
    /// and returns where the MP4 file is.
    fn narrate<'a>(
        &'a self,
        file: &'a Path,
        spoken: &'a SpokenOver,
        folder: &'a Path,
    ) -> RenderFuture<'a>;

    /// Renders a story in `folder`.
    fn story<'a>(&'a self, film: &'a Film, folder: &'a Path) -> FilmFuture<'a>;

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
pub(crate) const SUBTITLES: &str = "subtitles.ass";

/// The name of the short in that folder.
const OUTPUT: &str = "short.mp4";

/// How a finished video is encoded.
pub(crate) const FINISHED: [&str; 22] = [
    "-fpsmax",
    "60",
    "-c:v",
    "libx264",
    "-preset",
    "medium",
    "-crf",
    "20",
    "-maxrate",
    "12M",
    "-bufsize",
    "24M",
    "-c:a",
    "aac",
    "-b:a",
    "192k",
    "-ar",
    "48000",
    "-ac",
    "2",
    "-movflags",
    "+faststart",
];

/// Samples a second of the voice of a take, which are of 16 bits.
const VOICE_SAMPLES: u64 = 48_000;

pub(crate) fn write_subtitles(subtitles: Option<&str>, folder: &Path) -> Result<(), String> {
    if let Some(subtitles) = subtitles {
        std::fs::write(folder.join(SUBTITLES), subtitles)
            .map_err(|error| kept_here("the subtitles could not be written", &error))?;
    }
    Ok(())
}

impl FfmpegRenderer {
    /// ffmpeg as it is found from another folder: a path to it is from the
    /// folder the worker runs in, and a mere name is looked up.
    pub(crate) fn resolved_ffmpeg(&self) -> Result<PathBuf, String> {
        if self.ffmpeg.components().count() > 1 {
            resolved(&self.ffmpeg)
        } else {
            Ok(self.ffmpeg.clone())
        }
    }
}

/// A path as it is found from another folder.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| kept_here("a file could not be found", &error))
}

impl Renderer for FfmpegRenderer {
    fn render<'a>(
        &'a self,
        file: &'a Path,
        short: &'a Short,
        folder: &'a Path,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let subtitles = subtitles::ass(
                std::slice::from_ref(&short.words),
                short.from_ms,
                short.to_ms,
                Shape::Upright,
            );
            write_subtitles(subtitles.as_deref(), folder)?;
            let framing = short
                .crop_at
                .map_or(Framing::Whole, |at| Framing::Cropped { at });
            run(
                "ffmpeg",
                Command::new(self.resolved_ffmpeg()?)
                    .current_dir(folder)
                    .args(["-v", "error", "-nostdin", "-y"])
                    .args(["-ss", &seconds(short.from_ms), "-i"])
                    .arg(file)
                    .args(["-t", &seconds(short.to_ms - short.from_ms)])
                    .args(["-filter_complex", &picture(framing, 0, subtitles.is_some())])
                    .args(["-map", "[short]", "-map", "0:a:0?", "-map_metadata", "-1"])
                    .args(FINISHED)
                    .arg(OUTPUT),
            )
            .await?;
            Ok(folder.join(OUTPUT))
        })
    }

    fn voice<'a>(&'a self, take: &'a Path, offset_ms: u64, folder: &'a Path) -> VoiceFuture<'a> {
        Box::pin(async move {
            // Without a header, its size alone tells how long it is: a
            // browser does not say that of what it recorded.
            let raw = folder.join("voice.pcm");
            run(
                "ffmpeg",
                Command::new(&self.ffmpeg)
                    .args(["-v", "error", "-nostdin", "-y", "-i"])
                    .arg(take)
                    .args(["-map", "0:a:0", "-af", &voice(offset_ms)])
                    .args(["-ac", "1", "-ar", &VOICE_SAMPLES.to_string()])
                    .args(["-f", "s16le"])
                    .arg(&raw),
            )
            .await?;
            let bytes = std::fs::metadata(&raw)
                .map_err(|error| kept_here("the take could not be read", &error))?
                .len();
            let sound = folder.join("voice.wav");
            run(
                "ffmpeg",
                Command::new(&self.ffmpeg)
                    .args(["-v", "error", "-nostdin", "-y", "-f", "s16le"])
                    .args(["-ac", "1", "-ar", &VOICE_SAMPLES.to_string(), "-i"])
                    .arg(&raw)
                    .arg(&sound),
            )
            .await?;
            Ok(Voice {
                sound,
                duration_ms: bytes * 1000 / (2 * VOICE_SAMPLES),
            })
        })
    }

    fn narrate<'a>(
        &'a self,
        file: &'a Path,
        spoken: &'a SpokenOver,
        folder: &'a Path,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let shape = if spoken.framing == Framing::Wide {
                Shape::Wide
            } else {
                Shape::Upright
            };
            let subtitles = subtitles::ass(
                std::slice::from_ref(&spoken.words),
                0,
                spoken.duration_ms,
                shape,
            );
            write_subtitles(subtitles.as_deref(), folder)?;
            let part_ms = spoken.part.to_ms - spoken.part.from_ms;
            let held_ms = spoken.duration_ms.saturating_sub(part_ms);
            let picture = picture(spoken.framing, held_ms, subtitles.is_some());
            let sound = if spoken.original_sound {
                // What starts later or has gaps keeps its place, and stereo
                // stays stereo.
                "[1:a]aformat=channel_layouts=stereo,apad[voice];\
                 [0:a:0]aresample=async=1:first_pts=0,aformat=channel_layouts=stereo,\
                 volume=0.15,apad[under];\
                 [voice][under]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.95[sound]"
            } else {
                "[1:a]apad[sound]"
            };
            run(
                "ffmpeg",
                Command::new(self.resolved_ffmpeg()?)
                    .current_dir(folder)
                    .args(["-v", "error", "-nostdin", "-y"])
                    .args(["-ss", &seconds(spoken.part.from_ms)])
                    .args(["-t", &seconds(part_ms), "-i"])
                    .arg(file)
                    .arg("-i")
                    .arg(resolved(&spoken.voice)?)
                    .args(["-filter_complex", &format!("{picture};{sound}")])
                    .args(["-map", "[short]", "-map", "[sound]", "-map_metadata", "-1"])
                    .args(["-t", &seconds(spoken.duration_ms)])
                    .args(FINISHED)
                    .arg(OUTPUT),
            )
            .await?;
            Ok(folder.join(OUTPUT))
        })
    }

    fn story<'a>(&'a self, film: &'a Film, folder: &'a Path) -> FilmFuture<'a> {
        Box::pin(self.film(film, folder))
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

/// The filters that take the voice from a take: with silence where the
/// recording has gaps, without the rumble below speech, and as loud as videos
/// on YouTube are.
fn voice(offset_ms: u64) -> String {
    format!(
        "aresample=async=1:first_pts=0,atrim=start={},asetpts=PTS-STARTPTS,highpass=f=80,loudnorm=I=-14:TP=-1.5:LRA=11",
        seconds(offset_ms)
    )
}

/// The filters that frame a picture.
pub(crate) fn framed(framing: Framing) -> String {
    match framing {
        Framing::Cropped { at } => format!(
            "scale=1080:1920:force_original_aspect_ratio=increase,\
             crop=1080:1920:(iw-ow)*{at}/1000:(ih-oh)*{at}/1000"
        ),
        // Blurred small, which looks the same and is far faster.
        Framing::Whole => "split[behind][whole];\
             [behind]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,\
             gblur=sigma=8,eq=brightness=-0.15,scale=1080:1920[blurred];\
             [whole]scale=1080:1920:force_original_aspect_ratio=decrease[fitted];\
             [blurred][fitted]overlay=(W-w)/2:(H-h)/2"
            .to_owned(),
        Framing::Wide => "scale=1920:1080:force_original_aspect_ratio=decrease,\
             pad=1920:1080:(ow-iw)/2:(oh-ih)/2"
            .to_owned(),
    }
}

/// The filters that make the picture, called `[short]`. Its last frame is
/// held for `held_ms`.
fn picture(framing: Framing, held_ms: u64, with_subtitles: bool) -> String {
    let framed = framed(framing);
    let held = if held_ms > 0 {
        format!(",tpad=stop_mode=clone:stop_duration={}", seconds(held_ms))
    } else {
        String::new()
    };
    let subtitles = if with_subtitles {
        format!(",ass={SUBTITLES}")
    } else {
        String::new()
    };
    // First as wide as it is shown; a cover picture is no part of the video.
    format!(
        "[0:V:0]scale=iw*sar:ih,setsar=1,{framed}{held}{subtitles},setsar=1,format=yuv420p[short]"
    )
}
