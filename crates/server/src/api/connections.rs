//! Connecting an organisation's account at another service: browser
//! navigations through the service's consent screen and back, outside the
//! JSON API.

use axum::Router;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::Deserialize;
use uuid::Uuid;

use super::MemberOf;
use crate::app::AppState;
use crate::auth::CurrentSession;
use crate::channels::connections::{self, ConnectionError, ConnectionStart, Service};
use crate::channels::{mail, twitch};
use crate::error::AppError;
use crate::{accounts, ads};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/mail/connect/{organisation_id}",
            get(|state, jar, current, member| connect(state, jar, current, member, Service::Gmail)),
        )
        .route(
            callback_path(Service::Gmail),
            get(|state, jar, current, query| callback(state, jar, current, query, Service::Gmail)),
        )
        .route(
            "/twitch/connect/{organisation_id}",
            get(|state, jar, current, member| {
                connect(state, jar, current, member, Service::Twitch)
            }),
        )
        .route(
            callback_path(Service::Twitch),
            get(|state, jar, current, query| callback(state, jar, current, query, Service::Twitch)),
        )
        .route(
            "/ads/connect/{organisation_id}",
            get(|state, jar, current, member| {
                connect(state, jar, current, member, Service::GoogleAds)
            }),
        )
        .route(
            callback_path(Service::GoogleAds),
            get(|state, jar, current, query| {
                callback(state, jar, current, query, Service::GoogleAds)
            }),
        )
}

/// Where the service sends the browser back; registered with the service.
fn callback_path(service: Service) -> &'static str {
    match service {
        Service::Gmail => "/mail/callback",
        Service::Twitch => "/twitch/callback",
        Service::GoogleAds => "/ads/callback",
    }
}

/// Holds the pending connection's state in the browser that started it, so
/// a callback carrying someone else's connection is rejected.
fn cookie_name(service: Service) -> &'static str {
    match service {
        Service::Gmail => "campaigen_mail_connection",
        Service::Twitch => "campaigen_twitch_connection",
        Service::GoogleAds => "campaigen_ads_connection",
    }
}

/// The web app's page that lists the connected accounts, saying how the
/// connection went.
fn outcome(service: Service, organisation_id: Uuid, outcome: &str) -> Redirect {
    let (page, parameter) = match service {
        Service::Gmail => ("contacts", "mailbox"),
        Service::Twitch => ("contacts", "twitch"),
        Service::GoogleAds => ("budget", "ads"),
    };
    Redirect::to(&format!(
        "/o/{organisation_id}/{page}?{parameter}={outcome}"
    ))
}

/// Where the browser goes when the connection it brings back is unknown.
fn unknown_connection(service: Service) -> Redirect {
    match service {
        Service::Gmail => Redirect::to("/?mailbox=failed"),
        Service::Twitch => Redirect::to("/?twitch=failed"),
        Service::GoogleAds => Redirect::to("/?ads=failed"),
    }
}

fn start_at(state: &AppState, service: Service) -> Result<ConnectionStart, ConnectionError> {
    match service {
        Service::Gmail => state.mail.start_connection(),
        Service::Twitch => state.twitch.start_connection(),
        Service::GoogleAds => state.ads.start_connection(),
    }
}

async fn connect(
    State(state): State<AppState>,
    jar: CookieJar,
    current: CurrentSession,
    MemberOf(organisation_id): MemberOf,
    service: Service,
) -> Result<Response, AppError> {
    let start = match start_at(&state, service) {
        Ok(start) => start,
        Err(error) => {
            tracing::warn!(%error, %organisation_id, ?service, "connecting is unavailable");
            return Ok(outcome(service, organisation_id, "unavailable").into_response());
        }
    };
    connections::save_pending(&state.db, service, organisation_id, current.user_id, &start).await?;
    let cookie = Cookie::build((cookie_name(service), start.csrf_state))
        .path(callback_path(service))
        .http_only(true)
        .secure(state.secure_cookies)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::minutes(10))
        .build();
    Ok((jar.add(cookie), Redirect::to(start.redirect_url.as_str())).into_response())
}

/// The service sends `code` on success and `error` when the member cancels.
#[derive(Deserialize)]
struct CallbackParams {
    state: String,
    code: Option<String>,
}

/// Finishes the connection at the service and connects its accounts to the
/// organisation; the outer error is ours, the inner one the service's.
async fn finish(
    state: &AppState,
    service: Service,
    organisation_id: Uuid,
    code: String,
    secret: String,
) -> Result<Result<(), ConnectionError>, AppError> {
    Ok(match service {
        Service::Gmail => match state.mail.finish_connection(code, secret).await {
            Ok(connected) => {
                mail::connect_mailbox(&state.db, organisation_id, &connected).await?;
                Ok(())
            }
            Err(error) => Err(error),
        },
        Service::Twitch => match state.twitch.finish_connection(code, secret).await {
            Ok(connected) => {
                twitch::connect_account(&state.db, organisation_id, &connected).await?;
                Ok(())
            }
            Err(error) => Err(error),
        },
        Service::GoogleAds => match state.ads.finish_connection(code, secret).await {
            Ok(connected) => {
                ads::connect_accounts(&state.db, organisation_id, &connected).await?;
                Ok(())
            }
            Err(error) => Err(error),
        },
    })
}

async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    current: CurrentSession,
    Query(params): Query<CallbackParams>,
    service: Service,
) -> Result<Response, AppError> {
    let started_here = jar
        .get(cookie_name(service))
        .is_some_and(|cookie| cookie.value() == params.state);
    let jar = jar.remove(Cookie::build(cookie_name(service)).path(callback_path(service)));
    let pending = if started_here {
        connections::take_pending(&state.db, service, &params.state, current.user_id).await?
    } else {
        None
    };
    let Some(pending) = pending else {
        return Ok((jar, unknown_connection(service)).into_response());
    };
    let organisation_id = pending.organisation_id;
    let Some(code) = params.code else {
        return Ok((jar, outcome(service, organisation_id, "cancelled")).into_response());
    };
    if !accounts::is_member(&state.db, current.user_id, organisation_id).await? {
        return Ok((jar, unknown_connection(service)).into_response());
    }
    match finish(&state, service, organisation_id, code, pending.secret).await? {
        Ok(()) => {
            tracing::info!(%organisation_id, ?service, "account connected");
            Ok((jar, outcome(service, organisation_id, "connected")).into_response())
        }
        Err(error) => {
            tracing::warn!(%error, %organisation_id, ?service, "connecting failed");
            Ok((jar, outcome(service, organisation_id, "failed")).into_response())
        }
    }
}
