//! Mail: mailboxes the organisation connects, and the mail synchronised
//! from them. A mail provider sits behind the [`Mailbox`] trait.

use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ts_rs::TS;
use url::Url;
use uuid::Uuid;

use super::Direction;
use crate::accounts::Email;

/// One mail as the provider hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMail {
    /// The provider's id for the mail, stable across fetches.
    pub provider_id: String,
    pub from: String,
    /// Every recipient: to, cc and bcc.
    pub to: Vec<String>,
    pub subject: String,
    /// The mail as plain text.
    pub body: String,
    pub sent_at: OffsetDateTime,
}

/// Mail that arrived after a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailPage {
    pub mail: Vec<FetchedMail>,
    /// Where the next fetch continues.
    pub next_cursor: String,
    /// Whether more mail waits after `next_cursor` already.
    pub more: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum MailboxError {
    /// The organisation has to connect the mailbox again.
    #[error("the connection to the mailbox was revoked")]
    Revoked,
    /// The provider refused the request or could not be reached; nothing
    /// was sent.
    #[error("the mail provider failed: {0}")]
    Provider(String),
    /// A send was handed to the provider, but it did not confirm it, so the
    /// mail may have been sent.
    #[error("the mail provider did not confirm the send, so it may have gone out: {0}")]
    Unconfirmed(String),
}

pub type MailboxFuture<'a> =
    Pin<Box<dyn Future<Output = Result<MailPage, MailboxError>> + Send + 'a>>;

/// A mail to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingMail {
    pub to: String,
    pub subject: String,
    /// Plain text.
    pub body: String,
}

/// Resolves to the provider's id for the sent mail.
pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<String, MailboxError>> + Send + 'a>>;

/// A mailbox at a mail provider.
pub trait Mailbox: Send + Sync {
    /// The mail that arrived after `cursor`, or from the start of the
    /// mailbox when `cursor` is `None`.
    fn fetch(&self, cursor: Option<String>) -> MailboxFuture<'_>;

    /// Sends a mail from this mailbox.
    fn send(&self, mail: OutgoingMail) -> SendFuture<'_>;
}

/// Where to send a member's browser to grant access to a mailbox.
#[derive(Debug, Clone)]
pub struct ConnectionStart {
    pub redirect_url: Url,
    /// Comes back with the browser, naming the connection.
    pub csrf_state: String,
    /// What the provider needs to finish the connection, kept on the server.
    pub secret: String,
}

/// A mailbox a member granted access to.
#[derive(Debug, Clone)]
pub struct ConnectedMailbox {
    pub address: Email,
    /// The access, as the provider wants it back in [`MailProvider::open`].
    /// Opaque to everything but the provider.
    pub grant: String,
}

#[derive(Debug, thiserror::Error)]
#[error("connecting the mailbox failed: {0}")]
pub struct ConnectionError(pub String);

pub type ConnectionFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ConnectedMailbox, ConnectionError>> + Send + 'a>>;

/// The mail provider the organisations' mailboxes are at.
pub trait MailProvider: Send + Sync {
    /// Starts connecting a mailbox at the provider's consent screen.
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError>;

    /// Finishes a connection when the provider sends the browser back with
    /// `code`; `secret` is the one [`MailProvider::start_connection`] gave.
    fn finish_connection(&self, code: String, secret: String) -> ConnectionFuture<'_>;

    /// The mailbox at `address`, reached with the grant its connection gave.
    fn open(&self, address: &str, grant: &str) -> Box<dyn Mailbox>;
}

/// The provider of a server run without a mail provider configured: every
/// mailbox fails, saying so.
pub struct NoMailProvider;

struct UnconfiguredMailbox;

const NOT_CONFIGURED: &str = "no mail provider is configured on this server";

impl MailProvider for NoMailProvider {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Err(ConnectionError(NOT_CONFIGURED.to_owned()))
    }

    fn finish_connection(&self, _code: String, _secret: String) -> ConnectionFuture<'_> {
        Box::pin(async { Err(ConnectionError(NOT_CONFIGURED.to_owned())) })
    }

    fn open(&self, _address: &str, _grant: &str) -> Box<dyn Mailbox> {
        Box::new(UnconfiguredMailbox)
    }
}

