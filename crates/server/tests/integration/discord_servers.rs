//! Discord servers shared with a contact, read by a bot into the contact's
//! conversation.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::support::{Member, Providers, Response, cookie_value};
use axum::http::StatusCode;
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::channels::discord_servers::{
    AddedServer, AddedServerFuture, ChannelPage, DiscordBot, DiscordError, DiscordFuture,
    ReadRound, ReadableChannel, ServerMessage, read_servers,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use url::Url;

const PARABEL: &str = "Parabel Game Studio";
const COOKIE: &str = "campaigen_discord_connection";
const ANTON: &str = "501";

/// The channels of a server by name, with their messages.
type Channels = Vec<(String, Vec<ServerMessage>)>;

/// Discord as the bot sees it. Consent adds the bot to the server named by
/// the code, for a member whose account is [`ANTON`].
#[derive(Default)]
struct FakeDiscord {
    /// The messages of each channel, by server and channel.
    servers: Mutex<HashMap<String, Channels>>,
    /// A channel whose reading fails once, after its first page.
    failing_after_a_page: Mutex<Option<String>>,
    pages_read: Mutex<usize>,
}

/// Small, so a few messages take several pages.
const PAGE: usize = 2;

impl FakeDiscord {
    fn write(&self, guild: &str, channel: &str, author: (&str, &str), id: i64, body: &str) {
        let mut servers = self.servers.lock().unwrap();
        let channels = servers.entry(guild.to_owned()).or_default();
        let message = ServerMessage {
            message_id: id.to_string(),
            author_id: author.0.to_owned(),
            author_name: author.1.to_owned(),
            body: body.to_owned(),
            sent_at: OffsetDateTime::from_unix_timestamp(1_790_000_000 + id).unwrap(),
        };
        match channels.iter_mut().find(|(name, _)| name == channel) {
            Some((_, messages)) => messages.push(message),
            None => channels.push((channel.to_owned(), vec![message])),
        }
    }
}

struct Bot(Arc<FakeDiscord>);

impl DiscordBot for Bot {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Ok(ConnectionStart {
            redirect_url: Url::parse("https://discord.test/consent").unwrap(),
            csrf_state: "discord-state".to_owned(),
            secret: String::new(),
        })
    }

    fn finish_connection(&self, code: String) -> AddedServerFuture<'_> {
        Box::pin(async move {
            self.0
                .servers
                .lock()
                .unwrap()
                .entry(code.clone())
                .or_default();
            Ok(AddedServer {
                name: format!("Server {code}"),
                guild_id: code,
                added_by: ANTON.to_owned(),
            })
        })
    }

    fn channels(&self, guild_id: String) -> DiscordFuture<'_, Vec<ReadableChannel>> {
        Box::pin(async move {
            let servers = self.0.servers.lock().unwrap();
            let channels = servers.get(&guild_id).ok_or(DiscordError::Removed)?;
            Ok(channels
                .iter()
                .map(|(channel_id, messages)| ReadableChannel {
                    channel_id: channel_id.clone(),
                    newest_message: messages.last().unwrap().message_id.clone(),
                })
                .collect())
        })
    }

    fn messages(
        &self,
        channel_id: String,
        after: Option<String>,
    ) -> DiscordFuture<'_, ChannelPage> {
        Box::pin(async move {
            if after.is_some() {
                let mut failing = self.0.failing_after_a_page.lock().unwrap();
                if failing.as_ref() == Some(&channel_id) {
                    *failing = None;
                    return Err(DiscordError::Failed("answered 500".to_owned()));
                }
            }
            *self.0.pages_read.lock().unwrap() += 1;
            let after: i64 = after.map_or(0, |id| id.parse().unwrap());
            let servers = self.0.servers.lock().unwrap();
            let messages: Vec<ServerMessage> = servers
                .values()
                .flatten()
                .filter(|(name, _)| *name == channel_id)
                .flat_map(|(_, messages)| messages)
                .filter(|message| message.message_id.parse::<i64>().unwrap() > after)
                .take(PAGE)
                .cloned()
                .collect();
            Ok(ChannelPage {
                last_read: messages.last().map(|message| message.message_id.clone()),
                messages,
            })
        })
    }

    fn leave(&self, guild_id: String) -> DiscordFuture<'_, ()> {
        Box::pin(async move {
            self.0.servers.lock().unwrap().remove(&guild_id);
            Ok(())
        })
    }
}

struct Studio {
    db: PgPool,
    discord: Arc<FakeDiscord>,
    member: Member,
    parabel: String,
}

const YARA: (&str, &str) = ("701", "Yara");
const WE: (&str, &str) = (ANTON, "Anton");
const COLLEAGUE: (&str, &str) = ("502", "Mika");

impl Studio {
    async fn new(db: PgPool) -> Self {
        let discord = Arc::new(FakeDiscord::default());
        let providers = Providers {
            discord: Arc::new(Bot(Arc::clone(&discord))),
            ..Providers::default()
        };
        let member = Member::with_providers(&db, &[PARABEL, "Norclin"], providers).await;
        let parabel = member.organisation(PARABEL).await;
        Self {
            db,
            discord,
            member,
            parabel,
        }
    }

