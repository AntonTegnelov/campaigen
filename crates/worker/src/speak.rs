//! Reading a script aloud with a computer's voice.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use campaigen_worker_api::SpokenLine;
use tokio::process::Command;

use crate::programs::{kept_here, run};

/// The breath between two lines.
const PAUSE_MS: u64 = 400;

/// How the sound of the lines is put together: one channel of 16 bits.
const SAMPLES_A_SECOND: u64 = 24_000;
const BYTES_A_SAMPLE: u64 = 2;

pub type SpokenFuture<'a> = Pin<Box<dyn Future<Output = Result<Spoken, String>> + Send + 'a>>;

/// A script read aloud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spoken {
    /// An MP4 file of sound.
    pub sound: PathBuf,
    /// Where each line is in it.
    pub lines: Vec<SpokenLine>,
}

pub trait Speaker: Send + Sync {
    /// Reads `lines` aloud one after the other, in the language with the
    /// code `language`, into a file in `folder`. The reason for a failure
    /// goes to the server, so it names no place on this computer.
    fn speak<'a>(
        &'a self,
        lines: &'a [String],
        language: &'a str,
        folder: &'a Path,
    ) -> SpokenFuture<'a>;
}

/// The command line program of sherpa-onnx with a Supertonic voice.
pub struct SherpaSpeaker {
    pub ffmpeg: PathBuf,
    pub sherpa: PathBuf,
    /// The folder of the voice.
    pub voice: Option<PathBuf>,
}

/// The files of a Supertonic voice.
struct Voice {
    duration_predictor: PathBuf,
    text_encoder: PathBuf,
    vector_estimator: PathBuf,
    vocoder: PathBuf,
    settings: PathBuf,
    letters: PathBuf,
    style: PathBuf,
}

/// The voice in a folder, if every file of it is there. The parts of its
/// model may be made smaller, which their names say.
fn voice_in(folder: &Path) -> Option<Voice> {
    let first_of = |names: &[String]| {
        names
            .iter()
            .map(|name| folder.join(name))
            .find(|file| file.is_file())
    };
    let model = |name: &str| first_of(&[format!("{name}.int8.onnx"), format!("{name}.onnx")]);
    let file = |name: &str| first_of(&[name.to_owned()]);
    Some(Voice {
        duration_predictor: model("duration_predictor")?,
        text_encoder: model("text_encoder")?,
        vector_estimator: model("vector_estimator")?,
        vocoder: model("vocoder")?,
        settings: file("tts.json")?,
        letters: file("unicode_indexer.bin")?,
        style: file("voice.bin")?,
    })
}

/// The name of the voice in a folder, if there is one.
pub(crate) fn voice_name(folder: &Path) -> Option<String> {
    if voice_in(folder).is_none() {
        tracing::warn!(folder = %folder.display(), "no voice is there");
        return None;
    }
    Some(folder.file_name()?.to_string_lossy().into_owned())
}

fn option(name: &str, value: &Path) -> std::ffi::OsString {
    let mut option = std::ffi::OsString::from(format!("--{name}="));
    option.push(value);
    option
}

impl SherpaSpeaker {
    /// The sound of one line, as samples.
    async fn line(
        &self,
        voice: &Voice,
        text: &str,
        language: &str,
        folder: &Path,
    ) -> Result<Vec<u8>, String> {
        let said = folder.join("line.wav");
        run(
            "sherpa-onnx",
            Command::new(&self.sherpa)
                .arg(option(
                    "supertonic-duration-predictor",
                    &voice.duration_predictor,
                ))
                .arg(option("supertonic-text-encoder", &voice.text_encoder))
                .arg(option(
                    "supertonic-vector-estimator",
                    &voice.vector_estimator,
                ))
                .arg(option("supertonic-vocoder", &voice.vocoder))
                .arg(option("supertonic-tts-json", &voice.settings))
                .arg(option("supertonic-unicode-indexer", &voice.letters))
                .arg(option("supertonic-voice-style", &voice.style))
                .arg("--num-steps=8")
                .arg(format!("--lang={language}"))
                .arg(option("output-filename", &said))
                // What follows is said, whatever it starts with.
                .args(["--", text]),
        )
        .await?;
        run(
            "ffmpeg",
            Command::new(&self.ffmpeg)
                .args(["-v", "error", "-nostdin", "-i"])
                .arg(&said)
                .args(["-ac", "1", "-ar", &SAMPLES_A_SECOND.to_string()])
                .args(["-f", "s16le", "-"]),
        )
        .await
    }
}

impl Speaker for SherpaSpeaker {
    fn speak<'a>(
        &'a self,
        lines: &'a [String],
        language: &'a str,
        folder: &'a Path,
    ) -> SpokenFuture<'a> {
        Box::pin(async move {
            let voice = self.voice.as_deref().and_then(voice_in).ok_or(
                "No guide voice is set on this computer. Download a Supertonic voice for \
                 sherpa-onnx and name its folder in GUIDE_VOICE.",
            )?;
            let mut said = Vec::new();
            for line in lines {
                said.push(self.line(&voice, line, language, folder).await?);
            }
            let (samples, lines) = one_after_the_other(&said);
            let raw = folder.join("guide.pcm");
            tokio::fs::write(&raw, samples)
                .await
                .map_err(|error| kept_here("the guide voice could not be written", &error))?;
            let sound = folder.join("guide.m4a");
            run(
                "ffmpeg",
                Command::new(&self.ffmpeg)
                    .args(["-v", "error", "-nostdin", "-y", "-f", "s16le"])
                    .args(["-ac", "1", "-ar", &SAMPLES_A_SECOND.to_string(), "-i"])
                    .arg(&raw)
                    .args(["-c:a", "aac", "-b:a", "24k", "-movflags", "+faststart"])
                    .arg(&sound),
            )
            .await?;
            Ok(Spoken { sound, lines })
        })
    }
}

/// The samples of every line with a breath between them, and where each
/// line is.
fn one_after_the_other(said: &[Vec<u8>]) -> (Vec<u8>, Vec<SpokenLine>) {
    let ms_of = |bytes: usize| bytes as u64 * 1000 / (SAMPLES_A_SECOND * BYTES_A_SAMPLE);
    let pause = usize::try_from(PAUSE_MS * SAMPLES_A_SECOND / 1000 * BYTES_A_SAMPLE)
        .expect("a breath is short");
    let mut samples = Vec::new();
    let mut lines = Vec::new();
    for line in said {
        if !lines.is_empty() {
            samples.resize(samples.len() + pause, 0);
        }
        let from_ms = ms_of(samples.len());
        samples.extend_from_slice(line);
        lines.push(SpokenLine {
            from_ms,
            to_ms: ms_of(samples.len()),
        });
    }
    (samples, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_follow_on_each_other_with_a_breath_between() {
        // A second and half a second.
        let said = [vec![1; 48_000], vec![2; 24_000]];

        let (samples, lines) = one_after_the_other(&said);

        assert_eq!(samples.len(), 48_000 + 19_200 + 24_000);
        assert_eq!(
            lines,
            [
                SpokenLine {
                    from_ms: 0,
                    to_ms: 1_000
                },
                SpokenLine {
                    from_ms: 1_400,
                    to_ms: 1_900
                }
            ]
        );
    }
}
