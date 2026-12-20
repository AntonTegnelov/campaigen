//! Mail drafts: mail written to a contact that is sent only once a member
//! approves it. The approval is enforced here, not in the client: nothing
//! else in the server sends mail.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::mail::{self, MailProvider, MailboxError, OutgoingMail};
use crate::contacts;
use crate::text::{Body, Name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DraftStatus {
    AwaitingApproval,
    /// Approved, and being handed to the mail provider or Twitch.
    Sending,
    /// The provider refused or could not be reached; see `failure`.
    Failed,
    /// The provider did not confirm the send, so the mail may have gone
    /// out; see `failure`.
    Unconfirmed,
}

impl DraftStatus {
    pub(crate) fn stored(raw: &str) -> Self {
        match raw {
            "awaiting_approval" => Self::AwaitingApproval,
            "sending" => Self::Sending,
            "failed" => Self::Failed,
            "unconfirmed" => Self::Unconfirmed,
            other => unreachable!("unsent drafts are never in status {other:?}"),
        }
    }
}

/// Who wrote a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Author {
    Member {
        email: String,
    },
    /// The daily planning run.
    PlanningAgent,
}

impl Author {
    /// The author of a draft whose creator's email is `email`; a draft
    /// without a creator was written by the planning agent.
    pub(crate) fn stored(email: Option<String>) -> Self {
        match email {
            Some(email) => Self::Member { email },
            None => Self::PlanningAgent,
        }
    }
}

/// A draft not sent yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct MailDraft {
    pub id: Uuid,
    /// The contact it is written to.
    pub party_id: Uuid,
    pub mailbox_id: Uuid,
    /// The address of the mailbox it is sent from.
    pub from: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    pub status: DraftStatus,
    /// Why the last send failed, when it did.
    pub failure: Option<String>,
    pub written_by: Author,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub written_at: OffsetDateTime,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MailDraftInput {
    pub mailbox_id: Uuid,
    /// One of the contact's email addresses.
    #[ts(as = "String")]
    pub to: Name,
    #[ts(as = "String")]
    pub subject: Name,
    #[ts(as = "String")]
    pub body: Body,
}

#[derive(Debug, thiserror::Error)]
pub enum DraftsError {
    #[error("not found")]
    NotFound,
    /// The recipient is not one of the contact's email addresses.
    #[error("not an email address of the contact")]
    NotTheContactsAddress,
    /// The draft is being sent or was sent.
    #[error("the draft is being sent or was sent")]
    AlreadySent,
    #[error(transparent)]
    Mailbox(#[from] MailboxError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The party's drafts that are not sent, oldest first.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<MailDraft>, sqlx::Error> {
    unsent(&mut *db.acquire().await?, organisation_id, Some(party_id)).await
}

/// Every draft of the organisation that is not sent, oldest first.
pub async fn of_organisation(
    db: &mut PgConnection,
    organisation_id: Uuid,
) -> Result<Vec<MailDraft>, sqlx::Error> {
    unsent(db, organisation_id, None).await
}

/// The drafts not sent, to `party_id` or to anyone.
async fn unsent(
    db: &mut PgConnection,
    organisation_id: Uuid,
    party_id: Option<Uuid>,
) -> Result<Vec<MailDraft>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select d.id, d.party_id, d.mailbox_id, b.address, d.recipient, d.subject, d.body,
                d.status, d.failure, u.email as "email?", d.created_at
         from mail_drafts d
         join mailboxes b on b.id = d.mailbox_id
         left join users u on u.id = d.created_by
         where d.organisation_id = $1 and ($2::uuid is null or d.party_id = $2)
           and d.status <> 'sent'
         order by d.created_at, d.id"#,
        organisation_id,
        party_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| MailDraft {
            id: row.id,
            party_id: row.party_id,
            mailbox_id: row.mailbox_id,
            from: row.address,
            to: row.recipient,
            subject: row.subject,
            body: row.body,
            status: DraftStatus::stored(&row.status),
            failure: row.failure,
            written_by: Author::stored(row.email),
            written_at: row.created_at,
        })
        .collect())
}

/// The lower-cased recipient, if it is one of the party's email addresses.
async fn recipient(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    input: &MailDraftInput,
) -> Result<String, DraftsError> {
    let to = input.to.as_str().to_lowercase();
    let addresses = contacts::email_addresses(db, organisation_id, party_id).await?;
    if addresses.contains(&to) {
        Ok(to)
    } else {
        Err(DraftsError::NotTheContactsAddress)
    }
}

/// Writes a draft to a party on behalf of the member `user_id`, or of the
/// planning agent when it is `None`.
pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    user_id: Option<Uuid>,
    input: &MailDraftInput,
) -> Result<(), DraftsError> {
    let to = recipient(db, organisation_id, party_id, input).await?;
    let inserted = sqlx::query!(
        "insert into mail_drafts (organisation_id, party_id, mailbox_id, recipient, subject,
                                  body, created_by)
         select $1, $2, b.id, $4, $5, $6, $7 from mailboxes b
         where b.organisation_id = $1 and b.id = $3",
        organisation_id,
        party_id,
        input.mailbox_id,
        to,
        input.subject.as_str(),
        input.body.as_str(),
        user_id
    )
    .execute(db)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(DraftsError::NotFound);
    }
    Ok(())
}

