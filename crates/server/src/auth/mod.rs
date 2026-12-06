//! Sign-in through an external identity provider, and the sessions that
//! follow it. Signing in proves who someone is; access comes only from
//! organisation memberships.

pub mod google;
mod routes;
pub mod session;

use std::future::Future;
use std::pin::Pin;

pub use routes::router;
pub use session::{CurrentSession, SESSION_COOKIE};
use url::Url;

use crate::accounts::Email;

/// A person whose identity the provider has verified, email included.
#[derive(Debug, Clone)]
pub struct VerifiedIdentity {
    /// The provider's stable id for the person.
    pub subject: String,
    pub email: Email,
}

/// Where to send the browser to sign in, and what to keep until it returns.
pub struct SignInStart {
    pub redirect_url: Url,
    /// Echoed back by the provider as `state`; proves the callback answers
    /// a sign-in this server started.
    pub csrf_state: String,
    /// Opaque provider data needed to finish this sign-in.
    pub secret: String,
}

#[derive(Debug, thiserror::Error)]
#[error("sign-in with the identity provider failed: {0}")]
pub struct SignInError(pub String);

pub type SignInFuture<'a> =
    Pin<Box<dyn Future<Output = Result<VerifiedIdentity, SignInError>> + Send + 'a>>;

/// An external service that verifies who a person is.
pub trait IdentityProvider: Send + Sync {
    fn start_sign_in(&self) -> SignInStart;

    /// Exchanges the code the provider returned for the verified identity.
    fn finish_sign_in(&self, code: String, secret: String) -> SignInFuture<'_>;
}
