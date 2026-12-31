//! Discord as the [`DiscordBot`], through Discord's OAuth and its HTTP API.
//! The bot's own token reads every server; the token a member's consent
//! gives is used once, to learn which account is theirs.

use std::time::Duration;

use openidconnect::CsrfToken;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use url::Url;

use super::connections::{ConnectionError, ConnectionStart};
use super::discord_servers::{
    AddedServer, AddedServerFuture, ChannelPage, DiscordBot, DiscordError, DiscordFuture,
    ReadableChannel, ServerMessage,
};
use super::grant::OAuthClient;

/// Where Discord's consent screen and API live.
pub const DISCORD: &str = "https://discord.com/";

/// `VIEW_CHANNEL` and `READ_MESSAGE_HISTORY`: the bot only reads.
const PERMISSIONS: &str = "66560";

/// Discord asks every client to name itself in this form.
const USER_AGENT: &str = concat!(
    "DiscordBot (https://discord.com/developers, ",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// The most messages Discord gives at once.
const PAGE_SIZE: &str = "100";

/// How often a call that Discord's rate limit refuses is made again, and
/// the longest wait before that. A longer one leaves the rest to the next
/// round.
const RATE_LIMIT_RETRIES: usize = 5;
const LONGEST_WAIT: Duration = Duration::from_mins(1);

/// `GATEWAY_MESSAGE_CONTENT` and `GATEWAY_MESSAGE_CONTENT_LIMITED`, one of
/// which an application has when it may read what messages say.
const READS_CONTENT: u64 = (1 << 18) | (1 << 19);

/// Text and announcement channels, and the threads in them and in forums.
const TEXT_CHANNELS: [u8; 5] = [0, 5, 10, 11, 12];

/// Ordinary messages and replies. The other kinds are notices, such as one
/// that somebody joined.
const WRITTEN_MESSAGES: [u8; 2] = [0, 19];

pub struct DiscordApi {
    http: reqwest::Client,
    base: Url,
    client: OAuthClient,
    bot_token: String,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    guild: Option<Guild>,
}

#[derive(Deserialize)]
struct Guild {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct User {
    id: String,
    username: String,
    global_name: Option<String>,
    #[serde(default)]
    bot: bool,
}

impl User {
    fn name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
}

#[derive(Deserialize)]
struct Application {
    #[serde(default)]
    flags: u64,
}

#[derive(Deserialize)]
struct Channel {
    id: String,
    #[serde(rename = "type")]
    kind: u8,
    last_message_id: Option<String>,
}

#[derive(Deserialize)]
struct Threads {
    threads: Vec<Channel>,
}

#[derive(Deserialize)]
struct Message {
    id: String,
    #[serde(rename = "type")]
    kind: u8,
    author: User,
    webhook_id: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    timestamp: OffsetDateTime,
    #[serde(default)]
    mentions: Vec<User>,
    #[serde(flatten)]
    said: Said,
    /// The message this one forwards, if it does.
    #[serde(default, rename = "message_snapshots")]
    forwarded: Vec<Snapshot>,
}

#[derive(Deserialize)]
struct Snapshot {
    message: Said,
}

#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    content: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

#[derive(Deserialize)]
struct Attachment {
    filename: String,
}

impl Said {
    /// The text, and the name of each file. Discord's links to files expire,
    /// so they are not kept.
    fn lines(&self) -> impl Iterator<Item = String> {
        let text = self.content.trim();
        (!text.is_empty())
            .then(|| text.to_owned())
            .into_iter()
            .chain(
                self.attachments
                    .iter()
                    .map(|file| format!("[file: {}]", file.filename)),
            )
    }
}

impl Message {
    /// The message as a person wrote it; `None` for what bots and Discord
    /// itself post, and for one without text or files, such as a poll.
    fn written(self) -> Option<ServerMessage> {
        if !WRITTEN_MESSAGES.contains(&self.kind) || self.author.bot || self.webhook_id.is_some() {
            return None;
        }
        let forwarded = self
            .forwarded
            .iter()
            .flat_map(|snapshot| snapshot.message.lines())
            .map(|line| format!("[forwarded] {line}"));
        let mut body = self
            .said
            .lines()
            .chain(forwarded)
            .collect::<Vec<_>>()
            .join("\n")
            // Postgres cannot store NUL in text.
            .replace('\0', "");
        for user in &self.mentions {
            let name = format!("@{}", user.name());
            body = body
                .replace(&format!("<@{}>", user.id), &name)
                .replace(&format!("<@!{}>", user.id), &name);
        }
        (!body.trim().is_empty()).then(|| ServerMessage {
            message_id: self.id,
            author_name: self.author.name().to_owned(),
            author_id: self.author.id,
            body,
            sent_at: self.timestamp,
        })
    }
}

/// The error Discord answers with.
#[derive(Deserialize)]
struct Refusal {
    code: u64,
}

/// A call Discord did not answer as asked.
enum CallError {
    Refused { status: StatusCode, body: String },
    Failed(String),
}

impl CallError {
    /// Whether Discord says the bot has no access to what was asked for:
    /// `Unknown Channel`, `Unknown Guild`, `Missing Access` or `Missing
    /// Permissions`.
    fn no_access(&self) -> bool {
        let Self::Refused { body, .. } = self else {
            return false;
        };
        serde_json::from_str::<Refusal>(body)
            .is_ok_and(|refusal| [10003, 10004, 50001, 50013].contains(&refusal.code))
    }
}

impl From<CallError> for DiscordError {
    fn from(error: CallError) -> Self {
        Self::Failed(match error {
            CallError::Refused { status, body } => format!("answered {status}: {body}"),
            CallError::Failed(reason) => reason,
        })
    }
}

impl From<reqwest::Error> for CallError {
    fn from(error: reqwest::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl DiscordApi {
    /// `http` should carry a request timeout and follow no redirects;
    /// `base` is [`DISCORD`] everywhere but in tests.
    #[must_use]
    pub fn new(http: reqwest::Client, base: Url, client: OAuthClient, bot_token: String) -> Self {
        Self {
            http,
            base,
            client,
            bot_token,
        }
    }

    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("Discord's address has a path")
            .pop_if_empty()
            .extend(["api", "v10"])
            .extend(segments);
        url
    }

    /// Calls the API as the bot, waiting when Discord's rate limit says so.
    async fn call(
        &self,
        method: Method,
        segments: &[&str],
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, CallError> {
        let mut retries = 0;
        loop {
            let response = self
                .http
                .request(method.clone(), self.url(segments))
                .query(query)
                .header("Authorization", format!("Bot {}", self.bot_token))
                .header("User-Agent", USER_AGENT)
                .send()
                .await?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let wait = response
                .headers()
                .get("Retry-After")
                .and_then(|seconds| seconds.to_str().ok()?.parse().ok())
                .map(Duration::from_secs);
            match wait {
                Some(wait)
                    if status == StatusCode::TOO_MANY_REQUESTS
                        && wait <= LONGEST_WAIT
                        && retries < RATE_LIMIT_RETRIES =>
                {
                    retries += 1;
                    tokio::time::sleep(wait).await;
                }
                _ => {
                    let body = response.text().await.unwrap_or_default();
                    return Err(CallError::Refused { status, body });
                }
            }
        }
    }

    async fn get<T: DeserializeOwned>(
        &self,
        segments: &[&str],
        query: &[(&str, &str)],
    ) -> Result<T, CallError> {
        Ok(self
            .call(Method::GET, segments, query)
            .await?
            .json()
            .await?)
    }

    async fn finish(&self, code: String) -> Result<AddedServer, ConnectionError> {
        let failed =
            |what: &str, error: &dyn std::fmt::Display| ConnectionError(format!("{what}: {error}"));
        let response = self
            .http
            .post(self.url(&["oauth2", "token"]))
            .header("User-Agent", USER_AGENT)
            .basic_auth(&self.client.id, Some(&self.client.secret))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", self.client.redirect_url.as_str()),
            ])
            .send()
            .await
            .map_err(|error| failed("the code exchange did not reach Discord", &error))?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            return Err(ConnectionError(format!(
                "Discord refused the code exchange with {status}: {detail}"
            )));
        }
        let granted: Granted = response
            .json()
            .await
            .map_err(|error| failed("Discord's token answer is unreadable", &error))?;
        let guild = granted
            .guild
            .ok_or_else(|| ConnectionError("the bot was added to no server".to_owned()))?;
        let member: User = self
            .http
            .get(self.url(&["users", "@me"]))
            .header("User-Agent", USER_AGENT)
            .bearer_auth(granted.access_token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed("the member's account could not be read", &error))?
            .json()
            .await
            .map_err(|error| failed("the member's account is unreadable", &error))?;
        Ok(AddedServer {
            guild_id: guild.id,
            name: guild.name,
            added_by: member.id,
        })
    }

    async fn readable_channels(
        &self,
        guild_id: &str,
    ) -> Result<Vec<ReadableChannel>, DiscordError> {
        // Without the intent every message comes blank, and reading on
        // would pass them all by for good.
        let application: Application = self.get(&["applications", "@me"], &[]).await?;
        if application.flags & READS_CONTENT == 0 {
            return Err(DiscordError::Failed(
                "the Message Content intent is off in the Developer Portal, so messages have no text"
                    .to_owned(),
            ));
        }
        let of_guild = |error: CallError| {
            if error.no_access() {
                DiscordError::Removed
            } else {
                error.into()
            }
        };
        let mut channels: Vec<Channel> = self
            .get(&["guilds", guild_id, "channels"], &[])
            .await
            .map_err(of_guild)?;
        let active: Threads = self
            .get(&["guilds", guild_id, "threads", "active"], &[])
            .await
            .map_err(of_guild)?;
        channels.extend(active.threads);
        Ok(channels
            .into_iter()
            .filter(|channel| TEXT_CHANNELS.contains(&channel.kind))
            .filter_map(|channel| {
                Some(ReadableChannel {
                    channel_id: channel.id,
                    newest_message: channel.last_message_id?,
                })
            })
            .collect())
    }

    async fn page(
        &self,
        channel_id: &str,
        after: Option<&str>,
    ) -> Result<ChannelPage, DiscordError> {
        // Ids grow with time, so everything follows 0.
        let query = [("limit", PAGE_SIZE), ("after", after.unwrap_or("0"))];
        let messages: Vec<Message> = match self
            .get(&["channels", channel_id, "messages"], &query)
            .await
        {
            Ok(messages) => messages,
            // Discord lists channels the bot is kept out of, too.
            Err(error) if error.no_access() => {
                tracing::debug!(channel_id, "a Discord channel is closed to the bot");
                Vec::new()
            }
            Err(error) => return Err(error.into()),
        };
        Ok(ChannelPage {
            // Newest first, as Discord lists them.
            last_read: messages.first().map(|message| message.id.clone()),
            messages: messages.into_iter().filter_map(Message::written).collect(),
        })
    }
}

impl DiscordBot for DiscordApi {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        let csrf_state = CsrfToken::new_random().secret().clone();
        let mut redirect_url = self
            .base
            .join("oauth2/authorize")
            .expect("the path is a constant");
        redirect_url
            .query_pairs_mut()
            .append_pair("client_id", &self.client.id)
            .append_pair("redirect_uri", self.client.redirect_url.as_str())
            .append_pair("response_type", "code")
            .append_pair("scope", "bot identify")
            .append_pair("permissions", PERMISSIONS)
            .append_pair("state", &csrf_state);
        Ok(ConnectionStart {
            redirect_url,
            csrf_state,
            secret: String::new(),
        })
    }

    fn finish_connection(&self, code: String) -> AddedServerFuture<'_> {
        Box::pin(self.finish(code))
    }

    fn channels(&self, guild_id: String) -> DiscordFuture<'_, Vec<ReadableChannel>> {
        Box::pin(async move { self.readable_channels(&guild_id).await })
    }

    fn messages(
        &self,
        channel_id: String,
        after: Option<String>,
    ) -> DiscordFuture<'_, ChannelPage> {
        Box::pin(async move { self.page(&channel_id, after.as_deref()).await })
    }

    fn leave(&self, guild_id: String) -> DiscordFuture<'_, ()> {
        Box::pin(async move {
            match self
                .call(Method::DELETE, &["users", "@me", "guilds", &guild_id], &[])
                .await
            {
                Ok(_) => Ok(()),
                Err(error) if error.no_access() => Err(DiscordError::Removed),
                Err(error) => Err(error.into()),
            }
        })
    }
}
