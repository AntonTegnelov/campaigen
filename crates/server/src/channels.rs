//! Channels: the messages exchanged with parties, on any channel. A
//! party's messages are the record of the conversation with it: messages
//! logged by hand, and mail synchronised from the organisation's mailboxes.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use crate::contacts::{self, Channel};
use crate::db::violates;
use crate::text::Body;

pub mod connections;
pub mod discord;
pub mod drafts;
pub mod gmail;
pub mod google;
pub mod grant;
pub mod helix;
pub mod inbox;
pub mod mail;
pub mod twitch;
pub mod whispers;

/// Which way a message went, seen from the organisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Direction {
    /// From the party.
    Inbound,
    /// To the party.
    Outbound,
}

impl Direction {
    const ALL: [Self; 2] = [Self::Inbound, Self::Outbound];

    /// The value stored in the database, matching the serialized name.
    fn as_str(self) -> &'static str {
        match self {
            Self::Inbound => "inbound",
            Self::Outbound => "outbound",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|direction| direction.as_str() == raw)
            .expect("the direction check constraint keeps stored values in the list")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Message {
    pub id: Uuid,
    pub channel: Channel,
    pub direction: Direction,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub sent_at: OffsetDateTime,
    pub body: String,
    pub source: MessageSource,
}

/// Where a message in a conversation comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum MessageSource {
    /// Logged by hand; it can be deleted.
    Logged {
        /// The email of the person who logged it.
        by: String,
    },
    /// Synchronised from one of the organisation's mailboxes.
    Mail { subject: String },
    /// Whispered to one of the organisation's Twitch accounts.
    Whisper,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MessageInput {
    pub channel: Channel,
    pub direction: Direction,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub sent_at: OffsetDateTime,
    #[ts(as = "String")]
    pub body: Body,
}

#[derive(Debug, thiserror::Error)]
pub enum ChannelsError {
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The messages exchanged with a party, newest first: those logged for it,
/// and the mail exchanged with any of its email addresses.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<Message>, sqlx::Error> {
    let addresses = contacts::email_addresses(db, organisation_id, party_id).await?;
    let logins = contacts::handles(db, organisation_id, party_id, Channel::Twitch).await?;
    let rows = sqlx::query!(
        r#"select m.id as "id!", m.channel as "channel!", m.direction as "direction!",
                  m.sent_at as "sent_at!", m.body as "body!",
                  u.email as "logged_by?", null::text as "subject?", m.logged_at as "logged_at?"
           from messages m join users u on u.id = m.logged_by
           where m.organisation_id = $1 and m.party_id = $2
           union all
           select ml.id, 'email', ml.direction, ml.sent_at, ml.body, null, ml.subject, null
           from mail ml
           where ml.organisation_id = $1 and ml.participants && $3::text[]
           union all
           select w.id, 'twitch', 'inbound', w.sent_at, w.body, null, null, null
           from received_whispers w
           where w.organisation_id = $1 and w.from_login = any($4::text[])
           order by 4 desc, 8 desc nulls last, 1"#,
        organisation_id,
        party_id,
        &addresses,
        &logins
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let source = match (row.logged_by, row.subject) {
                (Some(by), None) => MessageSource::Logged { by },
                (None, Some(subject)) => MessageSource::Mail { subject },
                (None, None) => MessageSource::Whisper,
                (Some(_), Some(_)) => unreachable!("no part of the union sets both"),
            };
            Message {
                id: row.id,
                channel: Channel::stored(&row.channel),
                direction: Direction::stored(&row.direction),
                sent_at: row.sent_at,
                body: row.body,
                source,
            }
        })
        .collect())
}

/// Logs a message exchanged with a party, on behalf of `user_id`.
pub async fn log(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    user_id: Uuid,
    input: &MessageInput,
) -> Result<(), ChannelsError> {
    sqlx::query!(
        "insert into messages (organisation_id, party_id, channel, direction, sent_at, body, logged_by)
         values ($1, $2, $3, $4, $5, $6, $7)",
        organisation_id,
        party_id,
        input.channel.as_str(),
        input.direction.as_str(),
        input.sent_at,
        input.body.as_str(),
        user_id
    )
    .execute(db)
    .await
    .map_err(|error| {
        if violates(&error, &ErrorKind::ForeignKeyViolation) {
            ChannelsError::NotFound
        } else {
            ChannelsError::Database(error)
        }
    })?;
    Ok(())
}

/// Deletes a message and returns the id of its party.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, ChannelsError> {
    sqlx::query_scalar!(
        "delete from messages where organisation_id = $1 and id = $2 returning party_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ChannelsError::NotFound)
}

