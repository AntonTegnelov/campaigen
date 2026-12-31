use std::path::Path;
use std::sync::Arc;

use axum::Router;
use sqlx::PgPool;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::ads::AdPlatform;
use crate::auth::IdentityProvider;
use crate::channels::discord_servers::DiscordBot;
use crate::channels::mail::MailProvider;
use crate::channels::twitch::TwitchProvider;
use crate::discovery::StreamDirectory;
use crate::storage::ObjectStore;
use crate::{api, auth};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub identity: Arc<dyn IdentityProvider>,
    pub mail: Arc<dyn MailProvider>,
    pub twitch: Arc<dyn TwitchProvider>,
    pub discord: Arc<dyn DiscordBot>,
    pub directory: Arc<dyn StreamDirectory>,
    pub ads: Arc<dyn AdPlatform>,
    /// Whether a language model is there to find cuts and check clips.
    pub has_language_model: bool,
    /// Where kept files, such as evidence clips, are read from.
    pub store: Arc<dyn ObjectStore>,
    /// Whether cookies carry the `Secure` flag; true whenever the server is
    /// reached over HTTPS.
    pub secure_cookies: bool,
}

/// The whole HTTP surface: API, sign-in, and the built web app from
/// `web_dir`. Unknown paths serve the web app's `index.html` so its client
/// side router can handle them.
pub fn router(state: AppState, web_dir: &Path) -> Router {
    let web_app = ServeDir::new(web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
    Router::new()
        .merge(api::router())
        .merge(auth::router())
        .fallback_service(web_app)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
