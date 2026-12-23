//! Turning what is said in a video into words with their times.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use campaigen_worker_api::Word;
use serde::Deserialize;
use tokio::process::Command;

/// How long a video is transcribed at a time. Each stretch is sent when it
/// is done, so an interruption costs at most one.
const STRETCH_MS: u64 = 10 * 60 * 1000;

/// A rest shorter than this is transcribed with the stretch before it.
const SHORTEST_STRETCH_MS: u64 = 60 * 1000;

/// How much is heard before and after a stretch, so words at its ends are
/// heard whole.
const OVERLAP_MS: u64 = 5 * 1000;

/// How long one program may work on one stretch.
const PROGRAM_TIMEOUT: Duration = Duration::from_hours(6);

/// How much of what a program says on failure is kept, from the end.
const KEPT_OUTPUT: usize = 500;

pub type WordsFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<Word>, String>> + Send + 'a>>;

/// A part of a video, in milliseconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    pub from_ms: u64,
    pub to_ms: u64,
}

pub trait Transcriber: Send + Sync {
    /// The words said in a stretch of the video `file`, in order and with
    /// times from the video's start; or why they could not be told.
    fn transcribe<'a>(
        &'a self,
        file: &'a Path,
        stretch: Stretch,
        language: &'a str,
    ) -> WordsFuture<'a>;
}

/// The stretch to transcribe from `from_ms` in a video of `duration_ms`.
pub(crate) fn next_stretch(from_ms: u64, duration_ms: u64) -> Option<Stretch> {
    if from_ms >= duration_ms {
        return None;
    }
    let to_ms = from_ms + STRETCH_MS;
    Some(Stretch {
        from_ms,
        to_ms: if to_ms + SHORTEST_STRETCH_MS > duration_ms {
            duration_ms
        } else {
            to_ms
        },
    })
}

/// The words of `stretch`, heard with some of what is around it. A word
/// belongs to the stretch its middle is in, so none is missed or told twice.
pub(crate) async fn words_of(
    transcriber: &dyn Transcriber,
    file: &Path,
    stretch: Stretch,
    duration_ms: u64,
    language: &str,
) -> Result<Vec<Word>, String> {
    let heard = Stretch {
        from_ms: stretch.from_ms.saturating_sub(OVERLAP_MS),
        to_ms: (stretch.to_ms + OVERLAP_MS).min(duration_ms),
    };
    let words = transcriber.transcribe(file, heard, language).await?;
    let mut words: Vec<Word> = words
        .into_iter()
        .filter(|word| {
            let middle = u64::midpoint(word.from_ms, word.to_ms);
            stretch.from_ms <= middle && middle < stretch.to_ms
        })
        .map(|word| Word {
            from_ms: word.from_ms.max(stretch.from_ms),
            to_ms: word.to_ms.min(stretch.to_ms),
            text: word.text,
        })
        .collect();
    words.sort_by_key(|word| word.from_ms);
    Ok(words)
}

/// whisper.cpp's command line program, fed by ffmpeg.
pub struct WhisperCli {
    pub ffmpeg: PathBuf,
    pub whisper: PathBuf,
    /// The speech model it hears with.
    pub model: Option<PathBuf>,
    /// Where the sound of a stretch is kept while it is worked on.
    pub scratch: PathBuf,
}

impl Transcriber for WhisperCli {
    fn transcribe<'a>(
        &'a self,
        file: &'a Path,
        stretch: Stretch,
        language: &'a str,
    ) -> WordsFuture<'a> {
        Box::pin(async move {
            let model = self.model.as_ref().ok_or(
                "No speech model is set on this computer. Download one for whisper.cpp and name \
                 its file in WHISPER_MODEL.",
            )?;
            let folder = self
                .scratch
                .join(format!("{}-{}", std::process::id(), stretch.from_ms));
            std::fs::create_dir_all(&folder)
                .map_err(|error| format!("{}: {error}", folder.display()))?;
            let words = self.hear(file, stretch, language, model, &folder).await;
            if let Err(error) = std::fs::remove_dir_all(&folder) {
                tracing::warn!(folder = %folder.display(), %error, "a scratch folder was left");
            }
            words
        })
    }
}

