//! Composition root: parses configuration and wires the server's modules to
//! the real database and identity provider.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use campaigen_server::accounts::{self, Email};
use campaigen_server::app::{self, AppState};
use campaigen_server::auth::google::GoogleIdentityProvider;
use campaigen_server::channels::mail::NoMailProvider;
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
    Serve(ServeArgs),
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
}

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
        Command::Serve(args) => serve(db, args).await,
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
        args.google_client_id,
        args.google_client_secret,
        args.public_url.join("/auth/callback")?,
    )
    .await?;
    let state = AppState {
        db,
        identity: Arc::new(identity),
        mail: Arc::new(NoMailProvider),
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
