//! What a video file is: its length, picture and sound, as `ffprobe` says,
//! and its content as a hash.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use campaigen_worker_api::FrameRate;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("{0}: {1}")]
    File(PathBuf, std::io::Error),
    #[error("ffprobe could not run: {0}")]
    NotRun(std::io::Error),
    #[error("ffprobe could not read the file: {0}")]
    NotRead(String),
    #[error("the file is not a video this can use: {0}")]
    NotAVideo(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Media {
    pub duration_ms: u64,
    /// As it is shown, after any rotation.
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    pub has_sound: bool,
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Deserialize)]
struct Format {
    /// In seconds; missing for some files that were cut off.
    duration: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    /// How wide a pixel is for its height, such as `4:3`; `0:1` or missing
    /// when the file does not say.
    sample_aspect_ratio: Option<String>,
    /// Such as `30000/1001`.
    avg_frame_rate: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Default, Deserialize)]
struct Disposition {
    /// 1 for a cover picture kept as a video stream.
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Deserialize)]
struct SideData {
    /// In degrees; a phone held upright films with 90 or -90.
    rotation: Option<f64>,
}

/// Reads what `file` is with the program `ffprobe`.
///
/// # Errors
///
/// When it is not a video with a picture and a length.
pub async fn probe(ffprobe: &Path, file: &Path) -> Result<Media, MediaError> {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-print_format", "json"])
        .args(["-show_format", "-show_streams", "-i"])
        .arg(file)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(MediaError::NotRun)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(MediaError::NotRead(said.trim().to_owned()));
    }
    described(&output.stdout)
}

fn described(probe: &[u8]) -> Result<Media, MediaError> {
    let not_a_video = |why: &str| MediaError::NotAVideo(why.to_owned());
    let probe: Probe =
        serde_json::from_slice(probe).map_err(|error| MediaError::NotRead(error.to_string()))?;
    let is = |stream: &Stream, kind: &str| stream.codec_type.as_deref() == Some(kind);
    let picture = probe
        .streams
        .iter()
        .find(|stream| is(stream, "video") && stream.disposition.attached_pic == 0)
        .ok_or_else(|| not_a_video("it has no picture"))?;
    let (Some(stored_width), Some(height)) = (picture.width, picture.height) else {
        return Err(not_a_video("its picture has no size"));
    };
    let width = shown_width(stored_width, picture.sample_aspect_ratio.as_deref())
        .ok_or_else(|| not_a_video("its picture has no size"))?;
    let seconds: f64 = probe
        .format
        .duration
        .and_then(|duration| duration.parse().ok())
        .filter(|seconds: &f64| seconds.is_finite() && *seconds > 0.0)
        .ok_or_else(|| not_a_video("it has no length"))?;
    let frame_rate = picture
        .avg_frame_rate
        .as_deref()
        .and_then(|rate| rate.split_once('/'))
        .and_then(|(numerator, denominator)| {
            Some(FrameRate {
                numerator: numerator.parse().ok().filter(|value| *value > 0)?,
                denominator: denominator.parse().ok().filter(|value| *value > 0)?,
            })
        })
        .ok_or_else(|| not_a_video("it has no frame rate"))?;
    let sideways = picture
        .side_data_list
        .iter()
        .filter_map(|data| data.rotation)
        .any(|degrees| (degrees.abs() % 180.0 - 90.0).abs() < 1.0);
    let (width, height) = if sideways {
        (height, width)
    } else {
        (width, height)
    };
    Ok(Media {
        duration_ms: std::time::Duration::from_secs_f64(seconds)
            .as_millis()
            .try_into()
            .map_err(|_| not_a_video("its length is not a length"))?,
        width,
        height,
        frame_rate,
        has_sound: probe.streams.iter().any(|stream| is(stream, "audio")),
    })
}

/// How wide `width` pixels are shown when each is `ratio` as wide as high,
/// and square unless the file says otherwise.
fn shown_width(width: u32, ratio: Option<&str>) -> Option<u32> {
    let ratio = ratio
        .and_then(|ratio| ratio.split_once(':'))
        .and_then(|(wide, high)| Some((wide.parse::<u64>().ok()?, high.parse::<u64>().ok()?)))
        .filter(|(wide, high)| *wide > 0 && *high > 0);
    let (wide, high) = ratio.unwrap_or((1, 1));
    let shown = (u64::from(width).checked_mul(wide)? + high / 2) / high;
    u32::try_from(shown).ok()
}

