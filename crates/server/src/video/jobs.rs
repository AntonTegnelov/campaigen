//! The jobs video workers do. A worker claims one at a time and reports on
//! it by its claim. A job whose worker has gone silent is claimed again,
//! and fails after [`MAX_FRUITLESS_CLAIMS`] in a row that came to nothing.

use campaigen_worker_api::{ClaimedJob, Report, SILENCE_LIMIT, Work};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::workers::CurrentWorker;

/// How many claims in a row may come to nothing before the job fails.
pub const MAX_FRUITLESS_CLAIMS: i32 = 3;

/// The worker does not hold the claim it reported on.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("the worker does not hold this claim")]
    ClaimLost,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Leaves a job for one worker.
pub(super) async fn ask_worker(
    db: &mut PgConnection,
    organisation_id: Uuid,
    worker_id: Uuid,
    work: &Work,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into worker_jobs (organisation_id, for_worker_id, work) values ($1, $2, $3)",
        organisation_id,
        worker_id,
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

/// Gives the worker the oldest job it can do: one that waits, one whose
/// worker has been silent for [`SILENCE_LIMIT`], or one this worker held
/// itself, since a worker that asks has stopped working on it.
pub async fn claim(db: &PgPool, worker: CurrentWorker) -> Result<Option<ClaimedJob>, sqlx::Error> {
    let silent_since = OffsetDateTime::now_utc() - SILENCE_LIMIT;
    let mut tx = db.begin().await?;
    sqlx::query!(
        "update worker_jobs
         set status = 'failed', ended_at = now(), claim_id = null, claimed_by = null,
             heard_at = null, failure = 'The worker stopped before it was done, several times.'
         where organisation_id = $1 and status = 'claimed' and fruitless_claims >= $4
           and (heard_at < $3 or claimed_by = $2)",
        worker.organisation_id,
        worker.id,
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
                         and (for_worker_id is null or for_worker_id = $2)
                         and (status = 'waiting'
                              or status = 'claimed' and (heard_at < $3 or claimed_by = $2))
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
    tx.commit().await?;
    Ok(claimed.map(|job| ClaimedJob {
        claim_id: job.claim_id,
        work: job.work.0,
    }))
}

/// Takes in what the worker says about the job it holds.
pub async fn report(
    db: &PgPool,
    worker: CurrentWorker,
    claim_id: Uuid,
    report: Report,
) -> Result<(), ReportError> {
    let (status, outcome, failure) = match report {
        Report::Working => {
            let heard = sqlx::query!(
                "update worker_jobs set heard_at = now() where claim_id = $1 and claimed_by = $2",
                claim_id,
                worker.id
            )
            .execute(db)
            .await?;
            return held(heard.rows_affected());
        }
        Report::Done { outcome } => ("done", Some(Json(outcome)), None),
        Report::Failed { reason } => ("failed", None, Some(reason)),
    };
    let ended = sqlx::query!(
        "update worker_jobs
         set status = $3, outcome = $4, failure = $5, ended_at = now(), claim_id = null,
             claimed_by = null, heard_at = null
         where claim_id = $1 and claimed_by = $2",
        claim_id,
        worker.id,
        status,
        outcome as _,
        failure
    )
    .execute(db)
    .await?;
    held(ended.rows_affected())
}

fn held(rows: u64) -> Result<(), ReportError> {
    if rows == 0 {
        Err(ReportError::ClaimLost)
    } else {
        Ok(())
    }
}
