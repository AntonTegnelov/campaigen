//! Contacts: the people and companies an organisation deals with (creators,
//! agencies, platforms), where each can be reached, and how far each has
//! come on the way from first contact to delivery.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use crate::db::violates;
use crate::text::{Name, Note};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PartyKind {
    Person,
    Company,
}

impl PartyKind {
    const ALL: [Self; 2] = [Self::Person, Self::Company];

    /// The value stored in the database, matching the serialized name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Company => "company",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == raw)
            .expect("the kind check constraint keeps stored values in the list")
    }
}

/// How far a party has come, from someone worth contacting to a creator
/// who has delivered. `Declined` ends the way at any point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PipelineStage {
    Lead,
    Contacted,
    Negotiating,
    Signed,
    Delivered,
    Declined,
}

impl PipelineStage {
    const ALL: [Self; 6] = [
        Self::Lead,
        Self::Contacted,
        Self::Negotiating,
        Self::Signed,
        Self::Delivered,
        Self::Declined,
    ];

    /// The value stored in the database, matching the serialized name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Contacted => "contacted",
            Self::Negotiating => "negotiating",
            Self::Signed => "signed",
            Self::Delivered => "delivered",
            Self::Declined => "declined",
        }
    }

    pub(crate) fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|stage| stage.as_str() == raw)
            .expect("the stage check constraint keeps stored values in the list")
    }
}

/// A way to reach people. A fixed list, so that each channel can later be
/// synchronised by its own integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Channel {
    Email,
    Twitch,
    Discord,
    Youtube,
    Other,
}

impl Channel {
    const ALL: [Self; 5] = [
        Self::Email,
        Self::Twitch,
        Self::Discord,
        Self::Youtube,
        Self::Other,
    ];

    /// The value stored in the database, matching the serialized name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Twitch => "twitch",
            Self::Discord => "discord",
            Self::Youtube => "youtube",
            Self::Other => "other",
        }
    }

    pub(crate) fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|channel| channel.as_str() == raw)
            .expect("the channel check constraint keeps stored values in the list")
    }
}

