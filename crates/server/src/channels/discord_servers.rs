//! Discord servers the organisation shares with a contact, one contact to a
//! server. A bot in the server reads what is written there into the
//! contact's conversation. Discord sits behind the [`DiscordBot`] trait.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::MessageMatch;
use super::connections::{ConnectionError, ConnectionStart};
use crate::contacts::Channel;

/// A server a member added the bot to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedServer {
    /// Discord's id for the server.
    pub guild_id: String,
    pub name: String,
    /// Discord's id for the member's own account.
    pub added_by: String,
}

/// A channel or thread the bot can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadableChannel {
    pub channel_id: String,
    /// Discord's id of the newest message in it.
    pub newest_message: String,
}

/// A message a person wrote in a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerMessage {
    pub message_id: String,
    pub author_id: String,
    pub author_name: String,
    /// Never blank.
    pub body: String,
    pub sent_at: OffsetDateTime,
}

/// The next stretch of a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPage {
    pub messages: Vec<ServerMessage>,
    /// The id of the last message in the stretch, kept or not. `None` when
    /// there was nothing more to read.
    pub last_read: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum DiscordError {
    /// A member has to add the bot to the server again.
    #[error("the bot is no longer in the Discord server")]
    Removed,
    #[error("Discord: {0}")]
    Failed(String),
}

pub type DiscordFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DiscordError>> + Send + 'a>>;
pub type AddedServerFuture<'a> =
    Pin<Box<dyn Future<Output = Result<AddedServer, ConnectionError>> + Send + 'a>>;

/// The bot that reads the servers.
pub trait DiscordBot: Send + Sync {
    /// Starts adding the bot at Discord's consent screen, where the member
    /// chooses the server.
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError>;

    /// Finishes adding it when Discord sends the browser back with `code`.
    fn finish_connection(&self, code: String) -> AddedServerFuture<'_>;

    /// The channels and active threads of the server that hold messages the
    /// bot can read.
    fn channels(&self, guild_id: String) -> DiscordFuture<'_, Vec<ReadableChannel>>;

    /// The messages of a channel that follow the message `after`, or its
    /// first ones.
    fn messages(&self, channel_id: String, after: Option<String>)
    -> DiscordFuture<'_, ChannelPage>;

    /// Takes the bot out of the server.
    fn leave(&self, guild_id: String) -> DiscordFuture<'_, ()>;
}

/// Discord on a server run without a Discord application configured.
pub struct NoDiscordBot;

const NOT_CONFIGURED: &str = "no Discord application is configured on this server";

fn not_configured<T: Send + 'static>() -> DiscordFuture<'static, T> {
    Box::pin(async { Err(DiscordError::Failed(NOT_CONFIGURED.to_owned())) })
}

impl DiscordBot for NoDiscordBot {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Err(ConnectionError(NOT_CONFIGURED.to_owned()))
    }

    fn finish_connection(&self, _code: String) -> AddedServerFuture<'_> {
        Box::pin(async { Err(ConnectionError(NOT_CONFIGURED.to_owned())) })
    }

    fn channels(&self, _guild_id: String) -> DiscordFuture<'_, Vec<ReadableChannel>> {
        not_configured()
    }

    fn messages(
        &self,
        _channel_id: String,
        _after: Option<String>,
    ) -> DiscordFuture<'_, ChannelPage> {
        not_configured()
    }

    fn leave(&self, _guild_id: String) -> DiscordFuture<'_, ()> {
        not_configured()
    }
}

/// Someone who wrote in a contact's server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscordPerson {
    /// Discord's id for the account.
    pub user_id: String,
    /// The name on their latest message.
    pub name: String,
    /// One of the organisation's own people, rather than the contact's.
    pub is_ours: bool,
}

/// A Discord server shared with a contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DiscordServer {
    pub id: Uuid,
    pub name: String,
    /// The bot is no longer in the server; a member has to add it again.
    pub removed: bool,
    /// When it was last read to the end; `None` until the first time.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub read_at: Option<OffsetDateTime>,
    pub people: Vec<DiscordPerson>,
}

