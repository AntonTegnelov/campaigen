//! The inbox: everything in the organisation waiting for a member's
//! decision, across contacts and channels.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::drafts::{self, MailDraft};
use super::whispers::{self, WhisperDraft};

/// The contact an inbox item is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct InboxContact {
    pub id: Uuid,
    pub name: String,
    /// The contact's addresses on the item's channel, lower-cased: email
    /// addresses for mail, Twitch logins for whispers.
    pub recipients: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum InboxItem {
    Mail {
        contact: InboxContact,
        draft: MailDraft,
    },
    Whisper {
        contact: InboxContact,
        draft: WhisperDraft,
    },
}

impl InboxItem {
    fn written_at(&self) -> OffsetDateTime {
        match self {
            Self::Mail { draft, .. } => draft.written_at,
            Self::Whisper { draft, .. } => draft.written_at,
        }
    }
}

/// A contact's name and its lower-cased handles by channel.
struct ContactRow {
    name: String,
    handles: HashMap<String, Vec<String>>,
}

/// The names and handles of the organisation's parties in `ids`.
async fn contacts(
    db: &mut PgConnection,
    organisation_id: Uuid,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, ContactRow>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select p.id, p.name, i.channel as "channel?", lower(i.handle) as "handle?"
           from parties p
           left join party_identities i on i.party_id = p.id
           where p.organisation_id = $1 and p.id = any($2::uuid[])
           order by p.id, i.channel, lower(i.handle)"#,
        organisation_id,
        ids
    )
    .fetch_all(db)
    .await?;
    let mut contacts: HashMap<Uuid, ContactRow> = HashMap::new();
    for row in rows {
        let contact = contacts.entry(row.id).or_insert_with(|| ContactRow {
            name: row.name,
            handles: HashMap::new(),
        });
        if let (Some(channel), Some(handle)) = (row.channel, row.handle) {
            contact.handles.entry(channel).or_default().push(handle);
        }
    }
    Ok(contacts)
}

fn contact_on(contacts: &HashMap<Uuid, ContactRow>, id: Uuid, channel: &str) -> InboxContact {
    let found = &contacts[&id];
    InboxContact {
        id,
        name: found.name.clone(),
        recipients: found.handles.get(channel).cloned().unwrap_or_default(),
    }
}

/// Every mail draft and whisper of the organisation that is not sent,
/// including those whose send failed or is unconfirmed, oldest first.
pub async fn of_organisation(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<InboxItem>, sqlx::Error> {
    // One snapshot, so every draft read has its contact read.
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let mail = drafts::of_organisation(&mut tx, organisation_id).await?;
    let whispers = whispers::of_organisation(&mut tx, organisation_id).await?;
    let ids: Vec<Uuid> = mail
        .iter()
        .map(|draft| draft.party_id)
        .chain(whispers.iter().map(|draft| draft.party_id))
        .collect();
    let contacts = contacts(&mut tx, organisation_id, &ids).await?;
    tx.commit().await?;
    let mut items: Vec<InboxItem> = mail
        .into_iter()
        .map(|draft| InboxItem::Mail {
            contact: contact_on(&contacts, draft.party_id, "email"),
            draft,
        })
        .chain(whispers.into_iter().map(|draft| InboxItem::Whisper {
            contact: contact_on(&contacts, draft.party_id, "twitch"),
            draft,
        }))
        .collect();
    items.sort_by_key(InboxItem::written_at);
    Ok(items)
}
