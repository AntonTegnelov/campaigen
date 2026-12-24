//! Checking a kept clip against the terms of its contract, for what sampled
//! minutes cannot show, such as "showed the store page". A worker goes
//! through the clip first ([`readings`]). A language model then reads what
//! was said and looks at the frames, a window at a time, and at the end says
//! of each term whether the clip shows it. Its answers are checked here, and
//! count for nothing until a member confirms them.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use crate::agents::AgentError;
use crate::text::{Body, MAX_NOTE_CHARS, Name, Note};
use crate::video::readings::{self, ReadingsError};
use crate::video::transcripts::TranscriptState;

/// How much of a clip is looked at in one question.
const WINDOW_MS: i64 = 10 * 60_000;

/// How far from an observation its frame may be.
const FRAME_REACH_MS: i64 = 15_000;

/// How many observations a finding points at.
const MAX_MOMENTS: usize = 5;

/// How long the reason of a finding can be, in characters, so that it fits
/// the evidence.
const MAX_WHY_CHARS: usize = 1000;

/// How often the server looks for checks that wait.
const CHECK_PERIOD: Duration = Duration::from_secs(5);

/// What a clip is checked against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agreement {
    /// The game or other brand the contract is for.
    pub brand: String,
    /// What the studio wrote down as the contract's terms; may be empty.
    pub terms: String,
    /// The deliverable the clip is evidence of.
    pub deliverable: String,
}

/// Something said in a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeardLine {
    pub from_ms: i64,
    pub text: String,
}

/// A still frame of a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenFrame {
    pub at_ms: i64,
    pub jpeg: Vec<u8>,
}

/// A part of a clip, with moments counted from the clip's start.
#[derive(Debug, Clone, Copy)]
pub struct ClipWindow<'a> {
    pub from_ms: i64,
    pub to_ms: i64,
    pub lines: &'a [HeardLine],
    pub frames: &'a [SeenFrame],
}

/// Something in a clip that has to do with the terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub at_ms: i64,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Verdict {
    Met,
    NotSeen,
    Unclear,
}

impl Verdict {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::NotSeen => "not_seen",
            Self::Unclear => "unclear",
        }
    }

    fn stored(raw: &str) -> Self {
        match raw {
            "met" => Self::Met,
            "not_seen" => Self::NotSeen,
            "unclear" => Self::Unclear,
            other => unreachable!("the table allows no verdict {other}"),
        }
    }

    /// As a person reads it in the evidence.
    fn in_words(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::NotSeen => "not seen",
            Self::Unclear => "unclear",
        }
    }
}

/// What a clip shows about one term.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Conclusion {
    pub term: String,
    pub verdict: Verdict,
    pub why: String,
    /// The places of the observations it rests on.
    pub observations: Vec<usize>,
}

pub type ReviewFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<Vec<T>, AgentError>> + Send + 'a>>;

pub trait ClipReviewer: Send + Sync {
    /// What is said or shown in the window that has to do with what was
    /// agreed; none when nothing does.
    fn observe<'a>(
        &'a self,
        agreement: &'a Agreement,
        window: ClipWindow<'a>,
    ) -> ReviewFuture<'a, Observation>;

    /// One conclusion for each term that a clip can show, from what was
    /// observed in all of it but `skipped_ms`.
    fn conclude<'a>(
        &'a self,
        agreement: &'a Agreement,
        observations: &'a [Observation],
        skipped_ms: i64,
    ) -> ReviewFuture<'a, Conclusion>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FindingStatus {
    Proposed,
    Confirmed,
    Dismissed,
}

impl FindingStatus {
    fn stored(raw: &str) -> Self {
        match raw {
            "proposed" => Self::Proposed,
            "confirmed" => Self::Confirmed,
            "dismissed" => Self::Dismissed,
            other => unreachable!("the table allows no finding status {other}"),
        }
    }
}

/// A moment a finding rests on, counted from the clip's start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct FindingMoment {
    #[ts(type = "number")]
    pub at_ms: i64,
    pub what: String,
    /// When the frame nearest to it is from, if there is one.
    #[ts(type = "number | null")]
    pub frame_at_ms: Option<i64>,
}