/// Whether a person in a server is one of the organisation's own.
#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct DiscordPersonInput {
    pub is_ours: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ServersError {
    #[error("not found")]
    NotFound,
    /// The server belongs to another contact.
    #[error("the Discord server is connected to another contact")]
    Taken,
    #[error(transparent)]
    Discord(#[from] DiscordError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The servers shared with a party, by name.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<DiscordServer>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select s.id, s.name, s.removed, s.read_at,
                  coalesce((
                      select jsonb_agg(jsonb_build_object(
                                 'user_id', person.author_id, 'name', person.author_name,
                                 'is_ours', exists (
                                     select 1 from discord_own_accounts own
                                     where own.organisation_id = s.organisation_id
                                       and own.user_id = person.author_id))
                             order by lower(person.author_name), person.author_id)
                      from (select distinct on (m.author_id) m.author_id, m.author_name
                            from discord_server_messages m where m.server_id = s.id
                            order by m.author_id, m.sent_at desc) person
                  ), '[]') as "people!: sqlx::types::Json<Vec<DiscordPerson>>"
           from discord_servers s
           where s.organisation_id = $1 and s.party_id = $2
           order by lower(s.name), s.id"#,
        organisation_id,
        party_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| DiscordServer {
            id: row.id,
            name: row.name,
            removed: row.removed,
            read_at: row.read_at,
            people: row.people.0,
        })
        .collect())
}

/// Connects a server to the party and counts the member who added the bot
/// among the organisation's own people. Adding the bot again to a server
/// the party has already goes on where reading stopped.
pub async fn connect(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    server: &AddedServer,
) -> Result<(), ServersError> {
    let mut tx = db.begin().await?;
    sqlx::query_scalar!(
        "insert into discord_servers (organisation_id, party_id, guild_id, name)
         values ($1, $2, $3, $4)
         on conflict (guild_id) do update set name = excluded.name, removed = false
             where discord_servers.organisation_id = excluded.organisation_id
               and discord_servers.party_id = excluded.party_id
         returning id",
        organisation_id,
        party_id,
        server.guild_id,
        server.name
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ServersError::Taken)?;
    sqlx::query!(
        "insert into discord_own_accounts (organisation_id, user_id) values ($1, $2)
         on conflict do nothing",
        organisation_id,
        server.added_by
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Says whether a person who wrote in the server is one of the
/// organisation's own, in this and every other server. Returns the server's
/// party.
pub async fn set_person(
    db: &PgPool,
    organisation_id: Uuid,
    server_id: Uuid,
    user_id: &str,
    input: DiscordPersonInput,
) -> Result<Uuid, ServersError> {
    let party_id = sqlx::query_scalar!(
        "select s.party_id from discord_servers s
         where s.organisation_id = $1 and s.id = $2
           and exists (select 1 from discord_server_messages m
                       where m.server_id = s.id and m.author_id = $3)",
        organisation_id,
        server_id,
        user_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ServersError::NotFound)?;
    if input.is_ours {
        sqlx::query!(
            "insert into discord_own_accounts (organisation_id, user_id) values ($1, $2)
             on conflict do nothing",
            organisation_id,
            user_id
        )
        .execute(db)
        .await?;
    } else {
        sqlx::query!(
            "delete from discord_own_accounts where organisation_id = $1 and user_id = $2",
            organisation_id,
            user_id
        )
        .execute(db)
        .await?;
    }
    Ok(party_id)
}

/// Takes the bot out of the server, then deletes the server and everything
/// read from it. Returns its party.
pub async fn disconnect(
    db: &PgPool,
    bot: &dyn DiscordBot,
    organisation_id: Uuid,
    server_id: Uuid,
) -> Result<Uuid, ServersError> {
    let server = sqlx::query!(
        "select party_id, guild_id, removed from discord_servers
         where organisation_id = $1 and id = $2",
        organisation_id,
        server_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ServersError::NotFound)?;
    if !server.removed {
        match bot.leave(server.guild_id).await {
            Ok(()) | Err(DiscordError::Removed) => {}
            Err(error) => return Err(error.into()),
        }
    }
    sqlx::query!(
        "delete from discord_servers where organisation_id = $1 and id = $2",
        organisation_id,
        server_id
    )
    .execute(db)
    .await?;
    Ok(server.party_id)
}

/// The messages in contacts' servers that match a web-search style query,
/// best match first, at most `limit` of them.
pub(super) async fn search(
    db: &PgPool,
    organisation_id: Uuid,
    text: &str,
    limit: i64,
) -> Result<Vec<MessageMatch>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select dm.id, s.party_id, dm.sent_at,
                  ts_headline('simple', dm.body, q, 'StartSel="",StopSel="",MaxWords=30,MinWords=12')
                      as "snippet!",
                  ts_rank(to_tsvector('simple', dm.body), q) as "rank!"
           from discord_server_messages dm
           join discord_servers s on s.id = dm.server_id,
                websearch_to_tsquery('simple', $2) q
           where s.organisation_id = $1 and to_tsvector('simple', dm.body) @@ q
           order by 5 desc, dm.sent_at desc, dm.id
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
            channel: Channel::Discord,
            sent_at: row.sent_at,
            snippet: row.snippet,
            rank: row.rank,
        })
        .collect())
}

