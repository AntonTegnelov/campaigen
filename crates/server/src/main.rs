//! Composition root: parses configuration and wires the server's modules to
//! the real database and identity provider.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use campaigen_server::accounts::{self, Email};
use campaigen_server::ads::google_ads::{GoogleAds, GoogleAdsEndpoints};
use campaigen_server::ads::{AdPlatform, NoAdPlatform, spend};
use campaigen_server::agents::PlanningAgent;
use campaigen_server::agents::claude::ClaudeAgent;
use campaigen_server::agents::run;
use campaigen_server::app::{self, AppState};
use campaigen_server::auth::google::GoogleIdentityProvider;
use campaigen_server::channels::discord_api::{DISCORD, DiscordApi};
use campaigen_server::channels::discord_servers::{self, DiscordBot, NoDiscordBot};
use campaigen_server::channels::google::{GmailProvider, GoogleEndpoints};
use campaigen_server::channels::grant::{GrantKey, InvalidGrantKey, OAuthClient};
use campaigen_server::channels::helix::{HelixProvider, TwitchEndpoints};
use campaigen_server::channels::mail::{self, MailProvider, NoMailProvider};
use campaigen_server::channels::twitch::{self, NoTwitchProvider, TwitchProvider};
use campaigen_server::clips::checks::{self, ClipReviewer};
use campaigen_server::clips::{self, ytdlp::YtDlp};
use campaigen_server::discovery::helix::HelixDirectory;
use campaigen_server::discovery::scanning;
use campaigen_server::discovery::youtube::{YOUTUBE_API, YouTubeDirectory};
use campaigen_server::discovery::{NoStreamDirectory, StreamDirectory, sampling};
use campaigen_server::storage::ObjectStore;
use campaigen_server::storage::local::LocalDirectory;
use campaigen_server::video::cuts::{self, CutFinder};
use campaigen_server::video::moments::{self, FootageReader};
use campaigen_server::video::plans::{self, StoryEditor};
use campaigen_server::video::uploads;
use clap::{Parser, Subcommand};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use url::Url;

#[derive(Parser)]
#[command(about = "Campaigen server")]
struct Cli {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API and the web app.
    Serve(Box<ServeArgs>),
    /// Create an organisation.
    CreateOrganisation { name: String },
    /// Give the person with this email access to an organisation.
    AddMember { organisation: String, email: String },
}

#[derive(clap::Args)]
struct ServeArgs {
    #[arg(long, env = "BIND_ADDR", default_value = "0.0.0.0:8080")]
    bind: SocketAddr,
    /// The URL browsers reach this server at.
    #[arg(long, env = "PUBLIC_URL")]
    public_url: Url,
    /// The built web app.
    #[arg(long, env = "WEB_DIR", default_value = "web/build")]
    web_dir: PathBuf,
    #[arg(long, env = "GOOGLE_CLIENT_ID")]
    google_client_id: String,
    #[arg(long, env = "GOOGLE_CLIENT_SECRET", hide_env_values = true)]
    google_client_secret: String,
    /// 32 random bytes in base64 that the tokens of connected accounts
    /// (Gmail, Twitch, Google Ads) are sealed with. Without it, no account can be
    /// connected or reached.
    #[arg(long, env = "GRANT_KEY", hide_env_values = true)]
    grant_key: Option<String>,
    /// The Twitch application whispers are sent through. Without it, or
    /// without the grant key, no Twitch account can be connected.
    #[arg(long, env = "TWITCH_CLIENT_ID")]
    twitch_client_id: Option<String>,
    #[arg(long, env = "TWITCH_CLIENT_SECRET", hide_env_values = true)]
    twitch_client_secret: Option<String>,
    /// The Discord application whose bot reads the servers shared with
    /// contacts. Without all three, no server can be connected or read.
    #[arg(long, env = "DISCORD_CLIENT_ID")]
    discord_client_id: Option<String>,
    #[arg(long, env = "DISCORD_CLIENT_SECRET", hide_env_values = true)]
    discord_client_secret: Option<String>,
    #[arg(long, env = "DISCORD_BOT_TOKEN", hide_env_values = true)]
    discord_bot_token: Option<String>,
    /// The Claude API key. Without it, the daily planning run drafts no
    /// messages, and no cuts are found in videos.
    #[arg(long, env = "ANTHROPIC_API_KEY", hide_env_values = true)]
    anthropic_api_key: Option<String>,
    /// The YouTube Data API key discovery searches YouTube with. Without
    /// it, YouTube is not scanned.
    #[arg(long, env = "YOUTUBE_API_KEY", hide_env_values = true)]
    youtube_api_key: Option<String>,
    /// The directory kept files, such as evidence clips, are stored in.
    #[arg(long, env = "OBJECT_DIR", default_value = "objects")]
    object_dir: PathBuf,
    /// The yt-dlp program that clips past broadcasts, with ffmpeg beside
    /// it. Without it, the clips of confirmed deliverables wait.
    #[arg(long, env = "YT_DLP")]
    yt_dlp: Option<PathBuf>,
}

