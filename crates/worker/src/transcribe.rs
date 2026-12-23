//! Turning what is said in a video into words with their times.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use campaigen_worker_api::{MAX_WORD_CHARS, Word};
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

pub type HeardFuture<'a> = Pin<Box<dyn Future<Output = Result<Heard, String>> + Send + 'a>>;

/// What is said in a stretch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    /// In order, with times from the video's start.
    pub words: Vec<Word>,
    /// The code of the language it was heard as.
    pub language: String,
}

/// A part of a video, in milliseconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    pub from_ms: u64,
    pub to_ms: u64,
}

pub trait Transcriber: Send + Sync {
    /// What is said in a stretch of the video `file`, in the language with
    /// the code `language`, or whichever it is for `auto`. The reason for a
    /// failure goes to the server, so it names no place on this computer.
    fn transcribe<'a>(
        &'a self,
        file: &'a Path,
        stretch: Stretch,
        language: &'a str,
    ) -> HeardFuture<'a>;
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

/// What is said in `stretch`, heard with some of what is around it. A word
/// belongs to the stretch its middle is in, so none is missed or told twice.
pub(crate) async fn hear_stretch(
    transcriber: &dyn Transcriber,
    file: &Path,
    stretch: Stretch,
    duration_ms: u64,
    language: &str,
) -> Result<Heard, String> {
    let around = Stretch {
        from_ms: stretch.from_ms.saturating_sub(OVERLAP_MS),
        to_ms: (stretch.to_ms + OVERLAP_MS).min(duration_ms),
    };
    let heard = transcriber.transcribe(file, around, language).await?;
    let mut words: Vec<Word> = heard
        .words
        .into_iter()
        .flat_map(in_pieces)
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
    Ok(Heard {
        words,
        language: heard.language,
    })
}

/// A word longer than words can be, such as a long scream or a sentence in
/// a script without spaces, in pieces that share its time evenly.
fn in_pieces(word: Word) -> Vec<Word> {
    let letters: Vec<char> = word.text.chars().collect();
    if letters.len() <= MAX_WORD_CHARS {
        return vec![word];
    }
    let count = letters.len() as u64;
    let at = |letter: u64| word.from_ms + (word.to_ms - word.from_ms) * letter / count;
    let mut from = 0;
    letters
        .chunks(MAX_WORD_CHARS)
        .map(|piece| {
            let to = from + piece.len() as u64;
            let piece = Word {
                text: piece.iter().collect(),
                from_ms: at(from),
                to_ms: at(to),
            };
            from = to;
            piece
        })
        .collect()
}

/// whisper.cpp's command line program, fed by ffmpeg.
pub struct WhisperCli {
    pub ffmpeg: PathBuf,
    pub whisper: PathBuf,
    /// The speech model it hears with.
    pub model: Option<PathBuf>,
    /// The model it tells speech from silence with. Without one, words
    /// beside a pause are told seconds from where they are said.
    pub voice_model: Option<PathBuf>,
    /// Where the sound of a stretch is kept while it is worked on.
    pub scratch: PathBuf,
}

impl Transcriber for WhisperCli {
    fn transcribe<'a>(
        &'a self,
        file: &'a Path,
        stretch: Stretch,
        language: &'a str,
    ) -> HeardFuture<'a> {
        Box::pin(async move {
            let models = Models {
                speech: self.model.as_ref().ok_or(
                    "No speech model is set on this computer. Download one for whisper.cpp and \
                     name its file in WHISPER_MODEL.",
                )?,
                voice: self.voice_model.as_ref().ok_or(
                    "No voice model is set on this computer. Download the Silero one for \
                     whisper.cpp and name its file in WHISPER_VOICE_MODEL.",
                )?,
            };
            let folder = self
                .scratch
                .join(format!("{}-{}", std::process::id(), stretch.from_ms));
            std::fs::create_dir_all(&folder)
                .map_err(|error| kept_here("the worker's folder cannot be written to", &error))?;
            let heard = self.hear(file, stretch, language, &models, &folder).await;
            if let Err(error) = std::fs::remove_dir_all(&folder) {
                tracing::warn!(folder = %folder.display(), %error, "a scratch folder was left");
            }
            heard
        })
    }
}

struct Models<'a> {
    speech: &'a Path,
    voice: &'a Path,
}

