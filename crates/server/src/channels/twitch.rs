//! Twitch: the organisation's Twitch accounts, which whispers to contacts
//! are sent from. Twitch sits behind the [`TwitchProvider`] trait.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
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

/// A whisper a connected account received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedWhisper {
    /// Twitch's id for the whisper.
    pub whisper_id: String,
    pub from_user_id: String,
    pub from_login: String,
    pub body: String,
    pub sent_at: OffsetDateTime,
}

/// Why an account stopped listening for whispers.
#[derive(Debug, thiserror::Error)]
pub enum ListenError {
    /// The organisation has to connect the account again.
    #[error("the connection to the Twitch account was revoked")]
    Revoked,
    /// The connection to Twitch ended; listening again may work.
    #[error("the connection to Twitch was lost: {0}")]
    Lost(String),
}

/// Listening runs until it ends, with the reason.
pub type ListenFuture<'a> = Pin<Box<dyn Future<Output = ListenError> + Send + 'a>>;

/// A connected Twitch account.
pub trait TwitchAccount: Send + Sync {
    /// Whispers `message` to the account with the login `to`.
    fn whisper(&self, to: String, message: String) -> WhisperFuture<'_>;

    /// Hands every whisper the account receives to `received`, until the
    /// connection to Twitch ends.
    fn listen(&self, received: mpsc::Sender<ReceivedWhisper>) -> ListenFuture<'_>;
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

    fn listen(&self, _received: mpsc::Sender<ReceivedWhisper>) -> ListenFuture<'_> {
        Box::pin(async { ListenError::Lost(NOT_CONFIGURED.to_owned()) })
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

/// A connected account, as listening for its whispers needs it.
#[derive(Debug, Clone)]
pub struct ListenedAccount {
    pub id: Uuid,
    pub organisation_id: Uuid,
    pub user_id: String,
    pub grant: String,
}

/// Every account of every organisation that Twitch still accepts.
pub async fn listened_accounts(db: &PgPool) -> Result<Vec<ListenedAccount>, sqlx::Error> {
    sqlx::query_as!(
        ListenedAccount,
        "select id, organisation_id, user_id, access_grant as grant from twitch_accounts
         where not needs_reconnect order by id"
    )
    .fetch_all(db)
    .await
}

/// Keeps a whisper the account received, once however often it arrives.
pub async fn keep_received(
    db: &PgPool,
    account: &ListenedAccount,
    whisper: &ReceivedWhisper,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into received_whispers
             (organisation_id, twitch_account_id, whisper_id, from_user_id, from_login, body,
              sent_at)
         values ($1, $2, $3, $4, lower($5), $6, $7)
         on conflict (twitch_account_id, whisper_id) do nothing",
        account.organisation_id,
        account.id,
        whisper.whisper_id,
        whisper.from_user_id,
        whisper.from_login,
        whisper.body,
        whisper.sent_at
    )
    .execute(db)
    .await?;
    Ok(())
}

/// How many received whispers wait to be kept before Twitch's side waits.
const RECEIVED_BUFFER: usize = 32;

/// Keeps the whispers `account` receives until its connection to Twitch
/// ends, and returns why it ended. An account Twitch no longer accepts is
/// marked as needing to be connected again.
pub async fn receive_whispers(
    db: &PgPool,
    provider: &dyn TwitchProvider,
    account: &ListenedAccount,
) -> Result<ListenError, sqlx::Error> {
    let opened = provider.open(&account.user_id, &account.grant);
    let (sender, mut received) = mpsc::channel(RECEIVED_BUFFER);
    let listening = opened.listen(sender);
    tokio::pin!(listening);
    let ended = loop {
        tokio::select! {
            Some(whisper) = received.recv() => keep_received(db, account, &whisper).await?,
            ended = &mut listening => break ended,
        }
    };
    // Whispers handed over just before the connection ended.
    while let Ok(whisper) = received.try_recv() {
        keep_received(db, account, &whisper).await?;
    }
    if matches!(ended, ListenError::Revoked) {
        // Only while the account still holds the grant listened with: an
        // account connected again since has a grant Twitch accepts.
        sqlx::query!(
            "update twitch_accounts set needs_reconnect = true
             where id = $1 and access_grant = $2",
            account.id,
            account.grant
        )
        .execute(db)
        .await?;
    }
    Ok(ended)
}

/// Listens for the whispers of every account Twitch accepts, for as long
/// as the server runs. Every `period` it starts listening on each account
/// that is not listened to: one connected since, or one whose connection
/// ended.
pub async fn keep_whispers_received(
    db: PgPool,
    provider: Arc<dyn TwitchProvider>,
    period: Duration,
) {
    let mut listening: HashMap<Uuid, JoinHandle<()>> = HashMap::new();
    loop {
        listening.retain(|_, task| !task.is_finished());
        match listened_accounts(&db).await {
            Ok(accounts) => {
                for account in accounts {
                    if listening.contains_key(&account.id) {
                        continue;
                    }
                    let db = db.clone();
                    let provider = Arc::clone(&provider);
                    let id = account.id;
                    let task = tokio::spawn(async move {
                        match receive_whispers(&db, provider.as_ref(), &account).await {
                            Ok(ended) => {
                                tracing::warn!(account = %account.id, error = %ended, "stopped listening for whispers");
                            }
                            Err(error) => {
                                tracing::error!(account = %account.id, %error, "a received whisper could not be kept");
                            }
                        }
                    });
                    listening.insert(id, task);
                }
            }
            Err(error) => {
                tracing::error!(%error, "the Twitch accounts to listen on could not be listed");
            }
        }
        tokio::time::sleep(period).await;
    }
}
