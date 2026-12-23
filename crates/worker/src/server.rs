//! The Campaigen server, as the worker talks to it.

use campaigen_worker_api::{CLAIM_PATH, ClaimedJob, Report, report_path};
use reqwest::{RequestBuilder, Response, StatusCode};
use url::{Host, Url};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// The token is not, or no longer, a worker's.
    #[error("the server does not accept this worker's token")]
    Refused,
    /// The job was given to another claim, or has ended.
    #[error("the worker does not hold this job any more")]
    ClaimLost,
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
            status if status.is_success() => Ok(response),
            status => {
                let body = response.text().await.unwrap_or_default();
                Err(ServerError::Unreachable(format!("{status}: {body}")))
            }
        }
    }
}