/// How long the server waits between rounds of syncing every mailbox.
const MAIL_SYNC_PERIOD: std::time::Duration = std::time::Duration::from_mins(5);

/// How long the server waits between rounds of reading every Discord
/// server.
const DISCORD_READ_PERIOD: std::time::Duration = std::time::Duration::from_mins(5);

/// How often the server starts listening on Twitch accounts it does not
/// listen on: newly connected ones, and ones whose connection ended.
const WHISPER_LISTEN_PERIOD: std::time::Duration = std::time::Duration::from_mins(1);

/// How often the server checks whether an organisation's daily planning
/// run is due.
const PLANNING_CHECK_PERIOD: std::time::Duration = std::time::Duration::from_mins(15);

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("migration: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error(transparent)]
    Accounts(#[from] accounts::AccountsError),
    #[error(transparent)]
    InvalidEmail(#[from] accounts::InvalidEmail),
    #[error(transparent)]
    SignIn(#[from] campaigen_server::auth::SignInError),
    #[error("invalid public URL: {0}")]
    PublicUrl(#[from] url::ParseError),
    #[error("server: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    GrantKey(#[from] InvalidGrantKey),
    #[error("HTTP client: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Claude API client: {0}")]
    Claude(#[from] anthropic::ConfigError),
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "campaigen-server failed");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), CliError> {
    let db = PgPoolOptions::new().connect(&cli.database_url).await?;
    sqlx::migrate!().run(&db).await?;
    match cli.command {
        Command::Serve(args) => serve(db, *args).await,
        Command::CreateOrganisation { name } => {
            let organisation = accounts::create_organisation(&db, &name).await?;
            tracing::info!(id = %organisation.id, name = organisation.name, "organisation created");
            Ok(())
        }
        Command::AddMember {
            organisation,
            email,
        } => {
            accounts::add_member(&db, &organisation, &Email::parse(&email)?).await?;
            tracing::info!(organisation, email, "member added");
            Ok(())
        }
    }
}

async fn serve(db: PgPool, args: ServeArgs) -> Result<(), CliError> {
    let identity = GoogleIdentityProvider::discover(
        args.google_client_id.clone(),
        args.google_client_secret.clone(),
        args.public_url.join("/auth/callback")?,
    )
    .await?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let directory = stream_directory(&http, &args);
    if let Some(directory) = &directory {
        tokio::spawn(sampling::keep_sampling(db.clone(), Arc::clone(directory)));
    }
    start_youtube_scanning(&db, &http, args.youtube_api_key.clone());
    let store: Arc<dyn ObjectStore> = Arc::new(LocalDirectory::new(args.object_dir.clone()));
    start_clipping(&db, &store, args.yt_dlp.clone());
    let deleting = uploads::keep_deleting_dropped(db.clone(), Arc::clone(&store));
    tokio::spawn(deleting);
    let ads = ad_platform(&db, &http, &args)?;
    let discord = discord_bot(&db, &http, &args)?;
    let twitch = twitch_provider(&db, &http, &args)?;
    let mail: Arc<dyn MailProvider> = if let Some(key) = &args.grant_key {
        let client = OAuthClient {
            id: args.google_client_id,
            secret: args.google_client_secret,
            redirect_url: args.public_url.join("/mail/callback")?,
        };
        let gmail: Arc<dyn MailProvider> = Arc::new(GmailProvider::new(
            http,
            GoogleEndpoints::google(),
            client,
            GrantKey::from_base64(key)?,
        ));
        tokio::spawn(mail::keep_mailboxes_synced(
            db.clone(),
            Arc::clone(&gmail),
            MAIL_SYNC_PERIOD,
        ));
        gmail
    } else {
        tracing::warn!("GRANT_KEY is not set: no mailbox can be connected");
        Arc::new(NoMailProvider)
    };
    let agent = claude_agent(args.anthropic_api_key)?;
    let has_language_model = start_reading_videos(&db, agent.as_ref());
    tokio::spawn(run::keep_planning_daily(
        db.clone(),
        agent.map(|agent| agent as Arc<dyn PlanningAgent>),
        PLANNING_CHECK_PERIOD,
    ));
    let state = AppState {
        db,
        identity: Arc::new(identity),
        mail,
        twitch,
        discord,
        directory: directory.unwrap_or_else(|| Arc::new(NoStreamDirectory)),
        ads,
        has_language_model,
        store,
        secure_cookies: args.public_url.scheme() == "https",
    };
    let listener = tokio::net::TcpListener::bind(args.bind).await?;
    tracing::info!(bind = %args.bind, "serving");
    axum::serve(listener, app::router(state, &args.web_dir))
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c()
                .await
                .expect("installing the Ctrl+C handler succeeds");
        })
        .await?;
    Ok(())
}

/// Twitch's directory for discovery, when the server has a Twitch
/// application.
fn stream_directory(http: &reqwest::Client, args: &ServeArgs) -> Option<Arc<dyn StreamDirectory>> {
    if let (Some(id), Some(secret)) = (&args.twitch_client_id, &args.twitch_client_secret) {
        Some(Arc::new(HelixDirectory::new(
            http.clone(),
            TwitchEndpoints::twitch(),
            id.clone(),
            secret.clone(),
        )))
    } else {
        tracing::warn!(
            "TWITCH_CLIENT_ID or TWITCH_CLIENT_SECRET is not set: discovery cannot search Twitch, and no viewers are sampled"
        );
        None
    }
}

/// Twitch, whose accounts whispers are sent from, when the server has a
/// Twitch application and a grant key. The whispers they receive are then
/// kept.
fn twitch_provider(
    db: &PgPool,
    http: &reqwest::Client,
    args: &ServeArgs,
) -> Result<Arc<dyn TwitchProvider>, CliError> {
    let (Some(key), Some(id), Some(secret)) = (
        &args.grant_key,
        &args.twitch_client_id,
        &args.twitch_client_secret,
    ) else {
        tracing::warn!(
            "GRANT_KEY, TWITCH_CLIENT_ID or TWITCH_CLIENT_SECRET is not set: no Twitch account can be connected"
        );
        return Ok(Arc::new(NoTwitchProvider));
    };
    let helix: Arc<dyn TwitchProvider> = Arc::new(HelixProvider::new(
        http.clone(),
        TwitchEndpoints::twitch(),
        OAuthClient {
            id: id.clone(),
            secret: secret.clone(),
            redirect_url: args.public_url.join("/twitch/callback")?,
        },
        GrantKey::from_base64(key)?,
    ));
    tokio::spawn(twitch::keep_whispers_received(
        db.clone(),
        Arc::clone(&helix),
        WHISPER_LISTEN_PERIOD,
    ));
    Ok(helix)
}

/// The bot in the Discord servers shared with contacts, when the server has
/// a Discord application. The servers are then kept read.
fn discord_bot(
    db: &PgPool,
    http: &reqwest::Client,
    args: &ServeArgs,
) -> Result<Arc<dyn DiscordBot>, CliError> {
    let (Some(id), Some(secret), Some(token)) = (
        &args.discord_client_id,
        &args.discord_client_secret,
        &args.discord_bot_token,
    ) else {
        tracing::warn!(
            "DISCORD_CLIENT_ID, DISCORD_CLIENT_SECRET or DISCORD_BOT_TOKEN is not set: no Discord server can be connected"
        );
        return Ok(Arc::new(NoDiscordBot));
    };
    let bot: Arc<dyn DiscordBot> = Arc::new(DiscordApi::new(
        http.clone(),
        Url::parse(DISCORD).expect("Discord's address is valid"),
        OAuthClient {
            id: id.clone(),
            secret: secret.clone(),
            redirect_url: args.public_url.join("/discord/callback")?,
        },
        token.clone(),
    ));
    tokio::spawn(discord_servers::keep_servers_read(
        db.clone(),
        Arc::clone(&bot),
        DISCORD_READ_PERIOD,
    ));
    Ok(bot)
}

/// Google Ads, through the OAuth client members sign in with, when the
/// server has a grant key. Its accounts' spend is then kept read.
fn ad_platform(
    db: &PgPool,
    http: &reqwest::Client,
    args: &ServeArgs,
) -> Result<Arc<dyn AdPlatform>, CliError> {
    let Some(key) = &args.grant_key else {
        tracing::warn!("GRANT_KEY is not set: no Google Ads account can be connected");
        return Ok(Arc::new(NoAdPlatform));
    };
    let google: Arc<dyn AdPlatform> = Arc::new(GoogleAds::new(
        http.clone(),
        GoogleAdsEndpoints::google(),
        OAuthClient {
            id: args.google_client_id.clone(),
            secret: args.google_client_secret.clone(),
            redirect_url: args.public_url.join("/ads/callback")?,
        },
        GrantKey::from_base64(key)?,
    ));
    tokio::spawn(spend::keep_spend_read(db.clone(), Arc::clone(&google)));
    Ok(google)
}

/// Scans YouTube once a day, when the server has a YouTube Data API key.
fn start_youtube_scanning(db: &PgPool, http: &reqwest::Client, api_key: Option<String>) {
    if let Some(key) = api_key {
        let directory = YouTubeDirectory::new(
            http.clone(),
            Url::parse(YOUTUBE_API).expect("the YouTube API's URL is valid"),
            key,
        );
        tokio::spawn(scanning::keep_scanning(db.clone(), Arc::new(directory)));
    } else {
        tracing::warn!("YOUTUBE_API_KEY is not set: discovery does not scan YouTube");
    }
}

/// Clips the evidence of confirmed deliverables, when the server has
/// yt-dlp.
fn start_clipping(db: &PgPool, store: &Arc<dyn ObjectStore>, yt_dlp: Option<PathBuf>) {
    if let Some(program) = yt_dlp {
        tokio::spawn(clips::keep_clipping(
            db.clone(),
            Arc::new(YtDlp::new(program, clips::CLIP_TIMEOUT)),
            Arc::clone(store),
            std::env::temp_dir().join("campaigen-clips"),
        ));
    } else {
        tracing::warn!("YT_DLP is not set: the evidence of confirmed deliverables is not clipped");
    }
}

/// Finds the cuts, checks the clips, goes through the footage and plans the
/// stories members ask for, when the server has a language model. Returns whether it does.
fn start_reading_videos(db: &PgPool, agent: Option<&Arc<ClaudeAgent>>) -> bool {
    let Some(agent) = agent else {
        return false;
    };
    let finder: Arc<dyn CutFinder> = Arc::<ClaudeAgent>::clone(agent);
    tokio::spawn(cuts::keep_searching(db.clone(), finder));
    let reviewer: Arc<dyn ClipReviewer> = Arc::<ClaudeAgent>::clone(agent);
    tokio::spawn(checks::keep_checking(db.clone(), reviewer));
    let reader: Arc<dyn FootageReader> = Arc::<ClaudeAgent>::clone(agent);
    tokio::spawn(moments::keep_searching(db.clone(), reader));
    let editor: Arc<dyn StoryEditor> = Arc::<ClaudeAgent>::clone(agent);
    tokio::spawn(plans::keep_planning(db.clone(), editor));
    true
}

/// The language model that drafts messages, finds cuts and checks clips, when the server
/// has a Claude API key.
fn claude_agent(api_key: Option<String>) -> Result<Option<Arc<ClaudeAgent>>, CliError> {
    Ok(if let Some(key) = api_key {
        Some(Arc::new(ClaudeAgent::new(
            key,
            anthropic::Client::DEFAULT_BASE_URL,
        )?))
    } else {
        tracing::warn!(
            "ANTHROPIC_API_KEY is not set: the daily planning run drafts no messages, no cuts are found in videos, no clips are checked, and no stories are planned"
        );
        None
    })
}
