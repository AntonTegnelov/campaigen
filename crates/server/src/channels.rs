//! Channels: the messages exchanged with parties, on any channel. A
//! party's messages are the record of the conversation with it. Messages
//! are logged by hand until a channel is synchronised.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use crate::contacts::Channel;
use crate::db::violates;
use crate::text::Body;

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
    /// The email of the person who logged the message.
    pub logged_by: String,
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

struct MessageRow {
    id: Uuid,
    channel: String,
    direction: String,
    sent_at: OffsetDateTime,
    body: String,
    logged_by: String,
}

/// The messages exchanged with a party, newest first.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<Message>, sqlx::Error> {
    let rows = sqlx::query_as!(
        MessageRow,
        "select m.id, m.channel, m.direction, m.sent_at, m.body, u.email as logged_by
         from messages m join users u on u.id = m.logged_by
         where m.organisation_id = $1 and m.party_id = $2
         order by m.sent_at desc, m.logged_at desc, m.id",
        organisation_id,
        party_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Message {
            id: row.id,
            channel: Channel::stored(&row.channel),
            direction: Direction::stored(&row.direction),
            sent_at: row.sent_at,
            body: row.body,
            logged_by: row.logged_by,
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
/// match first, at most `limit` of them.
pub async fn search(
    db: &PgPool,
    organisation_id: Uuid,
    text: &str,
    limit: i64,
) -> Result<Vec<MessageMatch>, sqlx::Error> {
    let rows = sqlx::query!(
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
    Ok(rows
        .into_iter()
        .map(|row| MessageMatch {
            party_id: row.party_id,
            message_id: row.id,
            channel: Channel::stored(&row.channel),
            sent_at: row.sent_at,
            snippet: row.snippet,
            rank: row.rank,
        })
        .collect())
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
