//! What the server and the video workers exchange. A worker runs on a team
//! member's machine, claims one job at a time, says that it still works on
//! it, and ends it as done or failed.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedJob {
    /// Names this claim, not the job: a job claimed again has another.
    pub claim_id: Uuid,
    pub work: Work,
}

/// What there is to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        from_ms: u64,
    },
    /// Take still frames of a video, each a [`Part::Still`].
    Stills {
        source_id: Uuid,
        content_hash: String,
        stills: Vec<StillAt>,
    },
}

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
}

/// Where a [`NewSource`] is registered; answers with a
/// [`RegisteredSource`], or `422` with what is wrong with it.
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
