//! Composition root of the video worker.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use campaigen_worker::AddError;
use campaigen_worker::library::Library;
use campaigen_worker::server::{InsecureServer, Server, ServerError};
use campaigen_worker::tools::InstalledTools;
use clap::{Parser, Subcommand};
use url::Url;

#[derive(Parser)]
#[command(about = "Campaigen video worker")]
struct Cli {
    /// The Campaigen server's address.
    #[arg(long, env = "CAMPAIGEN_SERVER")]
    server: Url,
    /// The token the Videos page showed when this worker was added.
    #[arg(long, env = "CAMPAIGEN_WORKER_TOKEN", hide_env_values = true)]
    token: String,
    #[arg(long, env = "FFMPEG", default_value = "ffmpeg")]
    ffmpeg: PathBuf,
    #[arg(long, env = "FFPROBE", default_value = "ffprobe")]
    ffprobe: PathBuf,
    /// The command line program of whisper.cpp.
    #[arg(long, env = "WHISPER_CLI", default_value = "whisper-cli")]
    whisper: PathBuf,
    /// The folder the worker remembers in where the videos are; its own
    /// folder among the user's application data unless given.
    #[arg(long, env = "CAMPAIGEN_WORKER_DIR")]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Do the server's video jobs until stopped.
    Run,
    /// Register a video on this computer. The file stays where it is.
    Add {
        file: PathBuf,
        /// The name of the brand the video is about.
        #[arg(long)]
        brand: String,
    },
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Insecure(#[from] InsecureServer),
    #[error("HTTP client: {0}")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error(transparent)]
    Add(#[from] AddError),
    #[error("no folder for application data is known; name one with CAMPAIGEN_WORKER_DIR")]
    NoFolder,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt::init();
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "campaigen-worker stopped");
            ExitCode::FAILURE
        }
    }
}

/// The worker's own folder where the system keeps applications' data.
fn own_folder() -> Option<PathBuf> {
    let data = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        match std::env::var_os("XDG_DATA_HOME") {
            Some(data) => PathBuf::from(data),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".local/share"),
        }
    };
    Some(data.join("campaigen-worker"))
}

async fn run(cli: Cli) -> Result<(), CliError> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let server = Server::new(http, cli.server, cli.token)?;
    let tools = InstalledTools {
        ffmpeg: cli.ffmpeg,
        ffprobe: cli.ffprobe,
        whisper: cli.whisper,
    };
    match cli.command {
        Command::Add { file, brand } => {
            let folder = cli.dir.or_else(own_folder).ok_or(CliError::NoFolder)?;
            let library = Library::new(&folder);
            let id =
                campaigen_worker::add(&server, &library, &tools.ffprobe, &file, &brand).await?;
            tracing::info!(%id, file = %file.display(), "the video is registered");
            Ok(())
        }
        Command::Run => {
            tracing::info!("waiting for jobs");
            tokio::select! {
                refused = campaigen_worker::work(&server, &tools) => Err(refused.into()),
                stopped = tokio::signal::ctrl_c() => {
                    stopped.expect("installing the Ctrl+C handler succeeds");
                    Ok(())
                }
            }
        }
    }
}
