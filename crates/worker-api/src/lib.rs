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
}

/// What a worker says about a job it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Report {
    /// It still works on the job.
    Working,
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
    Tools { tools: Vec<Tool> },
}

/// A program that works on videos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    /// The first line it says about itself; none when it does not run.
    pub version: Option<String>,
}
