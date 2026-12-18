//! Google sign-in over OpenID Connect, with PKCE and a nonce.

use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet, EndpointNotSet,
    EndpointSet, IssuerUrl, Nonce, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope,
    reqwest,
};
use serde::{Deserialize, Serialize};
use url::Url;

use super::{IdentityProvider, SignInError, SignInFuture, SignInStart, VerifiedIdentity};
use crate::accounts::Email;

type DiscoveredClient = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

pub struct GoogleIdentityProvider {
    client: DiscoveredClient,
    http: reqwest::Client,
}

/// What a sign-in keeps between redirect and callback.
#[derive(Serialize, Deserialize)]
struct PendingSecret {
    nonce: String,
    pkce_verifier: String,
}

impl GoogleIdentityProvider {
    /// Fetches Google's OpenID configuration. `callback_url` is this server's
    /// `/auth/callback`, as registered with the OAuth client in Google Cloud.
    pub async fn discover(
        client_id: String,
        client_secret: String,
        callback_url: Url,
    ) -> Result<Self, SignInError> {
        let http = reqwest::ClientBuilder::new()
            // Following redirects would open the client to SSRF.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| SignInError(error.to_string()))?;
        let issuer = IssuerUrl::new("https://accounts.google.com".to_owned())
            .map_err(|error| SignInError(error.to_string()))?;
        let metadata = CoreProviderMetadata::discover_async(issuer, &http)
            .await
            .map_err(|error| SignInError(format!("discovery: {error}")))?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(client_id),
            Some(ClientSecret::new(client_secret)),
        )
        .set_redirect_uri(RedirectUrl::from_url(callback_url));
        Ok(Self { client, http })
    }

    async fn finish(&self, code: String, secret: String) -> Result<VerifiedIdentity, SignInError> {
        let secret: PendingSecret =
            serde_json::from_str(&secret).map_err(|error| SignInError(error.to_string()))?;
        let token_response = self
            .client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|error| SignInError(error.to_string()))?
            .set_pkce_verifier(PkceCodeVerifier::new(secret.pkce_verifier))
            .request_async(&self.http)
            .await
            .map_err(|error| SignInError(format!("code exchange: {error}")))?;
        let id_token = openidconnect::TokenResponse::id_token(&token_response)
            .ok_or_else(|| SignInError("no ID token in the response".to_owned()))?;
        let claims = id_token
            .claims(&self.client.id_token_verifier(), &Nonce::new(secret.nonce))
            .map_err(|error| SignInError(format!("ID token: {error}")))?;
        if claims.email_verified() != Some(true) {
            return Err(SignInError(
                "email address not verified by Google".to_owned(),
            ));
        }
        let email = claims
            .email()
            .ok_or_else(|| SignInError("no email in the ID token".to_owned()))?;
        Ok(VerifiedIdentity {
            subject: claims.subject().to_string(),
            email: Email::parse(email).map_err(|error| SignInError(error.to_string()))?,
        })
    }
}

impl IdentityProvider for GoogleIdentityProvider {
    fn start_sign_in(&self) -> SignInStart {
        let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
        let (redirect_url, csrf_state, nonce) = self
            .client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".to_owned()))
            .set_pkce_challenge(pkce_challenge)
            .url();
        let secret = PendingSecret {
            nonce: nonce.secret().clone(),
            pkce_verifier: pkce_verifier.secret().clone(),
        };
        SignInStart {
            redirect_url,
            csrf_state: csrf_state.secret().clone(),
            secret: serde_json::to_string(&secret).expect("a struct of strings serialises"),
        }
    }

    fn finish_sign_in(&self, code: String, secret: String) -> SignInFuture<'_> {
        Box::pin(self.finish(code, secret))
    }
}