impl WhisperCli {
    async fn hear(
        &self,
        file: &Path,
        stretch: Stretch,
        language: &str,
        models: &Models<'_>,
        folder: &Path,
    ) -> Result<Heard, String> {
        let sound = folder.join("sound.wav");
        // whisper.cpp hears one channel at 16 kHz. Where there is no sound,
        // since it starts late, has gaps or ends early, silence keeps the
        // times right.
        run(
            "ffmpeg",
            Command::new(&self.ffmpeg)
                .args(["-v", "error", "-nostdin", "-y"])
                .args(["-ss", &seconds(stretch.from_ms), "-i"])
                .arg(file)
                .args(["-t", &seconds(stretch.to_ms - stretch.from_ms)])
                .args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0,apad"])
                .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
                .arg(&sound),
        )
        .await?;
        let output = folder.join("words");
        // Segments of one word each give every word its times.
        run(
            "whisper.cpp",
            Command::new(&self.whisper)
                .arg("-m")
                .arg(models.speech)
                .args(["--vad", "-vm"])
                .arg(models.voice)
                .args(["-l", language, "-ml", "1", "-sow", "-sns", "-np", "-oj"])
                .arg("-of")
                .arg(&output)
                .arg("-f")
                .arg(&sound),
        )
        .await?;
        let text = std::fs::read(output.with_extension("json"))
            .map_err(|error| kept_here("whisper.cpp wrote no result", &error))?;
        heard(&text, stretch.from_ms)
    }
}

/// Logs what went wrong in full on this computer, and returns what the
/// server may know: programs and the system name files in their errors.
fn kept_here(what: &str, detail: &dyn std::fmt::Display) -> String {
    tracing::warn!(%detail, "{what}");
    format!("On the worker's computer, {what}. Its log says why.")
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Runs a program to its end.
async fn run(name: &str, command: &mut Command) -> Result<(), String> {
    let running = command.stdin(Stdio::null()).kill_on_drop(true).output();
    let output = match tokio::time::timeout(PROGRAM_TIMEOUT, running).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(kept_here(&format!("{name} could not run"), &error)),
        Err(late) => return Err(kept_here(&format!("{name} took too long"), &late)),
    };
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let detail = format!("{}: {}", output.status, said.trim());
    Err(kept_here(&format!("{name} failed"), &detail))
}

#[derive(Deserialize)]
struct Output {
    result: Found,
    transcription: Vec<Segment>,
}

#[derive(Deserialize)]
struct Found {
    language: String,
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

/// What whisper.cpp's JSON says of sound that starts at `start_ms`.
fn heard(json: &[u8], start_ms: u64) -> Result<Heard, String> {
    // A character split over two words leaves bytes that are not UTF-8.
    let output: Output = serde_json::from_str(&String::from_utf8_lossy(json))
        .map_err(|error| kept_here("whisper.cpp's result is unreadable", &error))?;
    let words = output
        .transcription
        .into_iter()
        .filter(|segment| !segment.text.trim().is_empty())
        .map(|segment| Word {
            text: segment.text.trim().to_owned(),
            from_ms: start_ms + segment.offsets.from,
            to_ms: start_ms + segment.offsets.to.max(segment.offsets.from),
        })
        .collect();
    Ok(Heard {
        words,
        language: output.result.language,
    })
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
        ) -> HeardFuture<'a> {
            Box::pin(async move {
                let words = (stretch.from_ms / 1000..stretch.to_ms / 1000)
                    .map(|second| Word {
                        text: second.to_string(),
                        from_ms: second * 1000,
                        to_ms: (second + 1) * 1000,
                    })
                    .collect();
                Ok(Heard {
                    words,
                    language: "en".to_owned(),
                })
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

        let before = hear_stretch(&Ticking, file, first, 700_000, "en")
            .await
            .unwrap()
            .words;
        let after = hear_stretch(&Ticking, file, second, 700_000, "en")
            .await
            .unwrap()
            .words;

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
    fn a_word_too_long_for_one_comes_in_pieces_over_its_time() {
        let scream = Word {
            text: "ä".repeat(250),
            from_ms: 1_000,
            to_ms: 3_500,
        };

        let pieces = in_pieces(scream);

        let told: Vec<(usize, u64, u64)> = pieces
            .iter()
            .map(|piece| (piece.text.chars().count(), piece.from_ms, piece.to_ms))
            .collect();
        assert_eq!(
            told,
            [(100, 1_000, 2_000), (100, 2_000, 3_000), (50, 3_000, 3_500)]
        );
    }

    #[test]
    fn whispers_result_gives_words_with_times_from_the_videos_start() {
        let json = br#"{
            "systeminfo": "AVX = 1", "params": { "language": "auto" },
            "result": { "language": "sv" },
            "transcription": [
                { "timestamps": { "from": "00:00:00,000", "to": "00:00:00,000" },
                  "offsets": { "from": 0, "to": 0 }, "text": "" },
                { "timestamps": { "from": "00:00:00,320", "to": "00:00:00,370" },
                  "offsets": { "from": 320, "to": 370 }, "text": " And" },
                { "timestamps": { "from": "00:00:00,370", "to": "00:00:00,690" },
                  "offsets": { "from": 370, "to": 690 }, "text": " so," }
            ]
        }"#;

        let heard = heard(json, 60_000).unwrap();

        assert_eq!(heard.language, "sv");
        assert_eq!(
            heard.words,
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
