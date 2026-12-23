//! Composition root of the video worker.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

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
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Do the server's video jobs until stopped.
    Run,
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Insecure(#[from] InsecureServer),
    #[error("HTTP client: {0}")]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Server(#[from] ServerError),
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
