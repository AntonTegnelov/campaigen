//! Mail: mailboxes the organisation connects, and the mail synchronised
//! from them. A mail provider sits behind the [`Mailbox`] trait.

use std::future::Future;
use std::pin::Pin;

use sqlx::PgPool;
use time::OffsetDateTime;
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
    #[error("the mail provider failed: {0}")]
    Provider(String),
}

pub type MailboxFuture<'a> =
    Pin<Box<dyn Future<Output = Result<MailPage, MailboxError>> + Send + 'a>>;

/// A mailbox at a mail provider.
pub trait Mailbox: Send + Sync {
    /// The mail that arrived after `cursor`, or from the start of the
    /// mailbox when `cursor` is `None`.
    fn fetch(&self, cursor: Option<String>) -> MailboxFuture<'_>;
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

/// Connects a mailbox at `address` to the organisation and returns its id.
pub async fn add_mailbox(
    db: &PgPool,
    organisation_id: Uuid,
    address: &Email,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar!(
        "insert into mailboxes (organisation_id, address) values ($1, $2) returning id",
        organisation_id,
        address.as_str()
    )
    .fetch_one(db)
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
        let page = mailbox.fetch(state.sync_cursor).await?;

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