/// How much of a file each sample of its hash reads.
const SAMPLE_BYTES: u64 = 1024 * 1024;

/// How many samples a hash takes, the first and last bytes among them.
const SAMPLES: u64 = 64;

/// A hash of what the file holds: of all of it when it is small, and of its
/// size and samples spread evenly over it when it is large, so that a video
/// of hours is told from others in a second.
///
/// # Errors
///
/// When the file cannot be read.
pub fn content_hash(path: &Path) -> Result<String, MediaError> {
    let failed = |error| MediaError::File(path.to_owned(), error);
    let mut file = File::open(path).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    let mut hash = Sha256::new();
    hash.update(size.to_le_bytes());
    let mut sample = Vec::new();
    for start in sample_starts(size) {
        file.seek(SeekFrom::Start(start)).map_err(failed)?;
        sample.clear();
        (&mut file)
            .take(SAMPLE_BYTES)
            .read_to_end(&mut sample)
            .map_err(failed)?;
        hash.update(&sample);
    }
    let mut digits = String::new();
    for byte in hash.finalize() {
        write!(digits, "{byte:02x}").expect("writing to a string succeeds");
    }
    Ok(digits)
}

/// Where the samples of a file of `size` bytes start. Samples of a small
/// file follow on each other and cover it.
fn sample_starts(size: u64) -> Vec<u64> {
    if size <= SAMPLES * SAMPLE_BYTES {
        return (0..size.div_ceil(SAMPLE_BYTES))
            .map(|index| index * SAMPLE_BYTES)
            .collect();
    }
    let last = size - SAMPLE_BYTES;
    (0..SAMPLES)
        .map(|index| {
            let start = u128::from(last) * u128::from(index) / u128::from(SAMPLES - 1);
            u64::try_from(start).expect("it is within the file")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_video_is_as_high_as_it_is_shown_and_cover_art_is_no_picture() {
        let probe = br#"{
            "streams": [
                { "codec_type": "video", "width": 600, "height": 600, "avg_frame_rate": "0/0",
                  "disposition": { "attached_pic": 1 } },
                { "codec_type": "video", "width": 1920, "height": 1080,
                  "avg_frame_rate": "30000/1001", "disposition": { "attached_pic": 0 },
                  "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": -90 }] },
                { "codec_type": "audio" }
            ],
            "format": { "duration": "12.345000" }
        }"#;

        let media = described(probe).unwrap();

        assert_eq!(
            media,
            Media {
                duration_ms: 12_345,
                width: 1080,
                height: 1920,
                frame_rate: FrameRate {
                    numerator: 30_000,
                    denominator: 1_001
                },
                has_sound: true,
            }
        );
    }

    #[test]
    fn a_picture_is_as_wide_as_its_pixels_are_shown() {
        assert_eq!(shown_width(1440, Some("4:3")), Some(1920));
        assert_eq!(shown_width(1440, Some("1:1")), Some(1440));
        assert_eq!(shown_width(1440, Some("0:1")), Some(1440));
        assert_eq!(shown_width(1440, None), Some(1440));
    }

    #[test]
    fn a_song_is_not_a_video() {
        let probe = br#"{ "streams": [{ "codec_type": "audio" }], "format": { "duration": "9" } }"#;

        assert!(matches!(described(probe), Err(MediaError::NotAVideo(_))));
    }

    #[test]
    fn samples_cover_a_small_file_and_reach_the_end_of_a_large_one() {
        assert_eq!(sample_starts(0), [] as [u64; 0]);
        assert_eq!(sample_starts(1), [0]);
        assert_eq!(
            sample_starts(2 * SAMPLE_BYTES + 1),
            [0, SAMPLE_BYTES, 2 * SAMPLE_BYTES]
        );

        let size = 300 * 1024 * 1024 * 1024;
        let starts = sample_starts(size);

        assert_eq!(starts.len(), 64);
        assert_eq!((starts[0], starts[63]), (0, size - SAMPLE_BYTES));
    }
}
