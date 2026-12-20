//! Connecting a mailbox: browser navigations through the mail provider's
//! consent screen and back, outside the JSON API.

use axum::Router;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::Deserialize;
use uuid::Uuid;

use super::MemberOf;
use crate::accounts;
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::channels::mail;
use crate::error::AppError;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/mail/connect/{organisation_id}", get(connect))
        .route(CALLBACK_PATH, get(callback))
}

/// Where the provider sends the browser back; registered with the provider.
const CALLBACK_PATH: &str = "/mail/callback";

/// Holds the pending connection's state in the browser that started it, so
/// a callback carrying someone else's connection is rejected.
const CONNECTION_COOKIE: &str = "campaigen_mail_connection";

/// The web app's page that lists the mailboxes, saying how the connection
/// went.
fn outcome(organisation_id: Uuid, outcome: &str) -> Redirect {
    Redirect::to(&format!("/o/{organisation_id}/contacts?mailbox={outcome}"))
}

async fn connect(
    State(state): State<AppState>,
    jar: CookieJar,
    current: CurrentSession,
    MemberOf(organisation_id): MemberOf,
) -> Result<Response, AppError> {
    let start = match state.mail.start_connection() {
        Ok(start) => start,
        Err(error) => {
            tracing::warn!(%error, %organisation_id, "connecting a mailbox is unavailable");
            return Ok(outcome(organisation_id, "unavailable").into_response());
        }
    };
    mail::save_pending_connection(&state.db, organisation_id, current.user_id, &start).await?;
    let cookie = Cookie::build((CONNECTION_COOKIE, start.csrf_state))
        .path(CALLBACK_PATH)
        .http_only(true)
        .secure(state.secure_cookies)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::minutes(10))
        .build();
    Ok((jar.add(cookie), Redirect::to(start.redirect_url.as_str())).into_response())
}

/// The provider sends `code` on success and `error` when the member cancels.
#[derive(Deserialize)]
struct CallbackParams {
    state: String,
    code: Option<String>,
}

async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    current: CurrentSession,
    Query(params): Query<CallbackParams>,
) -> Result<Response, AppError> {
    let started_here = jar
        .get(CONNECTION_COOKIE)
        .is_some_and(|cookie| cookie.value() == params.state);
    let jar = jar.remove(Cookie::build(CONNECTION_COOKIE).path(CALLBACK_PATH));
    let pending = if started_here {
        mail::take_pending_connection(&state.db, &params.state, current.user_id).await?
    } else {
        None
    };
    let Some(pending) = pending else {
        return Ok((jar, Redirect::to("/?mailbox=failed")).into_response());
    };
    let organisation_id = pending.organisation_id;
    let Some(code) = params.code else {
        return Ok((jar, outcome(organisation_id, "cancelled")).into_response());
    };
    if !accounts::is_member(&state.db, current.user_id, organisation_id).await? {
        return Ok((jar, Redirect::to("/?mailbox=failed")).into_response());
    }
    let connected = match state.mail.finish_connection(code, pending.secret).await {
        Ok(connected) => connected,
        Err(error) => {
            tracing::warn!(%error, %organisation_id, "connecting a mailbox failed");
            return Ok((jar, outcome(organisation_id, "failed")).into_response());
        }
    };
    let mailbox_id = mail::connect_mailbox(&state.db, organisation_id, &connected).await?;
    tracing::info!(%organisation_id, %mailbox_id, "mailbox connected");
    Ok((jar, outcome(organisation_id, "connected")).into_response())
}