impl WhisperCli {
    async fn hear(
        &self,
        file: &Path,
        stretch: Stretch,
        language: &str,
        model: &Path,
        folder: &Path,
    ) -> Result<Vec<Word>, String> {
        let sound = folder.join("sound.wav");
        // whisper.cpp hears one channel at 16 kHz.
        run(Command::new(&self.ffmpeg)
            .args(["-v", "error", "-nostdin", "-y"])
            .args(["-ss", &seconds(stretch.from_ms)])
            .args(["-t", &seconds(stretch.to_ms - stretch.from_ms)])
            .arg("-i")
            .arg(file)
            .args(["-map", "0:a:0", "-ac", "1", "-ar", "16000"])
            .args(["-c:a", "pcm_s16le"])
            .arg(&sound))
        .await?;
        let output = folder.join("words");
        // Segments of one word each give every word its times.
        run(Command::new(&self.whisper)
            .arg("-m")
            .arg(model)
            .args(["-l", language, "-ml", "1", "-sow", "-sns", "-np", "-oj"])
            .arg("-of")
            .arg(&output)
            .arg("-f")
            .arg(&sound))
        .await?;
        let output = output.with_extension("json");
        let text = std::fs::read(&output)
            .map_err(|error| format!("whisper.cpp wrote no result: {error}"))?;
        words(&text, stretch.from_ms)
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Runs a program to its end, and says what it said if it failed.
async fn run(command: &mut Command) -> Result<(), String> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let running = command.stdin(Stdio::null()).kill_on_drop(true).output();
    let output = tokio::time::timeout(PROGRAM_TIMEOUT, running)
        .await
        .map_err(|_| format!("{program} took longer than {PROGRAM_TIMEOUT:?}"))?
        .map_err(|error| format!("{program} could not run: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    let start = said
        .char_indices()
        .rev()
        .nth(KEPT_OUTPUT - 1)
        .map_or(0, |(index, _)| index);
    Err(format!("{program} {}: {}", output.status, &said[start..]))
}

#[derive(Deserialize)]
struct Heard {
    transcription: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    text: String,
    offsets: Offsets,
}

/// In milliseconds from the start of the sound.
#[derive(Deserialize)]
struct Offsets {
    from: u64,
    to: u64,
}

/// The words in whisper.cpp's JSON for sound that starts at `start_ms`.
fn words(json: &[u8], start_ms: u64) -> Result<Vec<Word>, String> {
    // A character split over two words leaves bytes that are not UTF-8.
    let heard: Heard = serde_json::from_str(&String::from_utf8_lossy(json))
        .map_err(|error| format!("whisper.cpp's result is unreadable: {error}"))?;
    Ok(heard
        .transcription
        .into_iter()
        .filter(|segment| !segment.text.trim().is_empty())
        .map(|segment| Word {
            text: segment.text.trim().to_owned(),
            from_ms: start_ms + segment.offsets.from,
            to_ms: start_ms + segment.offsets.to.max(segment.offsets.from),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_cut_into_stretches_that_cover_it_without_a_short_rest() {
        let minute = 60 * 1000;
        let mut stretches = Vec::new();
        let mut from = 0;
        while let Some(stretch) = next_stretch(from, 20 * minute + 30_000) {
            stretches.push((stretch.from_ms, stretch.to_ms));
            from = stretch.to_ms;
        }

        assert_eq!(
            stretches,
            [(0, 10 * minute), (10 * minute, 20 * minute + 30_000)]
        );
        assert_eq!(next_stretch(0, 0), None);
    }

    /// Hears a word of a second every second, whatever it is asked.
    struct Ticking;

    impl Transcriber for Ticking {
        fn transcribe<'a>(
            &'a self,
            _file: &'a Path,
            stretch: Stretch,
            _language: &'a str,
        ) -> WordsFuture<'a> {
            Box::pin(async move {
                Ok((stretch.from_ms / 1000..stretch.to_ms / 1000)
                    .map(|second| Word {
                        text: second.to_string(),
                        from_ms: second * 1000,
                        to_ms: (second + 1) * 1000,
                    })
                    .collect())
            })
        }
    }

    #[tokio::test]
    async fn words_at_the_seam_of_two_stretches_are_told_once() {
        // The seam is inside the word said at second 600.
        let seam = 600_400;
        let first = Stretch {
            from_ms: 0,
            to_ms: seam,
        };
        let second = Stretch {
            from_ms: seam,
            to_ms: 700_000,
        };
        let file = Path::new("video.mp4");

        let before = words_of(&Ticking, file, first, 700_000, "en")
            .await
            .unwrap();
        let after = words_of(&Ticking, file, second, 700_000, "en")
            .await
            .unwrap();

        let told: Vec<String> = before
            .iter()
            .chain(&after)
            .map(|word| word.text.clone())
            .collect();
        let all: Vec<String> = (0..700).map(|second| second.to_string()).collect();
        assert_eq!(told, all);
        assert_eq!(after[0].from_ms, seam);
    }

    #[test]
    fn whispers_result_gives_words_with_times_from_the_videos_start() {
        let json = br#"{
            "systeminfo": "AVX = 1", "params": { "language": "en" },
            "transcription": [
                { "timestamps": { "from": "00:00:00,000", "to": "00:00:00,000" },
                  "offsets": { "from": 0, "to": 0 }, "text": "" },
                { "timestamps": { "from": "00:00:00,320", "to": "00:00:00,370" },
                  "offsets": { "from": 320, "to": 370 }, "text": " And" },
                { "timestamps": { "from": "00:00:00,370", "to": "00:00:00,690" },
                  "offsets": { "from": 370, "to": 690 }, "text": " so," }
            ]
        }"#;

        let words = words(json, 60_000).unwrap();

        assert_eq!(
            words,
            [
                Word {
                    text: "And".to_owned(),
                    from_ms: 60_320,
                    to_ms: 60_370
                },
                Word {
                    text: "so,".to_owned(),
                    from_ms: 60_370,
                    to_ms: 60_690
                }
            ]
        );
    }
}
