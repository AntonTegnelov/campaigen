//! Rendering a story from its pieces. Each piece becomes a file of an exact
//! number of frames, so what is said and shown stays together however many
//! there are; the files are joined, and the captions are put in last.

use std::path::{Path, PathBuf};

use campaigen_graphics::{MOVING_MS, Shape as Canvas, paint};
use campaigen_worker_api::alignment::corrected;
use campaigen_worker_api::graphics::Graphic;
use campaigen_worker_api::{Framing, Word};
use tokio::process::Command;

use crate::programs::{kept_here, run, seconds};
use crate::shorts::{FINISHED, FfmpegRenderer, SUBTITLES, framed, write_subtitles};
use crate::subtitles::{self, Shape};
use crate::transcribe::Stretch;

/// Frames a second of a film.
const FRAMES: u64 = 30;

/// Samples a second of its sound.
const SAMPLES: u64 = 48_000;

/// A story to be rendered, with its videos found.
#[derive(Debug, Clone, PartialEq)]
pub struct Film {
    pub wide: bool,
    pub scenes: Vec<Scene>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub shows: Shown,
    pub shown_ms: u64,
    /// What is said over it; may be empty.
    pub line: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Footage {
        file: PathBuf,
        stretch: Stretch,
        speed: u32,
        /// Whether its own sound is heard.
        with_sound: bool,
    },
    Graphic(Graphic),
}

/// A rendered story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// Without its captions.
    pub plain: PathBuf,
    pub captioned: PathBuf,
}

/// The frame that is shown at a moment of a film.
fn frame_at(ms: u64) -> u64 {
    (ms * FRAMES + 500) / 1000
}

impl FfmpegRenderer {
    pub(crate) async fn film(&self, film: &Film, folder: &Path) -> Result<Rendered, String> {
        let mut list = String::new();
        let mut words = Vec::new();
        let mut from_ms = 0;
        for (place, scene) in film.scenes.iter().enumerate() {
            let to_ms = from_ms + scene.shown_ms;
            let frames = frame_at(to_ms) - frame_at(from_ms);
            let name = format!("scene{place}.mov");
            if let Shown::Footage { file, stretch, .. } = &scene.shows
                && !self.has_picture(file, *stretch).await?
            {
                return Err(format!(
                    "Part {} of the story shows nothing: its video has no picture there. Choose \
                     another stretch.",
                    place + 1
                ));
            }
            self.scene(film.wide, scene, frames, &folder.join(&name), folder)
                .await?;
            list.push_str("file ");
            list.push_str(&name);
            list.push('\n');
            words.push(captioned(&scene.line, from_ms, to_ms));
            from_ms = to_ms;
        }
        std::fs::write(folder.join("scenes.txt"), list)
            .map_err(|error| kept_here("the list of scenes could not be written", &error))?;
        let plain = folder.join("plain.mp4");
        run(
            "ffmpeg",
            Command::new(self.resolved_ffmpeg()?)
                .current_dir(folder)
                .args(["-v", "error", "-nostdin", "-y"])
                .args(["-f", "concat", "-i", "scenes.txt", "-c:v", "copy"])
                .args(["-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart"])
                .arg("plain.mp4"),
        )
        .await?;
        let shape = if film.wide {
            Shape::Wide
        } else {
            Shape::Upright
        };
        let subtitles = subtitles::ass(&words, 0, from_ms, shape);
        write_subtitles(subtitles.as_deref(), folder)?;
        let filter = subtitles.map_or("null".to_owned(), |_| format!("ass={SUBTITLES}"));
        run(
            "ffmpeg",
            Command::new(self.resolved_ffmpeg()?)
                .current_dir(folder)
                .args(["-v", "error", "-nostdin", "-y", "-i", "plain.mp4"])
                .args(["-vf", &filter, "-map_metadata", "-1"])
                .args(FINISHED)
                .arg("captioned.mp4"),
        )
        .await?;
        Ok(Rendered {
            plain,
            captioned: folder.join("captioned.mp4"),
        })
    }

