//! What the server and the video workers exchange. A worker runs on a team
//! member's machine, claims one job at a time, says that it still works on
//! it, and ends it as done or failed.

pub mod alignment;
pub mod graphics;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::graphics::Graphic;

/// Where a job is claimed; answers `200` with a [`ClaimedJob`], or `204`
/// when there is none.
pub const CLAIM_PATH: &str = "/api/worker/v1/claim";

/// Where a [`Report`] on a claimed job goes. Answers `409` when the worker
/// does not hold the claim any more, and then has to stop working on it.
#[must_use]
pub fn report_path(claim_id: Uuid) -> String {
    format!("/api/worker/v1/claims/{claim_id}")
}

/// How long the server hears nothing of a claimed job before another claim
/// may take it.
pub const SILENCE_LIMIT: Duration = Duration::from_mins(3);

/// How often a worker says that it still works on a job.
pub const REPORT_PERIOD: Duration = Duration::from_secs(45);

/// A job a worker holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaimedJob {
    /// Names this claim, not the job: a job claimed again has another.
    pub claim_id: Uuid,
    pub work: Work,
}

/// What there is to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Work {
    /// Find the programs that work on videos on the worker's machine.
    CheckTools,
    /// Tell what is said in a video, in [`Part::Said`] parts that follow on
    /// each other from `from_ms` to the video's end.
    Transcribe {
        source_id: Uuid,
        /// What the video's content has to hash to.
        content_hash: String,
        duration_ms: u64,
        /// A code such as `en`, or `auto` until some of it was heard.
        language: String,
        /// The name of the brand it is about, which is said in it and
        /// otherwise misheard.
        brand: String,
        from_ms: u64,
    },
    /// Take still frames of a video, each a [`Part::Still`].
    Stills {
        source_id: Uuid,
        content_hash: String,
        stills: Vec<StillAt>,
    },
    /// Render a cut as a short and upload it to [`short_path`].
    Render {
        source_id: Uuid,
        content_hash: String,
        render_id: Uuid,
        short: Short,
    },
    /// Fetch a clip from [`clip_path`], and tell what is said in it and
    /// shown every few seconds: its [`Part::Frame`]s before the
    /// [`Part::Said`] of the same stretch, from `from_ms` to its end.
    ReadClip {
        clip_id: Uuid,
        /// As in [`Work::Transcribe`], and so is `brand`.
        language: String,
        brand: String,
        from_ms: u64,
    },
    /// Take a still frame of a video every so often, each a
    /// [`Part::Frame`], from `from_ms` to its end.
    Look {
        source_id: Uuid,
        content_hash: String,
        duration_ms: u64,
        every_ms: u64,
        from_ms: u64,
    },
    /// Render a story, upload it as a short, and register it without its
    /// captions as a video of its own. Ends as [`Outcome::StoryRendered`].
    RenderStory {
        render_id: Uuid,
        title: String,
        /// The name of the brand it is about.
        brand: String,
        story: Storyline,
    },
    /// Lay a take of a narration, fetched from [`take_path`], over its part
    /// of a video and upload it as a short. Ends as [`Outcome::Rendered`].
    Narrate {
        source_id: Uuid,
        content_hash: String,
        render_id: Uuid,
        take_id: Uuid,
        narrated: Narrated,
    },
    /// Make a part of a video small and silent, and upload it to
    /// [`preview_path`]. Ends as [`Outcome::Rendered`].
    Preview {
        source_id: Uuid,
        content_hash: String,
        preview_id: Uuid,
        from_ms: u64,
        to_ms: u64,
    },
    /// Read a script aloud and tell when its words are said, in one
    /// [`Part::Spoken`].
    Speak {
        narration_id: Uuid,
        /// A code such as `en`.
        language: String,
        /// As in [`Work::Transcribe`].
        brand: String,
        lines: Vec<String>,
    },
}

/// Where the clip of a job to go through it is fetched, as an MP4 file.
/// Answers as [`report_path`] does when the claim is lost.
#[must_use]
pub fn clip_path(claim_id: Uuid) -> String {
    format!("/api/worker/v1/claims/{claim_id}/clip")
}

/// Where the take of a job to narrate is fetched, as the browser recorded
/// it. Answers as [`report_path`] does when the claim is lost.
#[must_use]
pub fn take_path(claim_id: Uuid) -> String {
    format!("/api/worker/v1/claims/{claim_id}/take")
}

/// A story as it is rendered: its pieces in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Storyline {
    /// Whether it is 16 to 9 in place of upright.
    pub wide: bool,
    pub pieces: Vec<StoryPiece>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryPiece {
    pub shows: Shows,
    pub shown_ms: u64,
    /// What is said over it; may be empty.
    pub line: String,
}

/// What a piece of a story shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shows {
    Footage {
        source_id: Uuid,
        content_hash: String,
        has_sound: bool,
        from_ms: u64,
        to_ms: u64,
        /// How many times faster than it was filmed.
        speed: u32,
    },
    Graphic {
        graphic: Graphic,
    },
}

/// How a picture is framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Framing {
    /// Upright, all of it over a blurred copy of itself.
    Whole,
    /// Upright, only a part of it.
    Cropped {
        /// As [`Short::crop_at`].
        at: u16,
    },
    /// 16 to 9.
    Wide,
}