impl Mailbox for UnconfiguredMailbox {
    fn fetch(&self, _cursor: Option<String>) -> MailboxFuture<'_> {
        Box::pin(async { Err(MailboxError::Provider(NOT_CONFIGURED.to_owned())) })
    }

    fn send(&self, _mail: OutgoingMail) -> SendFuture<'_> {
        Box::pin(async { Err(MailboxError::Provider(NOT_CONFIGURED.to_owned())) })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Mailbox(#[from] MailboxError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The most pages one sync fetches, so a provider that always reports more
/// mail cannot keep a sync running; the next sync continues from there.
const MAX_PAGES_PER_SYNC: usize = 100;

/// A mailbox connected to the organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct MailboxSummary {
    pub id: Uuid,
    pub address: String,
    /// The provider no longer accepts the mailbox's access; a member has to
    /// connect it again.
    pub needs_reconnect: bool,
}

/// The organisation's mailboxes, by address.
pub async fn mailboxes(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<MailboxSummary>, sqlx::Error> {
    sqlx::query_as!(
        MailboxSummary,
        "select id, address, needs_reconnect from mailboxes where organisation_id = $1
         order by address",
        organisation_id
    )
    .fetch_all(db)
    .await
}

/// Connects the mailbox to the organisation and returns its id. Connecting
/// a mailbox the organisation has already replaces its access and keeps its
/// mail and sync position.
pub async fn connect_mailbox(
    db: &PgPool,
    organisation_id: Uuid,
    mailbox: &ConnectedMailbox,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar!(
        "insert into mailboxes (organisation_id, address, access_grant) values ($1, $2, $3)
         on conflict (organisation_id, address)
         do update set access_grant = excluded.access_grant, needs_reconnect = false
         returning id",
        organisation_id,
        mailbox.address.as_str(),
        mailbox.grant
    )
    .fetch_one(db)
    .await
}

/// Records that the provider no longer accepts the mailbox's access.
pub async fn mark_needs_reconnect(
    db: &PgPool,
    organisation_id: Uuid,
    mailbox_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update mailboxes set needs_reconnect = true where organisation_id = $1 and id = $2",
        organisation_id,
        mailbox_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// How long a member has at the provider's consent screen.
const PENDING_CONNECTION_LIFETIME: Duration = Duration::minutes(10);

/// Keeps a connection a member started until the provider sends them back.
pub async fn save_pending_connection(
    db: &PgPool,
    organisation_id: Uuid,
    user_id: Uuid,
    start: &ConnectionStart,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into pending_mail_connections
             (csrf_state, organisation_id, user_id, secret, expires_at)
         values ($1, $2, $3, $4, $5)",
        start.csrf_state,
        organisation_id,
        user_id,
        start.secret,
        OffsetDateTime::now_utc() + PENDING_CONNECTION_LIFETIME
    )
    .execute(db)
    .await?;
    Ok(())
}

/// A connection a member started, as the provider sends them back.
#[derive(Debug)]
pub struct PendingConnection {
    pub organisation_id: Uuid,
    pub secret: String,
}

/// Removes the pending connection for `csrf_state` that `user_id` started
/// and returns it, if it has not expired. Each can be used once.
pub async fn take_pending_connection(
    db: &PgPool,
    csrf_state: &str,
    user_id: Uuid,
) -> Result<Option<PendingConnection>, sqlx::Error> {
    sqlx::query_as!(
        PendingConnection,
        "delete from pending_mail_connections
         where csrf_state = $1 and user_id = $2 and expires_at > now()
         returning organisation_id, secret",
        csrf_state,
        user_id
    )
    .fetch_optional(db)
    .await
}

/// Fetches the mail that arrived since the last sync and keeps it, and
/// returns how many mails were new. Each page is kept together with the
/// cursor after it, so a sync that fails midway resumes after the last
/// page it kept, and a mail fetched twice is kept once.
pub async fn sync(
    db: &PgPool,
    organisation_id: Uuid,
    mailbox_id: Uuid,
    mailbox: &dyn Mailbox,
) -> Result<usize, SyncError> {
    let mut added = 0;
    for _ in 0..MAX_PAGES_PER_SYNC {
        let state = sqlx::query!(
            "select address, sync_cursor from mailboxes where organisation_id = $1 and id = $2",
            organisation_id,
            mailbox_id
        )
        .fetch_optional(db)
        .await?
        .ok_or(SyncError::NotFound)?;
        let page = match mailbox.fetch(state.sync_cursor).await {
            Ok(page) => page,
            Err(MailboxError::Revoked) => {
                mark_needs_reconnect(db, organisation_id, mailbox_id).await?;
                return Err(MailboxError::Revoked.into());
            }
            Err(error) => return Err(error.into()),
        };

        let mut tx = db.begin().await?;
        for fetched in &page.mail {
            let kept = keep(
                &mut tx,
                organisation_id,
                mailbox_id,
                &state.address,
                fetched,
            )
            .await?;
            added += usize::from(kept);
        }
        sqlx::query!(
            "update mailboxes set sync_cursor = $3 where organisation_id = $1 and id = $2",
            organisation_id,
            mailbox_id,
            page.next_cursor
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        if !page.more {
            break;
        }
    }
    Ok(added)
}

/// What one round over every connected mailbox did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncRound {
    /// Mailboxes synced without an error.
    pub synced: usize,
    /// Mailboxes whose sync failed; each failure is logged.
    pub failed: usize,
    /// New mail kept, over all mailboxes.
    pub new_mail: usize,
}

/// Syncs every connected mailbox of every organisation once, one after
/// another. A mailbox that needs to be connected again is skipped, and one
/// that fails does not stop the others.
pub async fn sync_connected_mailboxes(
    db: &PgPool,
    provider: &dyn MailProvider,
) -> Result<SyncRound, sqlx::Error> {
    let connected = sqlx::query!(
        "select organisation_id, id, address, access_grant from mailboxes
         where not needs_reconnect order by organisation_id, address"
    )
    .fetch_all(db)
    .await?;
    let mut round = SyncRound::default();
    for mailbox in connected {
        let opened = provider.open(&mailbox.address, &mailbox.access_grant);
        match sync(db, mailbox.organisation_id, mailbox.id, opened.as_ref()).await {
            Ok(new_mail) => {
                round.synced += 1;
                round.new_mail += new_mail;
            }
            Err(error) => {
                round.failed += 1;
                tracing::warn!(
                    organisation_id = %mailbox.organisation_id,
                    mailbox_id = %mailbox.id,
                    %error,
                    "mailbox sync failed"
                );
            }
        }
    }
    Ok(round)
}

/// Syncs every connected mailbox now and then every `period` after the
/// previous round ended, for as long as the server runs.
pub async fn keep_mailboxes_synced(
    db: PgPool,
    provider: std::sync::Arc<dyn MailProvider>,
    period: std::time::Duration,
) {
    loop {
        match sync_connected_mailboxes(&db, provider.as_ref()).await {
            Ok(round) => tracing::info!(
                synced = round.synced,
                failed = round.failed,
                new_mail = round.new_mail,
                "mail sync round done"
            ),
            Err(error) => tracing::error!(%error, "mail sync round could not list the mailboxes"),
        }
        tokio::time::sleep(period).await;
    }
}

/// Keeps one fetched mail unless the mailbox has it already; returns
/// whether it was new.
async fn keep(
    tx: &mut sqlx::PgConnection,
    organisation_id: Uuid,
    mailbox_id: Uuid,
    own_address: &str,
    fetched: &FetchedMail,
) -> Result<bool, sqlx::Error> {
    let from = fetched.from.trim().to_lowercase();
    let direction = if from == own_address {
        Direction::Outbound
    } else {
        Direction::Inbound
    };
    let mut participants: Vec<String> = std::iter::once(from)
        .chain(
            fetched
                .to
                .iter()
                .map(|address| address.trim().to_lowercase()),
        )
        .filter(|address| address != own_address)
        .collect();
    participants.sort();
    participants.dedup();
    let inserted = sqlx::query!(
        "insert into mail (organisation_id, mailbox_id, provider_id, direction, participants,
                           subject, body, sent_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         on conflict (mailbox_id, provider_id) do nothing",
        organisation_id,
        mailbox_id,
        fetched.provider_id,
        direction.as_str(),
        &participants,
        without_nul(&fetched.subject),
        without_nul(&fetched.body),
        fetched.sent_at
    )
    .execute(tx)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

/// Postgres cannot store NUL in text, and a mail may contain one.
fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}

/// Records a mail the mailbox has just sent, so it joins the conversation
/// before the next sync fetches it; that sync then keeps it once. Returns
/// the mail's id.
pub(super) async fn record_sent(
    tx: &mut sqlx::PgConnection,
    organisation_id: Uuid,
    mailbox_id: Uuid,
    provider_id: &str,
    to: &str,
    subject: &str,
    body: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar!(
        "insert into mail (organisation_id, mailbox_id, provider_id, direction, participants,
                           subject, body, sent_at)
         values ($1, $2, $3, 'outbound', array[$4], $5, $6, now())
         on conflict (mailbox_id, provider_id) do update set provider_id = excluded.provider_id
         returning id",
        organisation_id,
        mailbox_id,
        provider_id,
        to,
        subject,
        body
    )
    .fetch_one(tx)
    .await
}
