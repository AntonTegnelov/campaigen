use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::CookieJar;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngExt;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::app::AppState;
use crate::error::AppError;

pub const SESSION_COOKIE: &str = "campaigen_session";
pub const SESSION_LIFETIME: Duration = Duration::days(30);
pub const PENDING_SIGN_IN_LIFETIME: Duration = Duration::minutes(10);

/// The signed-in user behind a request. Extracting it fails with
/// [`AppError::Unauthenticated`] when there is no valid session.
#[derive(Debug, Clone)]
pub struct CurrentSession {
    pub token_hash: Vec<u8>,
    pub user_id: Uuid,
    /// Guaranteed by the database to be one of the user's organisations.
    pub active_organisation_id: Option<Uuid>,
}

pub(crate) fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

#[must_use]
pub fn random_token() -> String {
    let bytes: [u8; 32] = rand::rng().random();
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Starts a session for `user_id` with their first organisation (by name)
/// active, and returns the token for the session cookie.
pub async fn create(db: &PgPool, user_id: Uuid) -> Result<String, sqlx::Error> {
    let token = random_token();
    sqlx::query!(
        "insert into sessions (token_hash, user_id, active_organisation_id, expires_at)
         values ($1, $2,
                 (select m.organisation_id from memberships m
                  join organisations o on o.id = m.organisation_id
                  where m.user_id = $2 order by o.name limit 1),
                 $3)",
        hash_token(&token),
        user_id,
        OffsetDateTime::now_utc() + SESSION_LIFETIME
    )
    .execute(db)
    .await?;
    Ok(token)
}

pub async fn delete(db: &PgPool, token_hash: &[u8]) -> Result<(), sqlx::Error> {
    sqlx::query!("delete from sessions where token_hash = $1", token_hash)
        .execute(db)
        .await?;
    Ok(())
}

/// Switches the session's active organisation. Returns `false` when the user
/// is not a member of `organisation_id`.
pub async fn set_active_organisation(
    db: &PgPool,
    token_hash: &[u8],
    organisation_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "update sessions s set active_organisation_id = $2
         where s.token_hash = $1
           and exists (select 1 from memberships m
                       where m.organisation_id = $2 and m.user_id = s.user_id)",
        token_hash,
        organisation_id
    )
    .execute(db)
    .await?;
    Ok(updated.rows_affected() == 1)
}

pub async fn save_pending_sign_in(
    db: &PgPool,
    csrf_state: &str,
    secret: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into pending_sign_ins (csrf_state, secret, expires_at) values ($1, $2, $3)",
        csrf_state,
        secret,
        OffsetDateTime::now_utc() + PENDING_SIGN_IN_LIFETIME
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Removes the pending sign-in for `csrf_state` and returns its secret, if
/// it exists and has not expired. Each pending sign-in can be used once.
pub async fn take_pending_sign_in(
    db: &PgPool,
    csrf_state: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "delete from pending_sign_ins where csrf_state = $1 and expires_at > now()
         returning secret",
        csrf_state
    )
    .fetch_optional(db)
    .await
}

impl FromRequestParts<AppState> for CurrentSession {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).ok_or(AppError::Unauthenticated)?;
        let token_hash = hash_token(token.value());
        let row = sqlx::query!(
            "select user_id, active_organisation_id from sessions
             where token_hash = $1 and expires_at > now()",
            token_hash
        )
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthenticated)?;
        Ok(Self {
            token_hash,
            user_id: row.user_id,
            active_organisation_id: row.active_organisation_id,
        })
    }
}