    async fn contact(&self, name: &str) -> String {
        let input = json!({
            "kind": "company", "name": name, "notes": "", "pipeline_stage": "negotiating",
            "identities": []
        });
        let created = self
            .member
            .call("POST", &format!("{}/parties", self.parabel), Some(input))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
        created.body["id"].as_str().unwrap().to_owned()
    }

    /// Goes through the consent for the server `guild` from the contact's
    /// page; returns where the browser ends.
    async fn add_server(&self, party: &str, guild: &str) -> String {
        let organisation_id = self.parabel.rsplit('/').next().unwrap();
        let start = self
            .member
            .navigate(&format!("/discord/connect/{organisation_id}/{party}"), &[])
            .await;
        let state = cookie_value(&start, COOKIE).unwrap();
        self.member
            .navigate(
                &format!("/discord/callback?state={state}&code={guild}&guild_id={guild}"),
                &[(COOKIE, &state)],
            )
            .await
            .location
            .unwrap()
    }

    async fn read(&self) -> ReadRound {
        read_servers(&self.db, &Bot(Arc::clone(&self.discord)))
            .await
            .unwrap()
    }

    async fn get(&self, path: &str) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}{path}", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body
    }

    async fn servers(&self, party: &str) -> Value {
        self.get(&format!("/parties/{party}/discord-servers")).await
    }

    /// The conversation oldest first, as direction and text.
    async fn conversation(&self, party: &str) -> Vec<(String, String)> {
        lines(&self.get(&format!("/parties/{party}/messages")).await)
    }

    async fn set_ours(&self, server: &Value, user_id: &str, is_ours: bool) -> Response {
        let id = server["id"].as_str().unwrap();
        self.member
            .call(
                "PUT",
                &format!("{}/discord-servers/{id}/people/{user_id}", self.parabel),
                Some(json!({ "is_ours": is_ours })),
            )
            .await
    }
}

fn lines(messages: &Value) -> Vec<(String, String)> {
    let text = |message: &Value, field: &str| message[field].as_str().unwrap().to_owned();
    messages
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .map(|message| (text(message, "direction"), text(message, "body")))
        .collect()
}

fn line(direction: &str, body: &str) -> (String, String) {
    (direction.to_owned(), body.to_owned())
}

#[sqlx::test]
async fn what_is_written_in_a_contacts_server_joins_its_conversation(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara Plays AB").await;
    let other = studio.contact("Other").await;

    let back = studio.add_server(&yara, "g1").await;
    studio
        .discord
        .write("g1", "general", YARA, 1, "Got a key for the demo?");
    studio.discord.write("g1", "general", WE, 2, "Sure!");
    studio
        .discord
        .write("g1", "contracts", YARA, 3, "I signed the papers.");
    let round = studio.read().await;

    let organisation_id = studio.parabel.rsplit('/').next().unwrap();
    assert_eq!(
        back,
        format!("/o/{organisation_id}/contacts/{yara}?discord=connected")
    );
    assert_eq!((round.read, round.failed, round.new_messages), (1, 0, 3));
    let messages = studio.get(&format!("/parties/{yara}/messages")).await;
    assert_eq!(
        lines(&messages),
        [
            line("inbound", "Got a key for the demo?"),
            line("outbound", "Sure!"),
            line("inbound", "I signed the papers.")
        ]
    );
    assert_eq!(messages[0]["channel"], "discord");
    assert_eq!(
        messages[0]["source"],
        json!({ "kind": "discord_server", "server": "Server g1", "author": "Yara" })
    );
    assert_eq!(studio.conversation(&other).await, []);
    let found = studio
        .member
        .call(
            "POST",
            &format!("{}/contacts/search", studio.parabel),
            Some(json!({ "text": "papers" })),
        )
        .await;
    assert_eq!(found.body[0]["party_id"], yara.as_str(), "{}", found.body);
    let servers = studio.servers(&yara).await;
    assert_eq!(servers[0]["name"], "Server g1");
    assert!(servers[0]["read_at"].is_string());
    assert_eq!(
        servers[0]["people"],
        json!([
            { "user_id": ANTON, "name": "Anton", "is_ours": true },
            { "user_id": "701", "name": "Yara", "is_ours": false }
        ])
    );
}

#[sqlx::test]
async fn a_reading_cut_short_goes_on_where_it_stopped(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    studio.add_server(&yara, "g1").await;
    for id in 1..=5 {
        studio
            .discord
            .write("g1", "general", YARA, id, &format!("message {id}"));
    }
    *studio.discord.failing_after_a_page.lock().unwrap() = Some("general".to_owned());

    let first = studio.read().await;
    let unread = studio.servers(&yara).await;
    let second = studio.read().await;
    let pages = *studio.discord.pages_read.lock().unwrap();
    let third = studio.read().await;

    assert_eq!(
        (first.failed, unread[0]["read_at"].clone()),
        (1, Value::Null)
    );
    assert_eq!((second.read, second.new_messages), (1, 3));
    assert_eq!(pages, 3);
    assert_eq!((third.read, third.new_messages), (1, 0));
    assert_eq!(*studio.discord.pages_read.lock().unwrap(), pages);
    let bodies: Vec<String> = studio
        .conversation(&yara)
        .await
        .into_iter()
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        bodies,
        [
            "message 1",
            "message 2",
            "message 3",
            "message 4",
            "message 5"
        ]
    );
}

