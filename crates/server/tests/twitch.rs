//! Connecting a Twitch account through Twitch's consent screen.

mod support;

use std::sync::Arc;

use axum::http::StatusCode;
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::channels::twitch::{
    ConnectedTwitchAccount, TwitchAccount, TwitchConnectionFuture, TwitchProvider,
};
use serde_json::Value;
use sqlx::PgPool;
use support::{Member, cookie_value};
use url::Url;

const PARABEL: &str = "Parabel Game Studio";
const COOKIE: &str = "campaigen_twitch_connection";

/// Twitch whose consent grants the account whose login is the code.
struct ConsentingTwitch;

impl TwitchProvider for ConsentingTwitch {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Ok(ConnectionStart {
            redirect_url: Url::parse("https://twitch.test/consent").unwrap(),
            csrf_state: "twitch-state".to_owned(),
            secret: String::new(),
        })
    }

    fn finish_connection(&self, code: String, _secret: String) -> TwitchConnectionFuture<'_> {
        Box::pin(async move {
            Ok(ConnectedTwitchAccount {
                user_id: "1001".to_owned(),
                grant: format!("grant-for-{code}"),
                login: code,
            })
        })
    }

    fn open(&self, _user_id: &str, _grant: &str) -> Box<dyn TwitchAccount> {
        unreachable!("connecting opens no account")
    }
}

async fn accounts(member: &Member, parabel: &str) -> Value {
    member
        .call("GET", &format!("{parabel}/twitch-accounts"), None)
        .await
        .body
}

#[sqlx::test]
async fn a_member_connects_a_twitch_account_and_connecting_it_again_renames_it(db: PgPool) {
    let member = Member::with_twitch(&db, &[PARABEL], Arc::new(ConsentingTwitch)).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();
    let connect = format!("/twitch/connect/{organisation_id}");

    let start = member.navigate(&connect, &[]).await;
    let state = cookie_value(&start, COOKIE).unwrap();
    let back = member
        .navigate(
            &format!("/twitch/callback?state={state}&code=parabel_old"),
            &[(COOKIE, &state)],
        )
        .await;
    member.navigate(&connect, &[]).await;
    member
        .navigate(
            "/twitch/callback?state=twitch-state&code=parabelstudio",
            &[(COOKIE, "twitch-state")],
        )
        .await;

    assert_eq!(start.status, StatusCode::SEE_OTHER);
    assert_eq!(
        start.location.as_deref(),
        Some("https://twitch.test/consent")
    );
    assert_eq!(
        back.location,
        Some(format!("/o/{organisation_id}/contacts?twitch=connected"))
    );
    let accounts = accounts(&member, &parabel).await;
    assert_eq!(accounts.as_array().unwrap().len(), 1);
    assert_eq!(accounts[0]["login"], "parabelstudio");
    assert_eq!(accounts[0]["needs_reconnect"], false);
}

#[sqlx::test]
async fn a_mailbox_connection_cannot_be_finished_as_a_twitch_one(db: PgPool) {
    let member = Member::with_twitch(&db, &[PARABEL], Arc::new(ConsentingTwitch)).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();
    sqlx::query(
        "insert into pending_connections
             (csrf_state, service, organisation_id, user_id, secret, expires_at)
         select 'mail-state', 'gmail', $1::uuid, user_id, '', now() + interval '5 minutes'
         from memberships limit 1",
    )
    .bind(organisation_id)
    .execute(&db)
    .await
    .unwrap();

    let back = member
        .navigate(
            "/twitch/callback?state=mail-state&code=parabelstudio",
            &[(COOKIE, "mail-state")],
        )
        .await;

    assert_eq!(back.location.as_deref(), Some("/?twitch=failed"));
    assert_eq!(accounts(&member, &parabel).await, serde_json::json!([]));
}

#[sqlx::test]
async fn a_server_without_twitch_says_connecting_is_unavailable(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();

    let start = member
        .navigate(&format!("/twitch/connect/{organisation_id}"), &[])
        .await;

    assert_eq!(
        start.location,
        Some(format!("/o/{organisation_id}/contacts?twitch=unavailable"))
    );
}
