//! Connecting an organisation's account at another service (a Gmail
//! mailbox, a Twitch account, Google Ads accounts, a Discord server): what is
//! kept while the member is at the service's consent screen.

use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

use crate::db::violates;

/// A service whose accounts an organisation connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Gmail,
    Twitch,
    GoogleAds,
    Discord,
}

impl Service {
    fn as_str(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Twitch => "twitch",
            Self::GoogleAds => "google_ads",
            Self::Discord => "discord",
        }
    }
}

/// Where to send a member's browser to grant access to an account.
#[derive(Debug, Clone)]
pub struct ConnectionStart {
    pub redirect_url: Url,
    /// Comes back with the browser, naming the connection.
    pub csrf_state: String,
    /// What the service needs to finish the connection, kept on the server.
    pub secret: String,
}

#[derive(Debug, thiserror::Error)]
#[error("connecting the account failed: {0}")]
pub struct ConnectionError(pub String);

/// How long a member has at the service's consent screen.
const PENDING_CONNECTION_LIFETIME: Duration = Duration::minutes(10);

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The organisation has no such contact.
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Keeps a connection a member started until the service sends them back.
/// A connection to Discord is for one contact, `party_id`; the others are
/// for the whole organisation.
pub async fn save_pending(
    db: &PgPool,
    service: Service,
    organisation_id: Uuid,
    party_id: Option<Uuid>,
    user_id: Uuid,
    start: &ConnectionStart,
) -> Result<(), StartError> {
    sqlx::query!(
        "insert into pending_connections
             (csrf_state, service, organisation_id, user_id, secret, expires_at, party_id)
         values ($1, $2, $3, $4, $5, $6, $7)",
        start.csrf_state,
        service.as_str(),
        organisation_id,
        user_id,
        start.secret,
        OffsetDateTime::now_utc() + PENDING_CONNECTION_LIFETIME,
        party_id
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::ForeignKeyViolation) {
            StartError::NotFound
        } else {
            StartError::Database(error)
        }
    })?;
    Ok(())
}

/// A connection a member started, as the service sends them back.
#[derive(Debug)]
pub struct PendingConnection {
    pub organisation_id: Uuid,
    /// The contact a connection to Discord is for.
    pub party_id: Option<Uuid>,
    pub secret: String,
}

/// Removes the pending connection to `service` for `csrf_state` that
/// `user_id` started and returns it, if it has not expired. Each can be
/// used once.
pub async fn take_pending(
    db: &PgPool,
    service: Service,
    csrf_state: &str,
    user_id: Uuid,
) -> Result<Option<PendingConnection>, sqlx::Error> {
    sqlx::query_as!(
        PendingConnection,
        "delete from pending_connections
         where csrf_state = $1 and service = $2 and user_id = $3 and expires_at > now()
         returning organisation_id, party_id, secret",
        csrf_state,
        service.as_str(),
        user_id
    )
    .fetch_optional(db)
    .await
}