/// An address or a handle a party is reached at on one channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Identity {
    pub channel: Channel,
    pub handle: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct IdentityInput {
    pub channel: Channel,
    #[ts(as = "String")]
    pub handle: Name,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Party {
    pub id: Uuid,
    pub kind: PartyKind,
    pub name: String,
    pub notes: String,
    /// `None` for a party that is not followed through the pipeline, such
    /// as an ad platform.
    pub pipeline_stage: Option<PipelineStage>,
    /// Ordered by channel, then by handle.
    pub identities: Vec<Identity>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PartyInput {
    pub kind: PartyKind,
    #[ts(as = "String")]
    pub name: Name,
    #[ts(as = "String")]
    pub notes: Note,
    pub pipeline_stage: Option<PipelineStage>,
    /// Every identity of the party; saving replaces the ones it had.
    pub identities: Vec<IdentityInput>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PartyStage {
    pub pipeline_stage: Option<PipelineStage>,
}

#[derive(Debug, thiserror::Error)]
pub enum ContactsError {
    #[error("not found")]
    NotFound,
    /// An address or handle leads to one party only, except on the channel
    /// `other`.
    #[error("the address or handle already belongs to a party")]
    IdentityTaken,
    /// Contracts or ledger entries still refer to the party.
    #[error("still in use")]
    InUse,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

struct PartyRow {
    id: Uuid,
    kind: String,
    name: String,
    notes: String,
    pipeline_stage: Option<String>,
    channels: Vec<String>,
    handles: Vec<String>,
}

impl From<PartyRow> for Party {
    fn from(row: PartyRow) -> Self {
        Self {
            id: row.id,
            kind: PartyKind::stored(&row.kind),
            name: row.name,
            notes: row.notes,
            pipeline_stage: row.pipeline_stage.as_deref().map(PipelineStage::stored),
            identities: row
                .channels
                .iter()
                .zip(row.handles)
                .map(|(channel, handle)| Identity {
                    channel: Channel::stored(channel),
                    handle,
                })
                .collect(),
        }
    }
}

/// The organisation's parties, ordered by name.
pub async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<Party>, sqlx::Error> {
    load(db, organisation_id, None).await
}

pub async fn get(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Party, ContactsError> {
    load(db, organisation_id, Some(id))
        .await?
        .pop()
        .ok_or(ContactsError::NotFound)
}

/// The party's email addresses, lower-cased; none for a party that does not
/// exist.
pub async fn email_addresses(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select lower(handle) as "address!" from party_identities
           where organisation_id = $1 and party_id = $2 and channel = 'email'"#,
        organisation_id,
        party_id
    )
    .fetch_all(db)
    .await
}

/// A party's handles on `channel`, lower-cased.
pub async fn handles(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    channel: Channel,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select lower(handle) as "handle!" from party_identities
           where organisation_id = $1 and party_id = $2 and channel = $3"#,
        organisation_id,
        party_id,
        channel.as_str()
    )
    .fetch_all(db)
    .await
}

/// Every email identity of the organisation's parties, as (lower-cased
/// address, party id) pairs.
pub async fn email_identities(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<(String, Uuid)>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select lower(handle) as "address!", party_id from party_identities
           where organisation_id = $1 and channel = 'email'"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.address, row.party_id))
        .collect())
}

/// The organisation's parties ordered by name, or only the party `only`.
async fn load(
    db: &PgPool,
    organisation_id: Uuid,
    only: Option<Uuid>,
) -> Result<Vec<Party>, sqlx::Error> {
    let rows = sqlx::query_as!(
        PartyRow,
        r#"select p.id, p.kind, p.name, p.notes, p.pipeline_stage,
                  coalesce(array_agg(i.channel order by i.channel, lower(i.handle))
                           filter (where i.id is not null), '{}') as "channels!",
                  coalesce(array_agg(i.handle order by i.channel, lower(i.handle))
                           filter (where i.id is not null), '{}') as "handles!"
           from parties p left join party_identities i on i.party_id = p.id
           where p.organisation_id = $1 and ($2::uuid is null or p.id = $2)
           group by p.id
           order by lower(p.name), p.id"#,
        organisation_id,
        only
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Party::from).collect())
}

/// Creates a party and returns its id.
pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &PartyInput,
) -> Result<Uuid, ContactsError> {
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "insert into parties (organisation_id, kind, name, notes, pipeline_stage)
         values ($1, $2, $3, $4, $5)
         returning id",
        organisation_id,
        input.kind.as_str(),
        input.name.as_str(),
        input.notes.as_str(),
        input.pipeline_stage.map(PipelineStage::as_str)
    )
    .fetch_one(&mut *tx)
    .await?;
    add_identities(&mut *tx, organisation_id, id, &input.identities).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &PartyInput,
) -> Result<(), ContactsError> {
    let mut tx = db.begin().await?;
    let updated = sqlx::query!(
        "update parties set kind = $3, name = $4, notes = $5, pipeline_stage = $6
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        input.kind.as_str(),
        input.name.as_str(),
        input.notes.as_str(),
        input.pipeline_stage.map(PipelineStage::as_str)
    )
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ContactsError::NotFound);
    }
    sqlx::query!("delete from party_identities where party_id = $1", id)
        .execute(&mut *tx)
        .await?;
    add_identities(&mut *tx, organisation_id, id, &input.identities).await?;
    tx.commit().await?;
    Ok(())
}

async fn add_identities(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
    party_id: Uuid,
    identities: &[IdentityInput],
) -> Result<(), ContactsError> {
    let channels: Vec<String> = identities
        .iter()
        .map(|identity| identity.channel.as_str().to_owned())
        .collect();
    let handles: Vec<String> = identities
        .iter()
        .map(|identity| identity.handle.as_str().to_owned())
        .collect();
    sqlx::query!(
        "insert into party_identities (organisation_id, party_id, channel, handle)
         select $1, $2, channel, handle from unnest($3::text[], $4::text[]) as new (channel, handle)",
        organisation_id,
        party_id,
        &channels,
        &handles
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::UniqueViolation) {
            ContactsError::IdentityTaken
        } else {
            ContactsError::Database(error)
        }
    })?;
    Ok(())
}