#[sqlx::test]
async fn a_colleague_marked_as_ours_writes_to_the_contact(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    studio.add_server(&yara, "g1").await;
    studio.discord.write("g1", "general", YARA, 1, "Hello?");
    studio
        .discord
        .write("g1", "general", COLLEAGUE, 2, "Hi Yara!");
    studio.read().await;
    let server = studio.servers(&yara).await[0].clone();
    let waiting = studio.get("/attention").await["unanswered"].clone();

    let marked = studio.set_ours(&server, COLLEAGUE.0, true).await;
    let answered = studio.get("/attention").await["unanswered"].clone();
    let unmarked = studio.set_ours(&server, COLLEAGUE.0, false).await;

    assert_eq!(waiting.as_array().unwrap().len(), 1);
    assert_eq!(answered, json!([]));
    assert_eq!(marked.status, StatusCode::OK, "{}", marked.body);
    assert_eq!(
        lines(&marked.body["messages"]),
        [line("inbound", "Hello?"), line("outbound", "Hi Yara!")]
    );
    assert_eq!(marked.body["servers"][0]["people"][0]["is_ours"], true);
    assert_eq!(
        lines(&unmarked.body["messages"])[1],
        line("inbound", "Hi Yara!")
    );
    let stranger = studio.set_ours(&server, "999", true).await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_server_the_bot_was_removed_from_is_left_out_until_it_is_added_again(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    let other = studio.contact("Other").await;
    studio.add_server(&yara, "g1").await;
    studio.add_server(&other, "g2").await;
    studio.discord.write("g1", "general", YARA, 1, "Hello?");
    studio.discord.write("g2", "lobby", YARA, 2, "Hi there");
    studio.read().await;
    let kicked = studio.discord.servers.lock().unwrap().remove("g1").unwrap();

    let round = studio.read().await;
    let removed = studio.servers(&yara).await;
    let next = studio.read().await;
    studio.add_server(&yara, "g1").await;
    studio
        .discord
        .servers
        .lock()
        .unwrap()
        .insert("g1".to_owned(), kicked);
    studio.discord.write("g1", "general", YARA, 3, "Back again");
    let again = studio.read().await;

    assert_eq!((round.read, round.failed), (1, 1));
    assert_eq!(removed[0]["removed"], true);
    assert_eq!((next.read, next.failed), (1, 0));
    assert_eq!((again.read, again.new_messages), (2, 1));
    let servers = studio.servers(&yara).await;
    assert_eq!(servers.as_array().unwrap().len(), 1);
    assert_eq!(servers[0]["removed"], false);
    assert_eq!(studio.conversation(&yara).await.len(), 2);
}

#[sqlx::test]
async fn a_server_belongs_to_one_contact(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    let other = studio.contact("Other").await;
    studio.add_server(&yara, "g1").await;

    let back = studio.add_server(&other, "g1").await;

    assert!(back.ends_with(&format!("{other}?discord=failed")), "{back}");
    assert_eq!(studio.servers(&other).await, json!([]));
    assert_eq!(studio.servers(&yara).await.as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn disconnecting_a_server_takes_the_bot_out_and_deletes_what_it_read(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    studio.add_server(&yara, "g1").await;
    studio.discord.write("g1", "general", YARA, 1, "Hello?");
    studio.read().await;
    let id = studio.servers(&yara).await[0]["id"].clone();
    let id = id.as_str().unwrap();
    let norclin = studio.member.organisation("Norclin").await;

    let elsewhere = studio
        .member
        .call("DELETE", &format!("{norclin}/discord-servers/{id}"), None)
        .await;
    let gone = studio
        .member
        .call(
            "DELETE",
            &format!("{}/discord-servers/{id}", studio.parabel),
            None,
        )
        .await;

    assert_eq!(elsewhere.status, StatusCode::NOT_FOUND);
    assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
    assert_eq!(gone.body, json!({ "servers": [], "messages": [] }));
    assert!(studio.discord.servers.lock().unwrap().is_empty());
}

#[sqlx::test]
async fn a_server_is_connected_only_to_a_contact_of_the_organisation(db: PgPool) {
    let studio = Studio::new(db).await;
    let yara = studio.contact("Yara").await;
    let norclin = studio.member.organisation("Norclin").await;
    let norclin_id = norclin.rsplit('/').next().unwrap();

    let start = studio
        .member
        .navigate(&format!("/discord/connect/{norclin_id}/{yara}"), &[])
        .await;

    assert_eq!(start.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_server_without_a_discord_application_says_connecting_is_unavailable(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();
    let party = uuid::Uuid::new_v4();

    let start = member
        .navigate(&format!("/discord/connect/{organisation_id}/{party}"), &[])
        .await;

    assert_eq!(
        start.location,
        Some(format!(
            "/o/{organisation_id}/contacts/{party}?discord=unavailable"
        ))
    );
}