    /// Whether a stretch has a picture. The sound of a video may go on after
    /// its last one.
    async fn has_picture(&self, file: &Path, stretch: Stretch) -> Result<bool, String> {
        let picture = run(
            "ffmpeg",
            Command::new(&self.ffmpeg)
                .args(["-v", "error", "-nostdin"])
                .args(["-ss", &seconds(stretch.from_ms)])
                .args(["-t", &seconds(stretch.to_ms - stretch.from_ms), "-i"])
                .arg(file)
                .args(["-map", "0:V:0", "-frames:v", "1", "-vf", "scale=16:16"])
                .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]),
        )
        .await?;
        Ok(!picture.is_empty())
    }

    /// Renders one scene as so many frames, with as much sound.
    async fn scene(
        &self,
        wide: bool,
        scene: &Scene,
        frames: u64,
        into: &Path,
        folder: &Path,
    ) -> Result<(), String> {
        let mut command = Command::new(&self.ffmpeg);
        command.args(["-v", "error", "-nostdin", "-y"]);
        let samples = frames * SAMPLES / FRAMES;
        let ending = format!("atrim=end_sample={samples}[sound]");
        let silence = format!("anullsrc=r={SAMPLES}:cl=stereo,{ending}");
        let (picture, sound) = match &scene.shows {
            Shown::Footage {
                file,
                stretch,
                speed,
                with_sound,
            } => {
                command
                    .args(["-ss", &seconds(stretch.from_ms)])
                    .args(["-t", &seconds(stretch.to_ms - stretch.from_ms), "-i"])
                    .arg(file);
                let framing = if wide { Framing::Wide } else { Framing::Whole };
                let picture = format!(
                    "[0:V:0]setpts=(PTS-STARTPTS)/{speed},fps={FRAMES},scale=iw*sar:ih,setsar=1,{}",
                    framed(framing)
                );
                let sound = if *with_sound && *speed == 1 {
                    format!(
                        "[0:a:0]aresample={SAMPLES}:async=1:first_pts=0,\
                         aformat=channel_layouts=stereo,apad,{ending}"
                    )
                } else {
                    silence
                };
                (picture, sound)
            }
            Shown::Graphic(graphic) => {
                let pictures = folder.join("graphic");
                draw(graphic.clone(), wide, frames, pictures.clone()).await?;
                command
                    .args(["-framerate", &FRAMES.to_string(), "-i"])
                    .arg(pictures.join("%04d.png"));
                ("[0:v]null".to_owned(), silence)
            }
        };
        // The last picture stands still if the footage gives too few.
        let filter = format!(
            "{picture},tpad=stop=-1:stop_mode=clone,trim=end_frame={frames},setsar=1,\
             format=yuv420p[picture];{sound}"
        );
        run(
            "ffmpeg",
            command
                .args(["-filter_complex", &filter])
                .args([
                    "-map",
                    "[picture]",
                    "-map",
                    "[sound]",
                    "-map_metadata",
                    "-1",
                ])
                .args(["-frames:v", &frames.to_string()])
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", "16"])
                .args(["-video_track_timescale", "15360", "-c:a", "pcm_s16le"])
                .arg(into),
        )
        .await?;
        Ok(())
    }
}

/// Draws a graphic while it moves, a picture for each frame, into a folder
/// of its own.
async fn draw(graphic: Graphic, wide: bool, frames: u64, folder: PathBuf) -> Result<(), String> {
    let canvas = if wide { Canvas::Wide } else { Canvas::Upright };
    let moving = (u64::from(MOVING_MS) * FRAMES / 1000 + 1).min(frames);
    tokio::task::spawn_blocking(move || {
        // Of the graphic before.
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        std::fs::create_dir_all(&folder)?;
        for frame in 0..moving {
            let at_ms = u32::try_from(frame * 1000 / FRAMES).expect("it moves for seconds");
            let picture = paint(&graphic, canvas, at_ms, canvas.size().0);
            std::fs::write(folder.join(format!("{frame:04}.png")), picture.png())?;
        }
        Ok(())
    })
    .await
    .expect("painting a graphic that can be drawn does not panic")
    .map_err(|error: std::io::Error| kept_here("a graphic could not be written", &error))
}

/// The words of a line, spread over the time its scene is shown.
fn captioned(line: &str, from_ms: u64, to_ms: u64) -> Vec<Word> {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let all = Word {
        text: String::new(),
        from_ms,
        to_ms,
    };
    corrected(&[all], &words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_have_as_many_frames_as_their_film_however_many_there_are() {
        // Each is a third of a frame longer than so many frames.
        let shown_ms = 511;
        let scenes = 80;

        let frames: u64 = (0..scenes)
            .map(|place| frame_at((place + 1) * shown_ms) - frame_at(place * shown_ms))
            .sum();

        assert_eq!(frames, frame_at(scenes * shown_ms));
        assert!((frames * 1000 / FRAMES).abs_diff(scenes * shown_ms) < 40);
    }
}