/// A message whose text matches a search.
pub struct MessageMatch {
    pub party_id: Uuid,
    pub message_id: Uuid,
    pub channel: Channel,
    pub sent_at: OffsetDateTime,
    /// The words around the match.
    pub snippet: String,
    /// How well the message matches, comparable with other full-text ranks.
    pub rank: f32,
}

/// The organisation's messages that match a web-search style query, best
/// match first, at most `limit` of them: logged messages, and synced mail
/// once for each contact whose address is on it. Mail no contact was on is
/// not found.
pub async fn search(
    db: &PgPool,
    organisation_id: Uuid,
    text: &str,
    limit: i64,
) -> Result<Vec<MessageMatch>, sqlx::Error> {
    let logged = sqlx::query!(
        r#"select m.id, m.party_id, m.channel, m.sent_at,
                  ts_headline('simple', m.body, q, 'StartSel="",StopSel="",MaxWords=30,MinWords=12')
                      as "snippet!",
                  ts_rank(to_tsvector('simple', m.body), q) as "rank!"
           from messages m, websearch_to_tsquery('simple', $2) q
           where m.organisation_id = $1 and to_tsvector('simple', m.body) @@ q
           order by 6 desc, m.sent_at desc, m.id
           limit $3"#,
        organisation_id,
        text,
        limit
    )
    .fetch_all(db)
    .await?;
    let identities = contacts::email_identities(db, organisation_id).await?;
    let contact_addresses: Vec<String> = identities
        .iter()
        .map(|(address, _)| address.clone())
        .collect();
    let mail = sqlx::query!(
        r#"select ml.id, ml.participants, ml.sent_at,
                  ts_headline('simple', ml.subject || E'\n' || ml.body, q,
                              'StartSel="",StopSel="",MaxWords=30,MinWords=12') as "snippet!",
                  ts_rank(to_tsvector('simple', ml.subject || ' ' || ml.body), q) as "rank!"
           from mail ml, websearch_to_tsquery('simple', $2) q
           where ml.organisation_id = $1 and ml.participants && $4::text[]
             and to_tsvector('simple', ml.subject || ' ' || ml.body) @@ q
           order by 5 desc, ml.sent_at desc, ml.id
           limit $3"#,
        organisation_id,
        text,
        limit,
        &contact_addresses
    )
    .fetch_all(db)
    .await?;
    // A Twitch login leads to one contact, so each whisper matches at most
    // one.
    let whispers = sqlx::query!(
        r#"select w.id, i.party_id, w.sent_at,
                  ts_headline('simple', w.body, q, 'StartSel="",StopSel="",MaxWords=30,MinWords=12')
                      as "snippet!",
                  ts_rank(to_tsvector('simple', w.body), q) as "rank!"
           from received_whispers w
           join party_identities i on i.organisation_id = w.organisation_id
                and i.channel = 'twitch' and lower(i.handle) = w.from_login,
                websearch_to_tsquery('simple', $2) q
           where w.organisation_id = $1 and to_tsvector('simple', w.body) @@ q
           order by 5 desc, w.sent_at desc, w.id
           limit $3"#,
        organisation_id,
        text,
        limit
    )
    .fetch_all(db)
    .await?;

    let mut matches: Vec<MessageMatch> = logged
        .into_iter()
        .map(|row| MessageMatch {
            party_id: row.party_id,
            message_id: row.id,
            channel: Channel::stored(&row.channel),
            sent_at: row.sent_at,
            snippet: row.snippet,
            rank: row.rank,
        })
        .collect();
    for row in mail {
        let mut on_mail: Vec<Uuid> = identities
            .iter()
            .filter(|(address, _)| row.participants.contains(address))
            .map(|&(_, party_id)| party_id)
            .collect();
        on_mail.sort_unstable();
        on_mail.dedup();
        matches.extend(on_mail.into_iter().map(|party_id| MessageMatch {
            party_id,
            message_id: row.id,
            channel: Channel::Email,
            sent_at: row.sent_at,
            snippet: row.snippet.clone(),
            rank: row.rank,
        }));
    }
    matches.extend(whispers.into_iter().map(|row| MessageMatch {
        party_id: row.party_id,
        message_id: row.id,
        channel: Channel::Twitch,
        sent_at: row.sent_at,
        snippet: row.snippet,
        rank: row.rank,
    }));
    matches.sort_by(|a, b| b.rank.total_cmp(&a.rank));
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_direction_is_stored_under_its_serialized_name() {
        for direction in Direction::ALL {
            assert_eq!(serde_json::to_value(direction).unwrap(), direction.as_str());
            assert_eq!(Direction::stored(direction.as_str()), direction);
        }
    }
}
