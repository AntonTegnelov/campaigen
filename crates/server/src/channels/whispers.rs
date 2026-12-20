//! Whisper drafts: Twitch whispers written to a contact that are sent only
//! once a member approves them, as mail drafts are. Nothing else in the
//! server sends a whisper.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::Channel;
use super::drafts::{Author, DraftStatus};
use super::twitch::{MAX_WHISPER_CHARS, TwitchProvider, WhisperError};
use crate::contacts;
use crate::text::{Body, Name};

/// A whisper not sent yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct WhisperDraft {
    pub id: Uuid,
    /// The contact it is written to.
    pub party_id: Uuid,
    pub account_id: Uuid,
    /// The login of the Twitch account it is sent from.
    pub from: String,
    pub to: String,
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
pub struct WhisperDraftInput {
    /// The organisation's Twitch account to send it from.
    pub account_id: Uuid,
    /// One of the contact's Twitch logins.
    #[ts(as = "String")]
    pub to: Name,
    /// At most 500 characters, the most Twitch delivers whole.
    #[ts(as = "String")]
    pub body: Body,
}

#[derive(Debug, thiserror::Error)]
pub enum WhispersError {
    #[error("not found")]
    NotFound,
    /// The recipient is not one of the contact's Twitch logins.
    #[error("not a Twitch login of the contact")]
    NotTheContactsLogin,
    #[error("a whisper can be at most {MAX_WHISPER_CHARS} characters")]
    TooLong,
    /// The draft is being sent or was sent.
    #[error("the whisper is being sent or was sent")]
    AlreadySent,
    #[error(transparent)]
    Twitch(#[from] WhisperError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The party's whispers that are not sent, oldest first.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<WhisperDraft>, sqlx::Error> {
    unsent(&mut *db.acquire().await?, organisation_id, Some(party_id)).await
}

/// Every whisper of the organisation that is not sent, oldest first.
pub async fn of_organisation(
    db: &mut PgConnection,
    organisation_id: Uuid,
) -> Result<Vec<WhisperDraft>, sqlx::Error> {
    unsent(db, organisation_id, None).await
}

/// The whispers not sent, to `party_id` or to anyone.
async fn unsent(
    db: &mut PgConnection,
    organisation_id: Uuid,
    party_id: Option<Uuid>,
) -> Result<Vec<WhisperDraft>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select d.id, d.party_id, d.twitch_account_id, a.login, d.recipient, d.body, d.status,
                d.failure, u.email as "email?", d.created_at
           from whisper_drafts d
           join twitch_accounts a on a.id = d.twitch_account_id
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
        .map(|row| WhisperDraft {
            id: row.id,
            party_id: row.party_id,
            account_id: row.twitch_account_id,
            from: row.login,
            to: row.recipient,
            body: row.body,
            status: DraftStatus::stored(&row.status),
            failure: row.failure,
            written_by: Author::stored(row.email),
            written_at: row.created_at,
        })
        .collect())
}

/// The lower-cased recipient, if it is one of the party's Twitch logins and
/// the body fits in a whisper.
async fn checked_recipient(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    input: &WhisperDraftInput,
) -> Result<String, WhispersError> {
    if input.body.as_str().chars().count() > MAX_WHISPER_CHARS {
        return Err(WhispersError::TooLong);
    }
    let to = input.to.as_str().to_lowercase();
    if is_contacts_login(db, organisation_id, party_id, &to).await? {
        Ok(to)
    } else {
        Err(WhispersError::NotTheContactsLogin)
    }
}

async fn is_contacts_login(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    login: &str,
) -> Result<bool, sqlx::Error> {
    let logins = contacts::handles(db, organisation_id, party_id, Channel::Twitch).await?;
    Ok(logins.iter().any(|handle| handle == login))
}

/// Writes a whisper to a party on behalf of the member `user_id`, or of
/// the planning agent when it is `None`.
pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    user_id: Option<Uuid>,
    input: &WhisperDraftInput,
) -> Result<(), WhispersError> {
    let to = checked_recipient(db, organisation_id, party_id, input).await?;
    let inserted = sqlx::query!(
        "insert into whisper_drafts (organisation_id, party_id, twitch_account_id, recipient,
                                     body, created_by)
         select $1, $2, a.id, $4, $5, $6 from twitch_accounts a
         where a.organisation_id = $1 and a.id = $3",
        organisation_id,
        party_id,
        input.account_id,
        to,
        input.body.as_str(),
        user_id
    )
    .execute(db)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(WhispersError::NotFound);
    }
    Ok(())
}

