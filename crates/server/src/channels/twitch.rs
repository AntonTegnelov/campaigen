//! Twitch: the organisation's Twitch accounts, which whispers to contacts
//! are sent from. Twitch sits behind the [`TwitchProvider`] trait.

use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use super::connections::{ConnectionError, ConnectionStart};

/// The longest whisper Twitch delivers whole to someone who has not
/// whispered the account before; it cuts longer ones without saying so.
pub const MAX_WHISPER_CHARS: usize = 500;

/// A Twitch account a member granted access to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedTwitchAccount {
    /// Twitch's stable id for the account.
    pub user_id: String,
    pub login: String,
    /// The access, as the provider wants it back in
    /// [`TwitchProvider::open`]. Opaque to everything but the provider.
    pub grant: String,
}

pub type TwitchConnectionFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ConnectedTwitchAccount, ConnectionError>> + Send + 'a>>;

#[derive(Debug, thiserror::Error)]
pub enum WhisperError {
    /// The organisation has to connect the account again.
    #[error("the connection to the Twitch account was revoked")]
    Revoked,
    /// Twitch refused the whisper or could not be reached; nothing was sent.
    #[error("Twitch did not send the whisper: {0}")]
    Refused(String),
    /// The whisper was handed to Twitch, but Twitch did not confirm it, so
    /// it may have been sent.
    #[error("Twitch did not confirm the whisper, so it may have gone out: {0}")]
    Unconfirmed(String),
}

pub type WhisperFuture<'a> = Pin<Box<dyn Future<Output = Result<(), WhisperError>> + Send + 'a>>;

/// A connected Twitch account.
pub trait TwitchAccount: Send + Sync {
    /// Whispers `message` to the account with the login `to`.
    fn whisper(&self, to: String, message: String) -> WhisperFuture<'_>;
}

/// Twitch, as the organisations' accounts are reached.
pub trait TwitchProvider: Send + Sync {
    /// Starts connecting an account at Twitch's consent screen.
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError>;

    /// Finishes a connection when Twitch sends the browser back with
    /// `code`; `secret` is the one [`TwitchProvider::start_connection`] gave.
    fn finish_connection(&self, code: String, secret: String) -> TwitchConnectionFuture<'_>;

    /// The account with `user_id`, reached with the grant its connection
    /// gave.
    fn open(&self, user_id: &str, grant: &str) -> Box<dyn TwitchAccount>;
}

/// Twitch on a server run without a Twitch application configured.
pub struct NoTwitchProvider;

struct UnconfiguredAccount;

const NOT_CONFIGURED: &str = "no Twitch application is configured on this server";

impl TwitchProvider for NoTwitchProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Err(ConnectionError(NOT_CONFIGURED.to_owned()))
    }

    fn finish_connection(&self, _code: String, _secret: String) -> TwitchConnectionFuture<'_> {
        Box::pin(async { Err(ConnectionError(NOT_CONFIGURED.to_owned())) })
    }

    fn open(&self, _user_id: &str, _grant: &str) -> Box<dyn TwitchAccount> {
        Box::new(UnconfiguredAccount)
    }
}

impl TwitchAccount for UnconfiguredAccount {
    fn whisper(&self, _to: String, _message: String) -> WhisperFuture<'_> {
        Box::pin(async { Err(WhisperError::Refused(NOT_CONFIGURED.to_owned())) })
    }
}

/// A Twitch account connected to the organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TwitchAccountSummary {
    pub id: Uuid,
    pub login: String,
    /// Twitch no longer accepts the account's access; a member has to
    /// connect it again.
    pub needs_reconnect: bool,
}

/// The organisation's Twitch accounts, by login.
pub async fn accounts(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<TwitchAccountSummary>, sqlx::Error> {
    sqlx::query_as!(
        TwitchAccountSummary,
        "select id, login, needs_reconnect from twitch_accounts where organisation_id = $1
         order by login",
        organisation_id
    )
    .fetch_all(db)
    .await
}

/// Connects the account to the organisation and returns its id.
/// Connecting an account the organisation has already replaces its access
/// and login.
pub async fn connect_account(
    db: &PgPool,
    organisation_id: Uuid,
    account: &ConnectedTwitchAccount,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar!(
        "insert into twitch_accounts (organisation_id, user_id, login, access_grant)
         values ($1, $2, $3, $4)
         on conflict (organisation_id, user_id)
         do update set login = excluded.login, access_grant = excluded.access_grant,
                       needs_reconnect = false
         returning id",
        organisation_id,
        account.user_id,
        account.login,
        account.grant
    )
    .fetch_one(db)
    .await
}