/// A part of a video with a person's voice over it, and what they say as
/// subtitles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Narrated {
    pub from_ms: u64,
    pub to_ms: u64,
    pub framing: Framing,
    /// Whether the video's own sound is heard low beneath the voice.
    pub original_sound: bool,
    /// How far into the take the part starts.
    pub offset_ms: u64,
    /// The lines that were read.
    pub script: String,
    /// As in [`Work::Transcribe`], and so is `brand`.
    pub language: String,
    pub brand: String,
}

/// A part of a video as an upright video with subtitles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Short {
    pub from_ms: u64,
    pub to_ms: u64,
    /// Where the part of the picture that is kept lies, in thousandths of
    /// the way from the left or the top; none to show the whole picture over
    /// a blurred copy of itself.
    pub crop_at: Option<u16>,
    /// What is said in it, with times from the video's start.
    pub words: Vec<Word>,
}

/// Where a rendered short is uploaded with `PUT`, as an MP4 file of at most
/// [`MAX_SHORT_BYTES`]. Answers as [`report_path`] does.
#[must_use]
pub fn short_path(claim_id: Uuid) -> String {
    format!("/api/worker/v1/claims/{claim_id}/short")
}

/// Where a preview is uploaded as a short is to [`short_path`], of at most
/// [`MAX_PREVIEW_BYTES`].
#[must_use]
pub fn preview_path(claim_id: Uuid) -> String {
    format!("/api/worker/v1/claims/{claim_id}/preview")
}

/// How large a preview is at most: four minutes at the highest bit rate
/// they are made with, and some room.
pub const MAX_PREVIEW_BYTES: u64 = 60_000_000;

/// How large a rendered video is at most: five minutes at the highest bit
/// rate they are rendered with, and some room.
pub const MAX_SHORT_BYTES: u64 = 500_000_000;

/// A still frame of a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StillAt {
    pub cut_id: Uuid,
    pub at_ms: u64,
}

/// How large a still frame is at most.
pub const MAX_STILL_BYTES: usize = 300_000;

/// What a worker says about a job it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Report {
    /// It still works on the job.
    Working,
    /// A part of the job is done, and need not be done again.
    Part {
        part: Part,
    },
    Done {
        outcome: Outcome,
    },
    Failed {
        reason: String,
    },
}

/// What came of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Tools {
        tools: Vec<Tool>,
    },
    /// Every part of a transcript was sent.
    Transcribed,
    /// Every still was sent.
    StillsTaken,
    /// The short or the preview was uploaded.
    Rendered,
    /// The story was uploaded, and registered as this video.
    StoryRendered {
        source_id: Uuid,
    },
    /// Every part of a clip was sent.
    ClipRead,
    /// Every frame of a video was sent.
    Looked,
    /// The script that was read aloud was sent.
    Spoken,
}

/// A part of a job that takes long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Part {
    /// All that is said between two moments of a video.
    Said {
        from_ms: u64,
        to_ms: u64,
        /// The language they are said in, once some are.
        language: Option<String>,
        words: Vec<Word>,
    },
    /// A still frame, as a JPEG of at most [`MAX_STILL_BYTES`].
    Still { still: StillAt, jpeg_base64: String },
    /// What a clip or a video shows at a moment, as a JPEG of the same size at most.
    Frame { at_ms: u64, jpeg_base64: String },
    /// A script read aloud.
    Spoken {
        /// An MP4 file of sound, of at most [`MAX_GUIDE_BYTES`].
        sound_base64: String,
        /// Where each line of the script is in it.
        lines: Vec<SpokenLine>,
        /// What a transcriber heard in it, in order.
        words: Vec<Word>,
    },
}

/// How large the sound of a script read aloud is at most.
pub const MAX_GUIDE_BYTES: usize = 1_400_000;

/// Where a line is said, in milliseconds from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpokenLine {
    pub from_ms: u64,
    pub to_ms: u64,
}

/// How many characters a [`Word`] has at most.
pub const MAX_WORD_CHARS: usize = 100;

/// A word somebody says, in milliseconds from the video's start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub from_ms: u64,
    pub to_ms: u64,
}

/// A program that works on videos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    /// The first line it says about itself; none when it does not run.
    pub version: Option<String>,
    /// Whether only some work takes it.
    #[serde(default)]
    pub optional: bool,
}

/// Where a [`NewSource`] is registered; answers with a
/// [`RegisteredSource`], or `422` with what is wrong with it. A `GET` answers
/// with the ids of the worker's videos.
pub const SOURCES_PATH: &str = "/api/worker/v1/sources";

/// A video on the worker's computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSource {
    /// The name of the brand it is about.
    pub brand: String,
    pub name: String,
    /// 64 lower-case hexadecimal digits that tell its content from others'.
    pub content_hash: String,
    pub duration_ms: u64,
    /// As it is shown, after any rotation.
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    pub has_sound: bool,
}

/// Frames a second, as a fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    pub numerator: u32,
    pub denominator: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisteredSource {
    pub id: Uuid,
}

/// Why the server refused a request, in words for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub error: String,
}
