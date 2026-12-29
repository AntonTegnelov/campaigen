//! The Campaigen server, as the worker talks to it.

use std::path::Path;
use std::time::Duration;

use campaigen_worker_api::{
    CLAIM_PATH, ClaimedJob, NewSource, RegisteredSource, Rejection, Report, SOURCES_PATH,
    report_path,
};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::{RequestBuilder, Response, StatusCode};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use url::{Host, Url};
use uuid::Uuid;

use crate::programs::kept_here;

/// How long fetching a clip or uploading a short may take.
const FILE_TIMEOUT: Duration = Duration::from_hours(1);

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// The token is not, or no longer, a worker's.
    #[error("the server does not accept this worker's token")]
    Refused,
    /// The job was given to another claim, or has ended.
    #[error("the worker does not hold this job any more")]
    ClaimLost,
    /// What was sent is not acceptable, for the reason the server gives.
    #[error("{0}")]
    Rejected(String),
    #[error("the server was not reached: {0}")]
    Unreachable(String),
}

#[derive(Debug, thiserror::Error)]
#[error("the server's address must start with https, unless it is on this machine")]
pub struct InsecureServer;

pub struct Server {
    http: reqwest::Client,
    base: Url,
    token: String,
}

impl Server {
    /// `http` should carry a request timeout.
    ///
    /// # Errors
    ///
    /// When the token would cross a network unencrypted.
    pub fn new(http: reqwest::Client, base: Url, token: String) -> Result<Self, InsecureServer> {
        let on_this_machine = match base.host() {
            Some(Host::Domain(name)) => name == "localhost",
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        if base.scheme() != "https" && !on_this_machine {
            return Err(InsecureServer);
        }
        Ok(Self { http, base, token })
    }

    /// A job to do, if there is one.
    pub(crate) async fn claim(&self) -> Result<Option<ClaimedJob>, ServerError> {
        let response = self.send(self.http.post(self.url(CLAIM_PATH))).await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        response
            .json()
            .await
            .map(Some)
            .map_err(|error| ServerError::Unreachable(error.to_string()))
    }

    pub(crate) async fn report(&self, claim_id: Uuid, report: &Report) -> Result<(), ServerError> {
        let request = self
            .http
            .post(self.url(&report_path(claim_id)))
            .json(report);
        self.send(request).await?;
        Ok(())
    }

    /// Fetches what a claimed job works on from `path` into `file`.
    pub(crate) async fn fetch(&self, path: &str, file: &Path) -> Result<(), ServerError> {
        let request = self.http.get(self.url(path)).timeout(FILE_TIMEOUT);
        let mut fetched = self.send(request).await?;
        let unwritable = |error: std::io::Error| {
            ServerError::Rejected(kept_here(
                "what the server sent could not be written",
                &error,
            ))
        };
        let mut file = File::create(file).await.map_err(unwritable)?;
        while let Some(piece) = fetched
            .chunk()
            .await
            .map_err(|error| ServerError::Unreachable(error.to_string()))?
        {
            file.write_all(&piece).await.map_err(unwritable)?;
        }
        file.flush().await.map_err(unwritable)
    }

    /// Uploads a video a claimed job rendered, of `size` bytes, to `path`.
    pub(crate) async fn upload(
        &self,
        path: &str,
        video: File,
        size: u64,
    ) -> Result<(), ServerError> {
        let request = self
            .http
            .put(self.url(path))
            .timeout(FILE_TIMEOUT)
            .header(CONTENT_TYPE, "video/mp4")
            .header(CONTENT_LENGTH, size)
            .body(video);
        self.send(request).await?;
        Ok(())
    }

    /// Registers a video, and returns its id.
    pub(crate) async fn register(&self, source: &NewSource) -> Result<Uuid, ServerError> {
        let response = self
            .send(self.http.post(self.url(SOURCES_PATH)).json(source))
            .await?;
        let registered: RegisteredSource = response
            .json()
            .await
            .map_err(|error| ServerError::Unreachable(error.to_string()))?;
        Ok(registered.id)
    }

    /// The videos this worker has, as the server knows them.
    pub(crate) async fn sources(&self) -> Result<Vec<Uuid>, ServerError> {
        self.send(self.http.get(self.url(SOURCES_PATH)))
            .await?
            .json()
            .await
            .map_err(|error| ServerError::Unreachable(error.to_string()))
    }

    fn url(&self, path: &str) -> Url {
        self.base
            .join(path)
            .expect("the paths of the worker's routes are valid")
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, ServerError> {
        let response = request
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| ServerError::Unreachable(error.to_string()))?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(ServerError::Refused),
            StatusCode::CONFLICT => Err(ServerError::ClaimLost),
            StatusCode::UNPROCESSABLE_ENTITY => {
                let rejection: Rejection = response
                    .json()
                    .await
                    .map_err(|error| ServerError::Unreachable(error.to_string()))?;
                Err(ServerError::Rejected(rejection.error))
            }
            status if status.is_success() => Ok(response),
            status => {
                let body = response.text().await.unwrap_or_default();
                Err(ServerError::Unreachable(format!("{status}: {body}")))
            }
        }
    }
}