/// The party a whisper is written to.
async fn party_of(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, WhispersError> {
    sqlx::query_scalar!(
        "select party_id from whisper_drafts where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(WhispersError::NotFound)
}

/// Rewrites a whisper that is not being sent or sent; returns its party.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &WhisperDraftInput,
) -> Result<Uuid, WhispersError> {
    let party_id = party_of(db, organisation_id, id).await?;
    let to = checked_recipient(db, organisation_id, party_id, input).await?;
    let updated = sqlx::query!(
        "update whisper_drafts d set twitch_account_id = a.id, recipient = $4, body = $5
         from twitch_accounts a
         where d.organisation_id = $1 and d.id = $2 and a.organisation_id = $1 and a.id = $3
           and d.status in ('awaiting_approval', 'failed', 'unconfirmed')",
        organisation_id,
        id,
        input.account_id,
        to,
        input.body.as_str()
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(unchanged(db, organisation_id, id, Some(input.account_id)).await?);
    }
    Ok(party_id)
}

/// Deletes a whisper that is not sent; returns its party. As with mail
/// drafts, one being sent can be deleted, so a send cut short never leaves
/// it stuck.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, WhispersError> {
    let party_id = party_of(db, organisation_id, id).await?;
    let deleted = sqlx::query!(
        "delete from whisper_drafts where organisation_id = $1 and id = $2 and status <> 'sent'",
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

/// Why a write to an existing whisper changed nothing: it, or the account
/// named, is gone, or it is being sent or was sent.
async fn unchanged(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    account_id: Option<Uuid>,
) -> Result<WhispersError, sqlx::Error> {
    let found = sqlx::query_scalar!(
        r#"select ($3::uuid is null or exists (select 1 from twitch_accounts a
                                               where a.organisation_id = $1 and a.id = $3))
                  as "account_exists!"
           from whisper_drafts d where d.organisation_id = $1 and d.id = $2"#,
        organisation_id,
        id,
        account_id
    )
    .fetch_optional(db)
    .await?;
    Ok(match found {
        Some(true) => WhispersError::AlreadySent,
        _ => WhispersError::NotFound,
    })
}

/// Sends a whisper, approved by `user_id`, and returns its party. The
/// recipient must still be one of the party's Twitch logins. The whisper
/// moves to "sending" before Twitch is called, so of two approvals at once
/// only one sends. A sent whisper joins the party's conversation as an
/// outbound Twitch message. When Twitch fails, the whisper is left
/// "failed", or "unconfirmed" when it may have gone out, with the reason,
/// and the error is returned; an account whose access was revoked is
/// marked as needing to be connected again.
pub async fn approve(
    db: &PgPool,
    provider: &dyn TwitchProvider,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
) -> Result<Uuid, WhispersError> {
    let current = sqlx::query!(
        "select party_id, recipient from whisper_drafts where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(WhispersError::NotFound)?;
    if !is_contacts_login(db, organisation_id, current.party_id, &current.recipient).await? {
        return Err(WhispersError::NotTheContactsLogin);
    }

    let claimed = sqlx::query!(
        "update whisper_drafts d set status = 'sending', approved_by = $3, failure = null
         from twitch_accounts a
         where d.organisation_id = $1 and d.id = $2 and a.id = d.twitch_account_id
           and d.recipient = $4 and d.status in ('awaiting_approval', 'failed', 'unconfirmed')
         returning d.party_id, d.twitch_account_id, a.user_id, a.access_grant, d.body",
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

    let account = provider.open(&draft.user_id, &draft.access_grant);
    match account
        .whisper(current.recipient.clone(), draft.body.clone())
        .await
    {
        Ok(()) => {
            let mut tx = db.begin().await?;
            let message_id = sqlx::query_scalar!(
                "insert into messages
                     (organisation_id, party_id, channel, direction, sent_at, body, logged_by)
                 values ($1, $2, 'twitch', 'outbound', now(), $3, $4)
                 returning id",
                organisation_id,
                draft.party_id,
                draft.body,
                user_id
            )
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query!(
                "update whisper_drafts set status = 'sent', message_id = $2 where id = $1",
                id,
                message_id
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(draft.party_id)
        }
        Err(error) => {
            let status = match error {
                WhisperError::Unconfirmed(_) => "unconfirmed",
                WhisperError::Revoked | WhisperError::Refused(_) => "failed",
            };
            sqlx::query!(
                "update whisper_drafts set status = $2, failure = $3 where id = $1",
                id,
                status,
                error.to_string()
            )
            .execute(db)
            .await?;
            if matches!(error, WhisperError::Revoked) {
                sqlx::query!(
                    "update twitch_accounts set needs_reconnect = true where id = $1",
                    draft.twitch_account_id
                )
                .execute(db)
                .await?;
            }
            Err(WhispersError::Twitch(error))
        }
    }
}