/// What a clip shows about one of the contract's terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ClipFinding {
    pub id: Uuid,
    pub term: String,
    pub verdict: Verdict,
    pub why: String,
    pub status: FindingStatus,
    pub moments: Vec<FindingMoment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum ClipCheckState {
    /// A worker goes through the clip, or will.
    Watching,
    /// The language model compares it with the terms, or will.
    Comparing,
    Finished,
    Stopped {
        reason: String,
    },
}

/// The check of a clip against its contract's terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ClipCheck {
    pub state: ClipCheckState,
    /// How much of the clip the language model declined to look at.
    #[ts(type = "number")]
    pub skipped_ms: i64,
    pub findings: Vec<ClipFinding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FindingChoice {
    Confirmed,
    Dismissed,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct FindingDecision {
    pub status: FindingChoice,
}

#[derive(Debug, thiserror::Error)]
pub enum ChecksError {
    #[error("not found")]
    NotFound,
    #[error("this server has no language model to check clips with")]
    NoReviewer,
    /// What was confirmed is in the evidence, which a member edits there.
    #[error("the finding is in the deliverable's evidence already")]
    Confirmed,
    #[error(
        "the deliverable's evidence would be longer than {MAX_NOTE_CHARS} characters; shorten it first"
    )]
    EvidenceFull,
    #[error(transparent)]
    Reading(#[from] ReadingsError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has a kept clip checked; returns its contract. A check that stopped goes
/// on from where it was, with the terms it began with, and one that finished
/// starts over.
pub async fn ask(db: &PgPool, organisation_id: Uuid, clip_id: Uuid) -> Result<Uuid, ChecksError> {
    let resumed = sqlx::query_scalar!(
        "update clip_checks k set status = 'waiting', failure = null, asked_at = now()
         from evidence_clips c join deliverables d on d.id = c.deliverable_id
         where c.id = k.clip_id and c.organisation_id = $1 and c.id = $2
           and k.status = 'stopped'
         returning d.contract_id",
        organisation_id,
        clip_id
    )
    .fetch_optional(db)
    .await?;
    if let Some(contract_id) = resumed {
        return Ok(contract_id);
    }
    Ok(readings::ask(db, organisation_id, clip_id).await?)
}

/// The checks of the clips of a contract, by clip.
pub(super) async fn of_contract(
    db: &mut PgConnection,
    contract_id: Uuid,
) -> Result<HashMap<Uuid, ClipCheck>, sqlx::Error> {
    let mut findings: HashMap<Uuid, Vec<ClipFinding>> = HashMap::new();
    let rows = sqlx::query!(
        "select f.id, f.clip_id, f.term, f.verdict, f.why, f.status
         from clip_findings f
         join evidence_clips c on c.id = f.clip_id
         join deliverables d on d.id = c.deliverable_id
         where d.contract_id = $1
         order by f.clip_id, f.position",
        contract_id
    )
    .fetch_all(&mut *db)
    .await?;
    let mut moments = moments_of_contract(db, contract_id).await?;
    for row in rows {
        findings.entry(row.clip_id).or_default().push(ClipFinding {
            moments: moments.remove(&row.id).unwrap_or_default(),
            id: row.id,
            term: row.term,
            verdict: Verdict::stored(&row.verdict),
            why: row.why,
            status: FindingStatus::stored(&row.status),
        });
    }
    let checks = sqlx::query!(
        r#"select r.clip_id, r.finished_at is not null as "read!", j.failure as "reading_failure?",
                  k.status as "status?", k.failure as "failure?", k.skipped_ms as "skipped_ms?"
           from clip_readings r
           join evidence_clips c on c.id = r.clip_id
           join deliverables d on d.id = c.deliverable_id
           left join clip_checks k on k.clip_id = r.clip_id
           left join lateral (select failure from worker_jobs
                              where clip_id = r.clip_id
                              order by created_at desc limit 1) j on true
           where d.contract_id = $1"#,
        contract_id
    )
    .fetch_all(db)
    .await?;
    Ok(checks
        .into_iter()
        .map(|row| {
            let state = match (
                readings::state(row.read, row.reading_failure),
                row.status.as_deref(),
            ) {
                (TranscriptState::Stopped { reason }, _) => ClipCheckState::Stopped { reason },
                (TranscriptState::Finished, Some("finished")) => ClipCheckState::Finished,
                (TranscriptState::Finished, Some("stopped")) => ClipCheckState::Stopped {
                    reason: row.failure.expect("a stopped check has its reason"),
                },
                (TranscriptState::Finished, _) => ClipCheckState::Comparing,
                (TranscriptState::Working, _) => ClipCheckState::Watching,
            };
            let check = ClipCheck {
                state,
                skipped_ms: row.skipped_ms.unwrap_or_default(),
                findings: findings.remove(&row.clip_id).unwrap_or_default(),
            };
            (row.clip_id, check)
        })
        .collect())
}

/// The moments the findings of a contract's clips rest on, by finding.
async fn moments_of_contract(
    db: &mut PgConnection,
    contract_id: Uuid,
) -> Result<HashMap<Uuid, Vec<FindingMoment>>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select f.id, o.at_ms, o.what, n.at_ms as "frame_at_ms?"
           from clip_findings f
           join evidence_clips c on c.id = f.clip_id
           join deliverables d on d.id = c.deliverable_id
           join clip_observations o
             on o.clip_id = f.clip_id and o.position = any(f.observations)
           left join lateral (select at_ms from clip_frames
                              where clip_id = o.clip_id and abs(at_ms - o.at_ms) <= $2
                              order by abs(at_ms - o.at_ms), at_ms limit 1) n on true
           where d.contract_id = $1
           order by o.at_ms, o.position"#,
        contract_id,
        FRAME_REACH_MS
    )
    .fetch_all(db)
    .await?;
    let mut moments: HashMap<Uuid, Vec<FindingMoment>> = HashMap::new();
    for row in rows {
        moments.entry(row.id).or_default().push(FindingMoment {
            at_ms: row.at_ms,
            what: row.what,
            frame_at_ms: row.frame_at_ms,
        });
    }
    Ok(moments)
}

