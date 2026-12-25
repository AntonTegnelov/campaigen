//! The jobs video workers do. A worker claims one at a time and reports on
//! it by its claim. A job whose worker has gone silent is claimed again,
//! and fails after [`MAX_FRUITLESS_CLAIMS`] in a row that came to nothing.

use campaigen_worker_api::{ClaimedJob, Outcome, Part, Report, SILENCE_LIMIT, Work};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::workers::CurrentWorker;
use super::{films, guides, looks, previews, readings, shorts, stills, transcripts};

/// How many claims in a row may come to nothing before the job fails.
pub const MAX_FRUITLESS_CLAIMS: i32 = 3;

/// Why a report was not taken in.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("the worker does not hold this claim")]
    ClaimLost,
    #[error("the report is about another kind of job")]
    NotThisJob,
    #[error("the part is not one the server can keep")]
    InvalidPart,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Leaves a job for one worker, about a video when it is about one.
pub(super) async fn ask_worker(
    db: &mut PgConnection,
    organisation_id: Uuid,
    worker_id: Uuid,
    source_id: Option<Uuid>,
    work: &Work,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into worker_jobs (organisation_id, for_worker_id, source_id, work)
         values ($1, $2, $3, $4)",
        organisation_id,
        worker_id,
        source_id,
        Json(work) as _
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes the worker's claim away, so another can do the job.
pub(super) async fn release(db: &mut PgConnection, worker_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update worker_jobs
         set status = 'waiting', claim_id = null, claimed_by = null, heard_at = null
         where claimed_by = $1",
        worker_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Gives the worker the oldest job it can do, by the programs it was last
/// found to have: one that waits, or one whose
/// worker has been silent for [`SILENCE_LIMIT`]. A worker that starts again
/// waits that long for its own job too, since another copy of it may still
/// be working on it.
pub async fn claim(db: &PgPool, worker: CurrentWorker) -> Result<Option<ClaimedJob>, sqlx::Error> {
    let silent_since = OffsetDateTime::now_utc() - SILENCE_LIMIT;
    let mut tx = db.begin().await?;
    sqlx::query!(
        "update worker_jobs
         set status = 'failed', ended_at = now(), claim_id = null, claimed_by = null,
             heard_at = null, failure = 'The worker stopped before it was done, several times.'
         where organisation_id = $1 and status = 'claimed' and heard_at < $2
           and fruitless_claims >= $3",
        worker.organisation_id,
        silent_since,
        MAX_FRUITLESS_CLAIMS
    )
    .execute(&mut *tx)
    .await?;
    let claimed = sqlx::query!(
        r#"update worker_jobs
           set status = 'claimed', claim_id = gen_random_uuid(), claimed_by = $2,
               heard_at = now(), fruitless_claims = fruitless_claims + 1
           where id = (select id from worker_jobs
                       where organisation_id = $1
                         and (for_worker_id = $2
                              or for_worker_id is null
                                 and $2 in (select id from equipped_workers)
                                 and (work->>'kind' <> 'speak'
                                      or $2 in (select id from speaking_workers)))
                         and (status = 'waiting'
                              or status = 'claimed' and heard_at < $3)
                       order by created_at, id
                       limit 1
                       for update skip locked)
           returning claim_id as "claim_id!", work as "work: Json<Work>""#,
        worker.organisation_id,
        worker.id,
        silent_since
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(job) = claimed else {
        tx.commit().await?;
        return Ok(None);
    };
    let mut work = job.work.0;
    // Some of what there is to do is settled only now.
    match &mut work {
        Work::CheckTools
        | Work::Render { .. }
        | Work::Speak { .. }
        | Work::Preview { .. }
        | Work::Narrate { .. }
        | Work::RenderStory { .. } => {}
        Work::Transcribe {
            source_id,
            from_ms,
            language,
            brand,
            ..
        } => {
            let standing = transcripts::standing(&mut tx, *source_id).await?;
            *from_ms = standing.done_ms;
            *language = standing.language;
            *brand = standing.brand;
        }
        Work::Look {
            source_id, from_ms, ..
        } => *from_ms = looks::next_ms(&mut tx, *source_id).await?,
        Work::ReadClip {
            clip_id,
            language,
            brand,
            from_ms,
        } => {
            let standing = readings::standing(&mut tx, *clip_id).await?;
            *from_ms = standing.done_ms;
            *language = standing.language;
            *brand = standing.brand;
        }
        Work::Stills {
            source_id, stills, ..
        } => *stills = stills::missing(&mut tx, *source_id).await?,
    }
    tx.commit().await?;
    Ok(Some(ClaimedJob {
        claim_id: job.claim_id,
        work,
    }))
}

/// Takes in what the worker says about the job it holds. A part of it that
/// is done starts the count of fruitless claims over.
pub async fn report(
    db: &PgPool,
    worker: CurrentWorker,
    claim_id: Uuid,
    report: Report,
) -> Result<(), ReportError> {
    let mut tx = db.begin().await?;
    let work = held(&mut tx, worker, claim_id).await?;
    match report {
        Report::Working => heard(&mut tx, claim_id, false).await?,
        Report::Part { part } => {
            let progress = take_part(&mut tx, work, part).await?;
            heard(&mut tx, claim_id, progress).await?;
        }
        Report::Done { outcome } => {
            match (&work, &outcome) {
                (Work::CheckTools, Outcome::Tools { .. })
                | (Work::Stills { .. }, Outcome::StillsTaken) => {}
                (
                    Work::Render { render_id, .. } | Work::Narrate { render_id, .. },
                    Outcome::Rendered,
                ) => {
                    if !shorts::is_finished(&mut tx, *render_id).await? {
                        return Err(ReportError::InvalidPart);
                    }
                }
                (
                    Work::RenderStory {
                        render_id,
                        title,
                        story,
                        ..
                    },
                    Outcome::StoryRendered { source_id },
                ) => {
                    if !shorts::is_finished(&mut tx, *render_id).await?
                        || !films::finish(&mut tx, worker, *render_id, *source_id, title, story)
                            .await?
                    {
                        return Err(ReportError::InvalidPart);
                    }
                }
                (Work::Preview { preview_id, .. }, Outcome::Rendered) => {
                    if !previews::is_finished(&mut tx, *preview_id).await? {
                        return Err(ReportError::InvalidPart);
                    }
                }
                (Work::Transcribe { source_id, .. }, Outcome::Transcribed) => {
                    transcripts::finish(&mut tx, *source_id).await?;
                }
                (Work::Speak { narration_id, .. }, Outcome::Spoken) => {
                    if !guides::is_kept(&mut tx, *narration_id).await? {
                        return Err(ReportError::InvalidPart);
                    }
                }
                (Work::Look { source_id, .. }, Outcome::Looked) => {
                    looks::finish(&mut tx, *source_id).await?;
                }
                (Work::ReadClip { clip_id, .. }, Outcome::ClipRead) => {
                    readings::finish(&mut tx, *clip_id).await?;
                }
                _ => return Err(ReportError::NotThisJob),
            }
            end(&mut tx, claim_id, "done", Some(outcome), None).await?;
            if let Work::Stills { source_id, .. } = work {
                // Of cuts that did not fit in the job or moved meanwhile.
                stills::ask(&mut tx, worker.organisation_id, source_id).await?;
            }
        }
        Report::Failed { reason } => {
            end(&mut tx, claim_id, "failed", None, Some(reason)).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Keeps a part of the claimed job's work. Returns whether the job is
/// nearer its end for good, so its fruitless claims are counted anew.
async fn take_part(db: &mut PgConnection, work: Work, part: Part) -> Result<bool, ReportError> {
    let progress = match part {
        Part::Said {
            from_ms,
            to_ms,
            language,
            words,
        } => {
            let kept = match work {
                Work::Transcribe { source_id, .. } => {
                    transcripts::keep_stretch(db, source_id, from_ms, to_ms, language, &words)
                        .await?
                }
                Work::ReadClip { clip_id, .. } => {
                    readings::keep_stretch(db, clip_id, from_ms, to_ms, language, &words).await?
                }
                _ => return Err(ReportError::NotThisJob),
            };
            if !kept {
                return Err(ReportError::InvalidPart);
            }
            true
        }
        Part::Still { still, jpeg_base64 } => {
            let Work::Stills { source_id, .. } = work else {
                return Err(ReportError::NotThisJob);
            };
            if !stills::keep(db, source_id, still, &jpeg_base64).await? {
                return Err(ReportError::InvalidPart);
            }
            true
        }
        Part::Frame { at_ms, jpeg_base64 } => {
            let (kept, progress) = match work {
                Work::ReadClip { clip_id, .. } => {
                    let kept = readings::keep_frame(db, clip_id, at_ms, &jpeg_base64).await?;
                    (kept, false)
                }
                Work::Look { source_id, .. } => {
                    let kept = looks::keep_frame(db, source_id, at_ms, &jpeg_base64).await?;
                    (kept, true)
                }
                _ => return Err(ReportError::NotThisJob),
            };
            if !kept {
                return Err(ReportError::InvalidPart);
            }
            progress
        }
        Part::Spoken {
            sound_base64,
            lines,
            words,
        } => {
            let Work::Speak {
                narration_id,
                language,
                lines: script,
                ..
            } = work
            else {
                return Err(ReportError::NotThisJob);
            };
            let told = (lines.as_slice(), words.as_slice());
            if !guides::keep(db, narration_id, &language, &script, &sound_base64, told).await? {
                return Err(ReportError::InvalidPart);
            }
            true
        }
    };
    Ok(progress)
}

/// The render the claimed job is about. The job stays locked as long as the
/// transaction `db` is in lasts.
pub(super) async fn rendering(
    db: &mut PgConnection,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Uuid, ReportError> {
    match held(db, worker, claim_id).await? {
        Work::Render { render_id, .. }
        | Work::Narrate { render_id, .. }
        | Work::RenderStory { render_id, .. } => Ok(render_id),
        _ => Err(ReportError::NotThisJob),
    }
}

/// The take the claimed job lays over a video.
pub(super) async fn narrating(
    db: &mut PgConnection,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Uuid, ReportError> {
    match held(db, worker, claim_id).await? {
        Work::Narrate { take_id, .. } => Ok(take_id),
        _ => Err(ReportError::NotThisJob),
    }
}

/// The preview the claimed job is about, as [`rendering`] tells a render.
pub(super) async fn previewing(
    db: &mut PgConnection,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Uuid, ReportError> {
    match held(db, worker, claim_id).await? {
        Work::Preview { preview_id, .. } => Ok(preview_id),
        _ => Err(ReportError::NotThisJob),
    }
}

/// The clip the claimed job is to go through.
pub(super) async fn reading(
    db: &mut PgConnection,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Uuid, ReportError> {
    match held(db, worker, claim_id).await? {
        Work::ReadClip { clip_id, .. } => Ok(clip_id),
        _ => Err(ReportError::NotThisJob),
    }
}

/// The work of the job the worker holds, which stays locked.
async fn held(
    db: &mut PgConnection,
    worker: CurrentWorker,
    claim_id: Uuid,
) -> Result<Work, ReportError> {
    let work = sqlx::query_scalar!(
        r#"select work as "work: Json<Work>" from worker_jobs
           where claim_id = $1 and claimed_by = $2 for update"#,
        claim_id,
        worker.id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ReportError::ClaimLost)?;
    Ok(work.0)
}

async fn heard(
    db: &mut PgConnection,
    claim_id: Uuid,
    with_progress: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update worker_jobs
         set heard_at = now(), fruitless_claims = case when $2 then 0 else fruitless_claims end
         where claim_id = $1",
        claim_id,
        with_progress
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn end(
    db: &mut PgConnection,
    claim_id: Uuid,
    status: &str,
    outcome: Option<Outcome>,
    failure: Option<String>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update worker_jobs
         set status = $2, outcome = $3, failure = $4, ended_at = now(), claim_id = null,
             claimed_by = null, heard_at = null
         where claim_id = $1",
        claim_id,
        status,
        outcome.map(Json) as _,
        failure
    )
    .execute(db)
    .await?;
    Ok(())
}
