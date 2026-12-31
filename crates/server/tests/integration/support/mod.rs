//! Drives the whole HTTP surface in-process, with a fake identity provider
//! standing in for Google.

pub mod ads;
pub mod deal;
pub mod directory;
pub mod videos;

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use campaigen_server::accounts::{self, Email};
use campaigen_server::ads::{AdPlatform, NoAdPlatform};
use campaigen_server::app::{self, AppState};
use campaigen_server::auth::session::random_token;
use campaigen_server::auth::{
    IdentityProvider, SignInError, SignInFuture, SignInStart, VerifiedIdentity,
};
use campaigen_server::channels::discord_servers::{DiscordBot, NoDiscordBot};
use campaigen_server::channels::mail::{MailProvider, NoMailProvider};
use campaigen_server::channels::twitch::{NoTwitchProvider, TwitchProvider};
use campaigen_server::discovery::{NoStreamDirectory, StreamDirectory};
use campaigen_server::storage::ObjectStore;
use campaigen_server::storage::local::LocalDirectory;
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use url::Url;

/// Treats the authorization code as `subject|email`, so a test chooses who
/// the provider says signed in.
struct FakeIdentityProvider;

impl IdentityProvider for FakeIdentityProvider {
    fn start_sign_in(&self) -> SignInStart {
        let csrf_state = random_token();
        SignInStart {
            redirect_url: Url::parse(&format!("https://idp.test/authorize?state={csrf_state}"))
                .unwrap(),
            csrf_state,
            secret: "fake".to_owned(),
        }
    }

    fn finish_sign_in(&self, code: String, secret: String) -> SignInFuture<'_> {
        Box::pin(async move {
            assert_eq!(secret, "fake");
            let (subject, email) = code.split_once('|').unwrap();
            Ok::<_, SignInError>(VerifiedIdentity {
                subject: subject.to_owned(),
                email: Email::parse(email).unwrap(),
            })
        })
    }
}

pub struct TestApp {
    router: Router,
}

pub struct Response {
    pub status: StatusCode,
    pub location: Option<String>,
    pub set_cookies: Vec<String>,
    pub body: Value,
}

/// The external systems the server reaches; none of them, by default.
pub struct Providers {
    pub mail: Arc<dyn MailProvider>,
    pub twitch: Arc<dyn TwitchProvider>,
    pub discord: Arc<dyn DiscordBot>,
    pub directory: Arc<dyn StreamDirectory>,
    pub ads: Arc<dyn AdPlatform>,
    /// Whether a language model looks for cuts in videos.
    pub has_language_model: bool,
    pub store: Arc<dyn ObjectStore>,
}

impl Default for Providers {
    fn default() -> Self {
        Self {
            mail: Arc::new(NoMailProvider),
            twitch: Arc::new(NoTwitchProvider),
            discord: Arc::new(NoDiscordBot),
            directory: Arc::new(NoStreamDirectory),
            ads: Arc::new(NoAdPlatform),
            has_language_model: false,
            store: Arc::new(LocalDirectory::new(scratch_dir())),
        }
    }
}

/// A directory of its own, not made yet, under the system's temporary one.
pub fn scratch_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("campaigen-test-{}", uuid::Uuid::new_v4()))
}

/// The parts of a response the tests look at.
async fn answer(response: axum::response::Response) -> Response {
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_owned());
    let set_cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    Response {
        status,
        location,
        set_cookies,
        body,
    }
}

impl TestApp {
    pub fn new(db: PgPool) -> Self {
        Self::with_providers(db, Providers::default())
    }

    pub fn with_providers(db: PgPool, providers: Providers) -> Self {
        let state = AppState {
            db,
            identity: Arc::new(FakeIdentityProvider),
            mail: providers.mail,
            twitch: providers.twitch,
            discord: providers.discord,
            directory: providers.directory,
            ads: providers.ads,
            has_language_model: providers.has_language_model,
            store: providers.store,
            secure_cookies: true,
        };
        Self {
            router: app::router(state, Path::new("tests/fixtures/web")),
        }
    }

    pub async fn request(
        &self,
        method: &str,
        uri: &str,
        cookies: &[(&str, &str)],
        json: Option<Value>,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        if !cookies.is_empty() {
            let cookie_header: Vec<String> = cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            request = request.header(header::COOKIE, cookie_header.join("; "));
        }
        let body = match json {
            Some(json) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        answer(response).await
    }

    /// Runs the sign-in flow in one browser for the identity `subject|email`
    /// and returns the callback's response.
    pub async fn sign_in(&self, subject: &str, email: &str) -> Response {
        let start = self.request("GET", "/auth/sign-in", &[], None).await;
        let state = cookie_value(&start, "campaigen_sign_in").unwrap();
        let uri = format!("/auth/callback?state={state}&code={subject}%7C{email}");
        self.request("GET", &uri, &[("campaigen_sign_in", &state)], None)
            .await
    }

    /// Signs in and returns the session token; panics if sign-in fails.
    pub async fn session_for(&self, subject: &str, email: &str) -> String {
        let response = self.sign_in(subject, email).await;
        assert_eq!(response.location.as_deref(), Some("/"));
        cookie_value(&response, "campaigen_session").unwrap()
    }
}

/// The value a response sets for cookie `name`, ignoring removals.
pub fn cookie_value(response: &Response, name: &str) -> Option<String> {
    response.set_cookies.iter().find_map(|cookie| {
        let (pair, _) = cookie.split_once(';').unwrap_or((cookie, ""));
        let (cookie_name, value) = pair.split_once('=')?;
        (cookie_name == name && !value.is_empty()).then(|| value.to_owned())
    })
}

/// A signed-in member of one or more organisations, calling the API with
/// their session.
pub struct Member {
    app: TestApp,
    session: String,
}

impl Member {
    /// Creates the named organisations, makes one person a member of all of
    /// them and signs them in. The first organisation by name is active.
    pub async fn of(db: &PgPool, organisations: &[&str]) -> Self {
        Self::with_mail(db, organisations, Arc::new(NoMailProvider)).await
    }

