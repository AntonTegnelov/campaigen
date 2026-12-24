//! The organisation's video workers and their tokens.

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use campaigen_worker_api::{Outcome, Work};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::jobs;
use crate::app::AppState;
use crate::auth::session::{hash_token, random_token};
use crate::error::AppError;
use crate::text::Name;

/// The worker behind a request, by the bearer token it carries.
#[derive(Debug, Clone, Copy)]
pub struct CurrentWorker {
    pub id: Uuid,
    pub organisation_id: Uuid,
}

impl FromRequestParts<AppState> for CurrentWorker {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or(AppError::Unauthenticated)?;
        sqlx::query_as!(
            Self,
            "update workers set last_seen_at = now() where token_hash = $1
             returning id, organisation_id",
            hash_token(token)
        )
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthenticated)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct WorkerSummary {
    pub id: Uuid,
    pub name: String,
    /// When it last asked for a job or reported on one.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub last_seen_at: Option<OffsetDateTime>,
    /// The latest look at the programs on its machine, if one was asked
    /// for.
    pub check: Option<ToolCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
#[ts(export)]
pub enum ToolCheck {
    /// The worker has not done it yet.
    Waiting,
    Done {
        tools: Vec<ToolOnMachine>,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ToolOnMachine {
    pub name: String,
    /// What it says about itself; null when it does not run there.
    pub version: Option<String>,
    /// Whether only some work takes it.
    pub optional: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct WorkerInput {
    #[ts(as = "String")]
    pub name: Name,
}

/// A worker just added, with the token it signs in with. The token is shown
/// this once; the server keeps only its hash.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AddedWorker {
    pub token: String,
    pub workers: Vec<WorkerSummary>,
}

#[derive(Debug, thiserror::Error)]
pub enum WorkersError {
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The organisation's workers, by name.
///
/// # Errors
///
/// Fails when the database does.
///
/// # Panics
///
/// Never: check constraints keep a job's columns consistent.
pub async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<WorkerSummary>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select w.id, w.name, w.last_seen_at, j.status as "status?",
                  j.outcome as "outcome?: Json<Outcome>", j.failure as "failure?"
           from workers w
           left join lateral (select status, outcome, failure from worker_jobs
                              where for_worker_id = w.id and work->>'kind' = 'check_tools'
                              order by created_at desc limit 1) j on true
           where w.organisation_id = $1
           order by w.name, w.created_at"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| WorkerSummary {
            id: row.id,
            name: row.name,
            last_seen_at: row.last_seen_at,
            check: row.status.map(|status| match status.as_str() {
                "done" => {
                    let Json(Outcome::Tools { tools }) =
                        row.outcome.expect("a job that is done has an outcome")
                    else {
                        unreachable!("a check is done only with the tools it found")
                    };
                    ToolCheck::Done {
                        tools: tools
                            .into_iter()
                            .map(|tool| ToolOnMachine {
                                name: tool.name,
                                version: tool.version,
                                optional: tool.optional,
                            })
                            .collect(),
                    }
                }
                "failed" => ToolCheck::Failed {
                    reason: row.failure.expect("a job that failed says why"),
                },
                _ => ToolCheck::Waiting,
            }),
        })
        .collect())
}

/// Adds a worker on behalf of the member `user_id`, asks it to check its
/// machine, and returns the token it signs in with.
pub async fn add(
    db: &PgPool,
    organisation_id: Uuid,
    user_id: Uuid,
    name: &Name,
) -> Result<String, sqlx::Error> {
    let token = random_token();
    let mut tx = db.begin().await?;
    let worker_id = sqlx::query_scalar!(
        "insert into workers (organisation_id, name, token_hash, created_by)
         values ($1, $2, $3, $4) returning id",
        organisation_id,
        name.as_str(),
        hash_token(&token),
        user_id
    )
    .fetch_one(&mut *tx)
    .await?;
    jobs::ask_worker(&mut tx, organisation_id, worker_id, None, &Work::CheckTools).await?;
    tx.commit().await?;
    Ok(token)
}

/// Keeps the worker from claiming a job or being removed until the
/// transaction ends.
async fn lock(
    db: &mut PgConnection,
    organisation_id: Uuid,
    worker_id: Uuid,
) -> Result<(), WorkersError> {
    sqlx::query!(
        "select id from workers where organisation_id = $1 and id = $2 for update",
        organisation_id,
        worker_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(WorkersError::NotFound)?;
    Ok(())
}

/// Asks the worker to check its machine again, unless it is asked already.
pub async fn check(
    db: &PgPool,
    organisation_id: Uuid,
    worker_id: Uuid,
) -> Result<(), WorkersError> {
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, worker_id).await?;
    let asked = sqlx::query_scalar!(
        r#"select exists (select 1 from worker_jobs
                          where for_worker_id = $1 and work->>'kind' = 'check_tools'
                            and status in ('waiting', 'claimed')) as "asked!""#,
        worker_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !asked {
        jobs::ask_worker(&mut tx, organisation_id, worker_id, None, &Work::CheckTools).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Removes a worker, whose token stops working at once. A job any worker
/// can do goes back to waiting; jobs only this one could do go with it.
pub async fn remove(
    db: &PgPool,
    organisation_id: Uuid,
    worker_id: Uuid,
) -> Result<(), WorkersError> {
    let mut tx = db.begin().await?;
    lock(&mut tx, organisation_id, worker_id).await?;
    jobs::release(&mut tx, worker_id).await?;
    sqlx::query!("delete from workers where id = $1", worker_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
