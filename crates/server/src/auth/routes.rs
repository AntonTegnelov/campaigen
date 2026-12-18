use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::Deserialize;

use super::session::{self, CurrentSession, SESSION_COOKIE, SESSION_LIFETIME};
use crate::accounts;
use crate::app::AppState;
use crate::error::AppError;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/sign-in", get(sign_in))
        .route("/auth/callback", get(callback))
        .route("/auth/sign-out", post(sign_out))
}

/// Holds the pending sign-in's state in the browser that started it, so a
/// callback carrying someone else's sign-in is rejected.
const SIGN_IN_COOKIE: &str = "campaigen_sign_in";

async fn sign_in(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    let start = state.identity.start_sign_in();
    session::save_pending_sign_in(&state.db, &start.csrf_state, &start.secret).await?;
    let cookie = Cookie::build((SIGN_IN_COOKIE, start.csrf_state))
        .path("/auth/callback")
        .http_only(true)
        .secure(state.secure_cookies)
        .same_site(SameSite::Lax)
        .max_age(session::PENDING_SIGN_IN_LIFETIME)
        .build();
    Ok((jar.add(cookie), Redirect::to(start.redirect_url.as_str())))
}

/// The provider sends `code` on success and `error` when the person cancels.
#[derive(Deserialize)]
struct CallbackParams {
    state: String,
    code: Option<String>,
}

/// Where the web app shows why a sign-in did not complete.
const SIGN_IN_FAILED: &str = "/?sign_in=failed";
const SIGN_IN_DENIED: &str = "/?sign_in=denied";

async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(params): Query<CallbackParams>,
) -> Result<Response, AppError> {
    let started_here = jar
        .get(SIGN_IN_COOKIE)
        .is_some_and(|cookie| cookie.value() == params.state);
    let jar = jar.remove(Cookie::build(SIGN_IN_COOKIE).path("/auth/callback"));
    if !started_here {
        return Ok((jar, Redirect::to(SIGN_IN_FAILED)).into_response());
    }
    let Some(secret) = session::take_pending_sign_in(&state.db, &params.state).await? else {
        return Ok((jar, Redirect::to(SIGN_IN_FAILED)).into_response());
    };
    let Some(code) = params.code else {
        return Ok((jar, Redirect::to(SIGN_IN_FAILED)).into_response());
    };
    let identity = match state.identity.finish_sign_in(code, secret).await {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(%error, "sign-in failed");
            return Ok((jar, Redirect::to(SIGN_IN_FAILED)).into_response());
        }
    };
    let Some(user_id) =
        accounts::user_for_identity(&state.db, &identity.subject, &identity.email).await?
    else {
        tracing::warn!(
            email = identity.email.as_str(),
            "sign-in denied: no membership"
        );
        return Ok((jar, Redirect::to(SIGN_IN_DENIED)).into_response());
    };
    let token = session::create(&state.db, user_id).await?;
    tracing::info!(%user_id, "signed in");
    let cookie = Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(state.secure_cookies)
        // Lax, not Strict: the cookie must be sent on the top-level
        // navigation back from the identity provider.
        .same_site(SameSite::Lax)
        .max_age(SESSION_LIFETIME)
        .build();
    Ok((jar.add(cookie), Redirect::to("/")).into_response())
}

async fn sign_out(
    State(state): State<AppState>,
    jar: CookieJar,
    current: CurrentSession,
) -> Result<impl IntoResponse, AppError> {
    session::delete(&state.db, &current.token_hash).await?;
    Ok((
        jar.remove(Cookie::build(SESSION_COOKIE).path("/")),
        StatusCode::NO_CONTENT,
    ))
}