/// A frame of a clip from `at_ms`, as a JPEG.
pub async fn frame(
    db: &PgPool,
    organisation_id: Uuid,
    clip_id: Uuid,
    at_ms: i64,
) -> Result<Vec<u8>, ChecksError> {
    sqlx::query_scalar!(
        "select f.jpeg from clip_frames f join evidence_clips c on c.id = f.clip_id
         where c.organisation_id = $1 and c.id = $2 and c.deliverable_id is not null
           and f.at_ms = $3",
        organisation_id,
        clip_id,
        at_ms
    )
    .fetch_optional(db)
    .await?
    .ok_or(ChecksError::NotFound)
}

/// Dismisses a finding on behalf of `user_id`, or confirms it, which adds it
/// to the deliverable's evidence; returns its contract. One that was
/// dismissed can still be confirmed.
pub async fn decide(
    db: &PgPool,
    organisation_id: Uuid,
    finding_id: Uuid,
    user_id: Uuid,
    choice: FindingChoice,
) -> Result<Uuid, ChecksError> {
    let mut tx = db.begin().await?;
    let finding = sqlx::query!(
        "select f.term, f.verdict, f.why, f.status, f.clip_id, f.observations, c.stream_id,
                d.id as deliverable_id, d.contract_id
         from clip_findings f
         join evidence_clips c on c.id = f.clip_id
         join deliverables d on d.id = c.deliverable_id
         where c.organisation_id = $1 and f.id = $2
         for update of f, d",
        organisation_id,
        finding_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ChecksError::NotFound)?;
    if FindingStatus::stored(&finding.status) == FindingStatus::Confirmed {
        return Err(ChecksError::Confirmed);
    }
    let status = match choice {
        FindingChoice::Confirmed => "confirmed",
        FindingChoice::Dismissed => "dismissed",
    };
    sqlx::query!(
        "update clip_findings set status = $2, decided_by = $3, decided_at = now() where id = $1",
        finding_id,
        status,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    if choice == FindingChoice::Confirmed {
        let moments = sqlx::query_scalar!(
            "select at_ms from clip_observations
             where clip_id = $1 and position = any($2) order by at_ms, position",
            finding.clip_id,
            &finding.observations
        )
        .fetch_all(&mut *tx)
        .await?;
        let line = evidence_line(
            &finding.term,
            Verdict::stored(&finding.verdict),
            &finding.why,
            &finding.stream_id,
            &moments,
        );
        if !add_evidence(&mut tx, finding.deliverable_id, &line).await? {
            return Err(ChecksError::EvidenceFull);
        }
    }
    tx.commit().await?;
    Ok(finding.contract_id)
}

/// Adds a line to a deliverable's evidence, unless that would be longer than
/// a member can save it. Returns whether it did.
async fn add_evidence(
    db: &mut PgConnection,
    deliverable_id: Uuid,
    line: &str,
) -> Result<bool, sqlx::Error> {
    let added = sqlx::query!(
        "update deliverables
         set evidence = case when evidence = '' then $2 else evidence || E'\\n' || $2 end
         where id = $1 and char_length(evidence) + 1 + char_length($2) <= $3",
        deliverable_id,
        line,
        i32::try_from(MAX_NOTE_CHARS).expect("it is a small number")
    )
    .execute(db)
    .await?;
    Ok(added.rows_affected() == 1)
}

/// What a confirmed finding adds to the evidence, with the moments counted
/// from the start of the kept clip.
fn evidence_line(
    term: &str,
    verdict: Verdict,
    why: &str,
    stream_id: &str,
    moments: &[i64],
) -> String {
    let mut line = format!("{term}: {}.", verdict.in_words());
    if !why.is_empty() {
        write!(line, " {why}").expect("writing to a string succeeds");
    }
    write!(line, " (Kept clip of stream {stream_id}").expect("writing to a string succeeds");
    for (place, ms) in moments.iter().enumerate() {
        let seconds = ms / 1000;
        write!(
            line,
            "{} {}:{:02}:{:02}",
            if place == 0 { " at" } else { "," },
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
        .expect("writing to a string succeeds");
    }
    line.push(')');
    line
}

/// A check that waits, with what the clip is checked against.
struct WaitingCheck {
    clip_id: Uuid,
    done_ms: i64,
    skipped_ms: i64,
    duration_ms: i64,
    agreement: Agreement,
}

/// Goes through every check that waits, window by window, and concludes it.
/// One the reviewer fails at is stopped with the reason, until a member asks
/// again; a window it declines to look at is skipped, since it would decline
/// it again. Returns how many findings were made.
///
/// # Errors
///
/// Fails when the database does; the checks then go on the next time.
pub async fn work_on_checks(
    db: &PgPool,
    reviewer: &dyn ClipReviewer,
) -> Result<usize, sqlx::Error> {
    let mut made = 0;
    while let Some(check) = next_waiting(db).await? {
        if check.done_ms < check.duration_ms {
            look_at_window(db, reviewer, &check).await?;
        } else {
            made += conclude(db, reviewer, &check).await?;
        }
    }
    Ok(made)
}

async fn next_waiting(db: &PgPool) -> Result<Option<WaitingCheck>, sqlx::Error> {
    let waiting = sqlx::query!(
        r#"select k.clip_id, k.done_ms, k.skipped_ms, r.done_ms as duration_ms, b.name as brand,
                o.terms, d.description,
                k.agreement as "agreement: Json<Agreement>"
         from clip_checks k
         join clip_readings r on r.clip_id = k.clip_id
         join evidence_clips c on c.id = k.clip_id
         join deliverables d on d.id = c.deliverable_id
         join contracts o on o.id = d.contract_id
         join campaign_groups g on g.id = o.group_id
         join campaigns p on p.id = g.campaign_id
         join brands b on b.id = p.brand_id
         where k.status = 'waiting'
         order by k.asked_at limit 1"#
    )
    .fetch_optional(db)
    .await?;
    Ok(waiting.map(|row| WaitingCheck {
        clip_id: row.clip_id,
        done_ms: row.done_ms,
        skipped_ms: row.skipped_ms,
        duration_ms: row.duration_ms,
        agreement: row.agreement.map_or(
            Agreement {
                brand: row.brand,
                terms: row.terms,
                deliverable: row.description,
            },
            |Json(agreement)| agreement,
        ),
    }))
}

/// Looks at the next window of the clip and keeps what was observed in it,
/// in one transaction with how far the check has come.
async fn look_at_window(
    db: &PgPool,
    reviewer: &dyn ClipReviewer,
    check: &WaitingCheck,
) -> Result<(), sqlx::Error> {
    let until = (check.done_ms + WINDOW_MS).min(check.duration_ms);
    let lines = sqlx::query_as!(
        HeardLine,
        "select from_ms, text from clip_lines
         where clip_id = $1 and from_ms >= $2 and from_ms < $3 order by from_ms, position",
        check.clip_id,
        check.done_ms,
        until
    )
    .fetch_all(db)
    .await?;
    let frames = sqlx::query_as!(
        SeenFrame,
        "select at_ms, jpeg from clip_frames
         where clip_id = $1 and at_ms >= $2 and at_ms < $3 order by at_ms",
        check.clip_id,
        check.done_ms,
        until
    )
    .fetch_all(db)
    .await?;
    let window = ClipWindow {
        from_ms: check.done_ms,
        to_ms: until,
        lines: &lines,
        frames: &frames,
    };
    let mut skipped_ms = 0;
    let observed = if lines.is_empty() && frames.is_empty() {
        Vec::new()
    } else {
        match reviewer.observe(&check.agreement, window).await {
            Ok(observed) => observed,
            Err(AgentError::Refused) => {
                tracing::warn!(clip = %check.clip_id, from = check.done_ms, "a window was declined");
                skipped_ms = until - check.done_ms;
                Vec::new()
            }
            Err(error) => return stop(db, check.clip_id, &error).await,
        }
    };
    let mut tx = db.begin().await?;
    // Only while the check stands where it was read, so a window looked at
    // twice at once counts once.
    let moved = sqlx::query!(
        "update clip_checks set done_ms = $3, skipped_ms = skipped_ms + $4, agreement = $5
         where clip_id = $1 and status = 'waiting' and done_ms = $2",
        check.clip_id,
        check.done_ms,
        until,
        skipped_ms,
        Json(&check.agreement) as _
    )
    .execute(&mut *tx)
    .await?;
    if moved.rows_affected() == 0 {
        return Ok(());
    }
    for observation in observed {
        let what = Body::parse(&observation.what)
            .ok()
            .filter(|_| (check.done_ms..until).contains(&observation.at_ms));
        let Some(what) = what else {
            tracing::info!(clip = %check.clip_id, at = observation.at_ms, "an observation that cannot be was dropped");
            continue;
        };
        sqlx::query!(
            "insert into clip_observations (clip_id, position, at_ms, what)
             select $1, count(*)::integer, $2, $3 from clip_observations where clip_id = $1",
            check.clip_id,
            observation.at_ms,
            what.as_str()
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Has the whole clip concluded from what was observed, keeps the findings
/// and only the frames they point at. Returns how many findings there are.
async fn conclude(
    db: &PgPool,
    reviewer: &dyn ClipReviewer,
    check: &WaitingCheck,
) -> Result<usize, sqlx::Error> {
    let observations = sqlx::query_as!(
        Observation,
        "select at_ms, what from clip_observations where clip_id = $1 order by position",
        check.clip_id
    )
    .fetch_all(db)
    .await?;
    let concluded = match reviewer
        .conclude(&check.agreement, &observations, check.skipped_ms)
        .await
    {
        Ok(concluded) => concluded,
        Err(error @ AgentError::Unavailable(_)) => {
            stop(db, check.clip_id, &error).await?;
            return Ok(0);
        }
        Err(error) => {
            stop_to_start_over(db, check.clip_id, &error).await?;
            return Ok(0);
        }
    };
    // One term left out would look as if the contract did not have it.
    let usable: Option<Vec<UsableFinding>> = concluded
        .iter()
        .map(|conclusion| usable(conclusion, observations.len()))
        .collect();
    let Some(findings) = usable else {
        let error = AgentError::Unusable("a term or its reason cannot be kept".to_owned());
        stop_to_start_over(db, check.clip_id, &error).await?;
        return Ok(0);
    };
    let mut tx = db.begin().await?;
    let finished = sqlx::query!(
        "update clip_checks set status = 'finished' where clip_id = $1 and status = 'waiting'",
        check.clip_id
    )
    .execute(&mut *tx)
    .await?;
    if finished.rows_affected() == 0 {
        return Ok(0);
    }
    for (position, finding) in (0_i32..).zip(&findings) {
        sqlx::query!(
            "insert into clip_findings (clip_id, position, term, verdict, why, observations)
             values ($1, $2, $3, $4, $5, $6)",
            check.clip_id,
            position,
            finding.term.as_str(),
            finding.verdict.as_str(),
            finding.why.as_str(),
            &finding.observations
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "delete from clip_frames f
         where f.clip_id = $1 and not exists (
             select 1 from clip_findings d
             join clip_observations o
               on o.clip_id = d.clip_id and o.position = any(d.observations)
             join lateral (select at_ms from clip_frames
                           where clip_id = o.clip_id and abs(at_ms - o.at_ms) <= $2
                           order by abs(at_ms - o.at_ms), at_ms limit 1) n on true
             where d.clip_id = f.clip_id and n.at_ms = f.at_ms)",
        check.clip_id,
        FRAME_REACH_MS
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(findings.len())
}

async fn stop(db: &PgPool, clip_id: Uuid, error: &AgentError) -> Result<(), sqlx::Error> {
    tracing::warn!(clip = %clip_id, %error, "checking a clip failed");
    sqlx::query!(
        "update clip_checks set status = 'stopped', failure = $2
         where clip_id = $1 and status = 'waiting'",
        clip_id,
        error.to_string()
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Stops a check whose conclusion the same observations would fail again:
/// asked for once more, it looks at the clip from its start.
async fn stop_to_start_over(
    db: &PgPool,
    clip_id: Uuid,
    error: &AgentError,
) -> Result<(), sqlx::Error> {
    tracing::warn!(clip = %clip_id, %error, "concluding the check of a clip failed");
    let mut tx = db.begin().await?;
    let stopped = sqlx::query!(
        "update clip_checks
         set status = 'stopped', failure = $2, done_ms = 0, skipped_ms = 0, agreement = null
         where clip_id = $1 and status = 'waiting'",
        clip_id,
        error.to_string()
    )
    .execute(&mut *tx)
    .await?;
    if stopped.rows_affected() == 1 {
        sqlx::query!("delete from clip_observations where clip_id = $1", clip_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// A conclusion as it is kept.
#[derive(Debug, PartialEq, Eq)]
struct UsableFinding {
    term: Name,
    verdict: Verdict,
    why: Note,
    observations: Vec<i32>,
}

/// The conclusion with the observations there are, if its texts can be
/// kept. A term is met only where an observation shows it.
fn usable(conclusion: &Conclusion, observed: usize) -> Option<UsableFinding> {
    let mut observations: Vec<i32> = conclusion
        .observations
        .iter()
        .filter(|place| **place < observed)
        .filter_map(|place| i32::try_from(*place).ok())
        .take(MAX_MOMENTS)
        .collect();
    observations.sort_unstable();
    observations.dedup();
    let verdict = if conclusion.verdict == Verdict::Met && observations.is_empty() {
        Verdict::Unclear
    } else {
        conclusion.verdict
    };
    Some(UsableFinding {
        term: Name::parse(&conclusion.term).ok()?,
        verdict,
        why: Note::parse(&conclusion.why)
            .ok()
            .filter(|why| why.as_str().chars().count() <= MAX_WHY_CHARS)?,
        observations,
    })
}

/// Works on the checks that wait, for as long as the server runs.
pub async fn keep_checking(db: PgPool, reviewer: Arc<dyn ClipReviewer>) {
    let mut ticks = tokio::time::interval(CHECK_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match work_on_checks(&db, reviewer.as_ref()).await {
            Ok(0) => {}
            Ok(findings) => tracing::info!(findings, "clips were checked"),
            Err(error) => tracing::error!(%error, "checking clips failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conclusion(verdict: Verdict, observations: &[usize]) -> Conclusion {
        Conclusion {
            term: "Shows the store page".to_owned(),
            verdict,
            why: "It was open.".to_owned(),
            observations: observations.to_vec(),
        }
    }

    #[test]
    fn a_term_is_met_only_where_an_observation_shows_it() {
        let shown = usable(&conclusion(Verdict::Met, &[1, 0, 1, 7]), 2).unwrap();
        let claimed = usable(&conclusion(Verdict::Met, &[7]), 2).unwrap();
        let absent = usable(&conclusion(Verdict::NotSeen, &[]), 2).unwrap();

        assert_eq!(
            (shown.verdict, shown.observations),
            (Verdict::Met, vec![0, 1])
        );
        assert_eq!(claimed.verdict, Verdict::Unclear);
        assert_eq!(absent.verdict, Verdict::NotSeen);
    }

    #[test]
    fn evidence_names_the_moments_in_the_kept_clip() {
        let line = evidence_line(
            "Shows the store page",
            Verdict::Met,
            "It was open.",
            "b1",
            &[430_500, 3_723_000],
        );
        let without = evidence_line("Says the name", Verdict::NotSeen, "", "b1", &[]);

        assert_eq!(
            line,
            "Shows the store page: met. It was open. (Kept clip of stream b1 at 0:07:10, 1:02:03)"
        );
        assert_eq!(without, "Says the name: not seen. (Kept clip of stream b1)");
    }
}