/// Moves a party to a pipeline stage, or takes it off the pipeline.
pub async fn set_stage(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    stage: Option<PipelineStage>,
) -> Result<(), ContactsError> {
    let updated = sqlx::query!(
        "update parties set pipeline_stage = $3 where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        stage.map(PipelineStage::as_str)
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ContactsError::NotFound);
    }
    Ok(())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), ContactsError> {
    let deleted = sqlx::query!(
        "delete from parties where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::ForeignKeyViolation) {
            ContactsError::InUse
        } else {
            ContactsError::Database(error)
        }
    })?;
    if deleted.rows_affected() == 0 {
        return Err(ContactsError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixed_value_is_stored_under_its_serialized_name() {
        for kind in PartyKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
            assert_eq!(PartyKind::stored(kind.as_str()), kind);
        }
        for stage in PipelineStage::ALL {
            assert_eq!(serde_json::to_value(stage).unwrap(), stage.as_str());
            assert_eq!(PipelineStage::stored(stage.as_str()), stage);
        }
        for channel in Channel::ALL {
            assert_eq!(serde_json::to_value(channel).unwrap(), channel.as_str());
            assert_eq!(Channel::stored(channel.as_str()), channel);
        }
    }
}

/// What to search the contacts and their conversations for, in web-search
/// style: words, `"quoted phrases"`, `or`, and `-excluded` words.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SearchInput {
    #[ts(as = "String")]
    pub text: Name,
}

/// Where a search hit was found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum FoundIn {
    /// The contact's name, addresses and handles, or notes.
    Contact,
    /// A message exchanged with the contact.
    Message {
        id: Uuid,
        channel: Channel,
        #[serde(with = "time::serde::rfc3339")]
        #[ts(type = "string")]
        sent_at: OffsetDateTime,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct SearchHit {
    pub party_id: Uuid,
    pub party_name: String,
    pub found_in: FoundIn,
    /// The words around the match.
    pub snippet: String,
}

/// The most hits a search returns.
const MAX_HITS: u8 = 50;

/// Searches the organisation's contacts and every message exchanged with
/// them: the whole knowledge record. Best match first.
pub async fn search(
    db: &PgPool,
    organisation_id: Uuid,
    input: &SearchInput,
) -> Result<Vec<SearchHit>, sqlx::Error> {
    let text = input.text.as_str();
    let limit = i64::from(MAX_HITS);
    let contacts = sqlx::query!(
        r#"select p.id,
                  ts_headline('simple', d.text, q, 'StartSel="",StopSel="",MaxWords=30,MinWords=12')
                      as "snippet!",
                  ts_rank(to_tsvector('simple', d.text), q) as "rank!"
           from parties p
           cross join websearch_to_tsquery('simple', $2) q
           cross join lateral (
               select concat_ws(' ', p.name,
                                (select string_agg(i.handle, ' ' order by i.handle)
                                 from party_identities i where i.party_id = p.id),
                                p.notes) as text
           ) d
           where p.organisation_id = $1 and to_tsvector('simple', d.text) @@ q
           order by 3 desc, lower(p.name), p.id
           limit $3"#,
        organisation_id,
        text,
        limit
    )
    .fetch_all(db)
    .await?;
    let messages = crate::channels::search(db, organisation_id, text, limit).await?;

    let mut ranked: Vec<(f32, Uuid, FoundIn, String)> = contacts
        .into_iter()
        .map(|row| (row.rank, row.id, FoundIn::Contact, row.snippet))
        .chain(messages.into_iter().map(|found| {
            let found_in = FoundIn::Message {
                id: found.message_id,
                channel: found.channel,
                sent_at: found.sent_at,
            };
            (found.rank, found.party_id, found_in, found.snippet)
        }))
        .collect();
    // Stable, so equal ranks keep contacts before messages and each list's
    // own order.
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked.truncate(usize::from(MAX_HITS));

    let party_ids: Vec<Uuid> = ranked.iter().map(|hit| hit.1).collect();
    let names: HashMap<Uuid, String> = sqlx::query!(
        "select id, name from parties where organisation_id = $1 and id = any($2)",
        organisation_id,
        &party_ids
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|row| (row.id, row.name))
    .collect();
    // A party deleted while the search ran has no name left; its hits go.
    Ok(ranked
        .into_iter()
        .filter_map(|(_, party_id, found_in, snippet)| {
            Some(SearchHit {
                party_id,
                party_name: names.get(&party_id)?.clone(),
                found_in,
                snippet,
            })
        })
        .collect())
}