    /// Like [`Member::of`], with the server sending mail through `mail`.
    pub async fn with_mail(
        db: &PgPool,
        organisations: &[&str],
        mail: Arc<dyn MailProvider>,
    ) -> Self {
        let providers = Providers {
            mail,
            ..Providers::default()
        };
        Self::with_providers(db, organisations, providers).await
    }

    /// Like [`Member::of`], with the server reaching Twitch through `twitch`.
    pub async fn with_twitch(
        db: &PgPool,
        organisations: &[&str],
        twitch: Arc<dyn TwitchProvider>,
    ) -> Self {
        let providers = Providers {
            twitch,
            ..Providers::default()
        };
        Self::with_providers(db, organisations, providers).await
    }

    /// Like [`Member::of`], with the server reaching the given systems.
    pub async fn with_providers(db: &PgPool, organisations: &[&str], providers: Providers) -> Self {
        let email = Email::parse("member@example.com").unwrap();
        for name in organisations {
            accounts::create_organisation(db, name).await.unwrap();
            accounts::add_member(db, name, &email).await.unwrap();
        }
        let app = TestApp::with_providers(db.clone(), providers);
        let session = app.session_for("google-member", email.as_str()).await;
        Self { app, session }
    }

    /// Posts to the server with a bearer token instead of the session.
    pub async fn call_with_token(&self, token: &str, uri: &str, json: Option<Value>) -> Response {
        let body = json.map_or_else(Body::empty, |json| Body::from(json.to_string()));
        let request = Request::post(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        answer(self.app.router.clone().oneshot(request).await.unwrap()).await
    }

    /// Asks for a part of a file; returns the status, the `Content-Range`
    /// and what came.
    pub async fn part_of(&self, uri: &str, range: &str) -> (StatusCode, String, String) {
        let request = Request::get(uri)
            .header(
                header::COOKIE,
                format!("campaigen_session={}", self.session),
            )
            .header(header::RANGE, range)
            .body(Body::empty())
            .unwrap();
        let response = self.app.router.clone().oneshot(request).await.unwrap();
        let of = response.headers()[header::CONTENT_RANGE]
            .to_str()
            .unwrap()
            .to_owned();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, of, String::from_utf8_lossy(&body).into_owned())
    }

    /// Fetches a file with a worker's token.
    pub async fn fetch_with_token(&self, token: &str, uri: &str) -> Response {
        let request = Request::get(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        answer(self.app.router.clone().oneshot(request).await.unwrap()).await
    }

    /// Uploads a file with a worker's token.
    pub async fn upload_with_token(&self, token: &str, uri: &str, file: Vec<u8>) -> Response {
        let request = Request::put(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "video/mp4")
            .body(Body::from(file))
            .unwrap();
        answer(self.app.router.clone().oneshot(request).await.unwrap()).await
    }

    /// Posts a form of fields as a browser sends them.
    pub async fn submit(&self, uri: &str, fields: &[(&str, &[u8])]) -> Response {
        let mut form = Vec::new();
        for (name, value) in fields {
            form.extend_from_slice(b"--edge\r\nContent-Disposition: form-data; name=\"");
            form.extend_from_slice(name.as_bytes());
            form.extend_from_slice(b"\"\r\n\r\n");
            form.extend_from_slice(value);
            form.extend_from_slice(b"\r\n");
        }
        form.extend_from_slice(b"--edge--\r\n");
        let request = Request::post(uri)
            .header(
                header::COOKIE,
                format!("campaigen_session={}", self.session),
            )
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=edge")
            .body(Body::from(form))
            .unwrap();
        answer(self.app.router.clone().oneshot(request).await.unwrap()).await
    }

    /// Serves the app on localhost, and returns its address.
    pub async fn serve(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let router = self.app.router.clone();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        address
    }

    pub async fn call(&self, method: &str, uri: &str, json: Option<Value>) -> Response {
        self.app
            .request(method, uri, &[("campaigen_session", &self.session)], json)
            .await
    }

    /// A browser navigation to `uri` with the session and `cookies`.
    pub async fn navigate(&self, uri: &str, cookies: &[(&str, &str)]) -> Response {
        let mut all = vec![("campaigen_session", self.session.as_str())];
        all.extend_from_slice(cookies);
        self.app.request("GET", uri, &all, None).await
    }

    /// The API path prefix of one of the member's organisations, such as
    /// `/api/v1/organisations/<id>`.
    pub async fn organisation(&self, name: &str) -> String {
        let id = self.organisation_id(name).await;
        format!("/api/v1/organisations/{}", id.as_str().unwrap())
    }

    async fn organisation_id(&self, name: &str) -> Value {
        let me = self.call("GET", "/api/v1/me", None).await;
        me.body["organisations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["name"] == name)
            .unwrap()["id"]
            .clone()
    }

    /// Makes the named organisation the session's active one.
    pub async fn switch_to(&self, organisation: &str) {
        let id = self.organisation_id(organisation).await;
        let switched = self
            .call(
                "PUT",
                "/api/v1/session/active-organisation",
                Some(serde_json::json!({ "organisation_id": id })),
            )
            .await;
        assert_eq!(switched.status, StatusCode::OK);
    }
}