/// Reads one channel on from the last message read, a page at a time. Each
/// page is kept together with how far it reached, so a reading that is cut
/// short goes on from there. Returns how many messages were new.
async fn read_channel(
    db: &PgPool,
    bot: &dyn DiscordBot,
    organisation_id: Uuid,
    server_id: Uuid,
    channel: &ReadableChannel,
) -> Result<u64, ServersError> {
    let mut last_read = sqlx::query_scalar!(
        "select last_read from discord_channels where server_id = $1 and channel_id = $2",
        server_id,
        channel.channel_id
    )
    .fetch_optional(db)
    .await?;
    let mut added = 0;
    while last_read.as_ref() != Some(&channel.newest_message) {
        let page = bot
            .messages(channel.channel_id.clone(), last_read.clone())
            .await?;
        let Some(reached) = page.last_read else {
            break;
        };
        let mut tx = db.begin().await?;
        for message in &page.messages {
            added += sqlx::query!(
                "insert into discord_server_messages
                     (organisation_id, server_id, message_id, author_id, author_name, body,
                      sent_at)
                 values ($1, $2, $3, $4, $5, $6, $7)
                 on conflict (server_id, message_id) do nothing",
                organisation_id,
                server_id,
                message.message_id,
                message.author_id,
                message.author_name,
                message.body,
                message.sent_at
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        sqlx::query!(
            "insert into discord_channels (server_id, channel_id, last_read) values ($1, $2, $3)
             on conflict (server_id, channel_id) do update set last_read = excluded.last_read",
            server_id,
            channel.channel_id,
            reached
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        last_read = Some(reached);
    }
    Ok(added)
}

/// Reads every channel of a server on from where it was read to.
async fn read_server(
    db: &PgPool,
    bot: &dyn DiscordBot,
    organisation_id: Uuid,
    server_id: Uuid,
    guild_id: String,
) -> Result<u64, ServersError> {
    let mut added = 0;
    for channel in bot.channels(guild_id).await? {
        added += read_channel(db, bot, organisation_id, server_id, &channel).await?;
    }
    sqlx::query!(
        "update discord_servers set read_at = now() where id = $1",
        server_id
    )
    .execute(db)
    .await?;
    Ok(added)
}

/// What one round over every server did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadRound {
    pub read: usize,
    /// Servers that could not be read to the end; each failure is logged.
    pub failed: usize,
    pub new_messages: u64,
}

/// Reads every server the bot is in once, one after another. One that fails
/// does not stop the others, and one the bot was removed from is marked and
/// left out until a member adds the bot again.
pub async fn read_servers(db: &PgPool, bot: &dyn DiscordBot) -> Result<ReadRound, sqlx::Error> {
    let servers = sqlx::query!(
        "select id, organisation_id, guild_id from discord_servers
         where not removed order by organisation_id, id"
    )
    .fetch_all(db)
    .await?;
    let mut round = ReadRound::default();
    for server in servers {
        match read_server(db, bot, server.organisation_id, server.id, server.guild_id).await {
            Ok(new_messages) => {
                round.read += 1;
                round.new_messages += new_messages;
            }
            Err(error) => {
                round.failed += 1;
                tracing::warn!(
                    organisation_id = %server.organisation_id,
                    server_id = %server.id,
                    %error,
                    "reading a Discord server failed"
                );
                if matches!(error, ServersError::Discord(DiscordError::Removed)) {
                    sqlx::query!(
                        "update discord_servers set removed = true where id = $1",
                        server.id
                    )
                    .execute(db)
                    .await?;
                }
            }
        }
    }
    Ok(round)
}

/// Reads every server now and then every `period` after the previous round
/// ended, for as long as the server runs.
pub async fn keep_servers_read(db: PgPool, bot: Arc<dyn DiscordBot>, period: Duration) {
    loop {
        match read_servers(&db, bot.as_ref()).await {
            Ok(round) => tracing::info!(
                read = round.read,
                failed = round.failed,
                new_messages = round.new_messages,
                "Discord round done"
            ),
            Err(error) => tracing::error!(%error, "a Discord round was cut short"),
        }
        tokio::time::sleep(period).await;
    }
}