/// The party a draft is written to.
async fn party_of(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, DraftsError> {
    sqlx::query_scalar!(
        "select party_id from mail_drafts where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(DraftsError::NotFound)
}

/// Rewrites a draft that is not being sent or sent; returns its party.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &MailDraftInput,
) -> Result<Uuid, DraftsError> {
    let party_id = party_of(db, organisation_id, id).await?;
    let to = recipient(db, organisation_id, party_id, input).await?;
    let updated = sqlx::query!(
        "update mail_drafts d set mailbox_id = b.id, recipient = $4, subject = $5, body = $6
         from mailboxes b
         where d.organisation_id = $1 and d.id = $2 and b.organisation_id = $1 and b.id = $3
           and d.status in ('awaiting_approval', 'failed', 'unconfirmed')",
        organisation_id,
        id,
        input.mailbox_id,
        to,
        input.subject.as_str(),
        input.body.as_str()
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(unchanged(db, organisation_id, id, Some(input.mailbox_id)).await?);
    }
    Ok(party_id)
}

/// Deletes a draft that is not sent; returns its party. A draft can be
/// deleted while it is being sent, so one whose send was cut short is never
/// stuck; deleting it never sends anything.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, DraftsError> {
    let party_id = party_of(db, organisation_id, id).await?;
    let deleted = sqlx::query!(
        "delete from mail_drafts
         where organisation_id = $1 and id = $2 and status <> 'sent'",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(unchanged(db, organisation_id, id, None).await?);
    }
    Ok(party_id)
}

/// Why a write to an existing draft changed nothing: it, or the mailbox
/// named, is gone, or it is being sent or was sent.
async fn unchanged(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    mailbox_id: Option<Uuid>,
) -> Result<DraftsError, sqlx::Error> {
    let found = sqlx::query!(
        r#"select d.status,
                  ($3::uuid is null or exists (select 1 from mailboxes b
                                               where b.organisation_id = $1 and b.id = $3))
                      as "mailbox_exists!"
           from mail_drafts d where d.organisation_id = $1 and d.id = $2"#,
        organisation_id,
        id,
        mailbox_id
    )
    .fetch_optional(db)
    .await?;
    Ok(match found {
        Some(row) if row.mailbox_exists => DraftsError::AlreadySent,
        _ => DraftsError::NotFound,
    })
}

/// Sends a draft, approved by `user_id`, and returns its party. The
/// recipient must still be one of the party's addresses. The draft moves to
/// "sending" before the provider is called, so of two approvals at once
/// only one sends. When the provider fails, the draft is left "failed", or
/// "unconfirmed" when the mail may have gone out, with the reason, and the
/// error is returned. A mailbox whose access was revoked is marked as
/// needing to be connected again.
pub async fn approve(
    db: &PgPool,
    provider: &dyn MailProvider,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
) -> Result<Uuid, DraftsError> {
    let current = sqlx::query!(
        "select party_id, recipient from mail_drafts where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(DraftsError::NotFound)?;
    let addresses = contacts::email_addresses(db, organisation_id, current.party_id).await?;
    if !addresses.contains(&current.recipient) {
        return Err(DraftsError::NotTheContactsAddress);
    }

    let claimed = sqlx::query!(
        "update mail_drafts d set status = 'sending', approved_by = $3, failure = null
         from mailboxes b
         where d.organisation_id = $1 and d.id = $2 and b.id = d.mailbox_id
           and d.recipient = $4 and d.status in ('awaiting_approval', 'failed', 'unconfirmed')
         returning d.party_id, d.mailbox_id, b.address, b.access_grant, d.recipient, d.subject,
                   d.body",
        organisation_id,
        id,
        user_id,
        current.recipient
    )
    .fetch_optional(db)
    .await?;
    let Some(draft) = claimed else {
        return Err(unchanged(db, organisation_id, id, None).await?);
    };

    let mailbox = provider.open(&draft.address, &draft.access_grant);
    let outgoing = OutgoingMail {
        to: draft.recipient.clone(),
        subject: draft.subject.clone(),
        body: draft.body.clone(),
    };
    match mailbox.send(outgoing).await {
        Ok(provider_id) => {
            let mut tx = db.begin().await?;
            let mail_id = mail::record_sent(
                &mut tx,
                organisation_id,
                draft.mailbox_id,
                &provider_id,
                &draft.recipient,
                &draft.subject,
                &draft.body,
            )
            .await?;
            sqlx::query!(
                "update mail_drafts set status = 'sent', mail_id = $2 where id = $1",
                id,
                mail_id
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(draft.party_id)
        }
        Err(error) => {
            let status = match error {
                MailboxError::Unconfirmed(_) => "unconfirmed",
                MailboxError::Revoked | MailboxError::Provider(_) => "failed",
            };
            sqlx::query!(
                "update mail_drafts set status = $2, failure = $3 where id = $1",
                id,
                status,
                error.to_string()
            )
            .execute(db)
            .await?;
            if matches!(error, MailboxError::Revoked) {
                mail::mark_needs_reconnect(db, organisation_id, draft.mailbox_id).await?;
            }
            Err(DraftsError::Mailbox(error))
        }
    }
}
