//! Connecting ad accounts through the ad platform's consent screen.

use std::sync::Arc;

use crate::support::{Member, Providers, cookie_value};
use axum::http::StatusCode;
use campaigen_server::ads::{
    AdCampaignsFuture, AdConnectionFuture, AdPlatform, BudgetChange, BudgetChangeFuture,
    ConnectedAdAccount, DailyCostsFuture,
};
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::money::Currency;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::Date;
use url::Url;

const PARABEL: &str = "Parabel Game Studio";
const COOKIE: &str = "campaigen_ads_connection";

/// A platform whose consent reaches an account per letter of the code,
/// named by the letter.
struct ConsentingPlatform;

impl AdPlatform for ConsentingPlatform {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Ok(ConnectionStart {
            redirect_url: Url::parse("https://ads.test/consent").unwrap(),
            csrf_state: "ads-state".to_owned(),
            secret: String::new(),
        })
    }

    fn finish_connection(&self, code: String, _secret: String) -> AdConnectionFuture<'_> {
        Box::pin(async move {
            Ok(code
                .chars()
                .map(|letter| ConnectedAdAccount {
                    external_id: letter.to_lowercase().to_string(),
                    name: format!("Account {letter}"),
                    currency: Currency::parse("SEK").unwrap(),
                    grant: format!("grant-from-{code}"),
                })
                .collect())
        })
    }

    fn campaigns<'a>(&'a self, _external_id: &'a str, _grant: &'a str) -> AdCampaignsFuture<'a> {
        unreachable!("connecting reads no campaigns")
    }

    fn daily_costs<'a>(
        &'a self,
        _external_id: &'a str,
        _grant: &'a str,
        _from: Date,
        _until: Date,
    ) -> DailyCostsFuture<'a> {
        unreachable!("connecting reads no costs")
    }

    fn change_daily_budget<'a>(
        &'a self,
        _external_id: &'a str,
        _grant: &'a str,
        _change: BudgetChange<'a>,
    ) -> BudgetChangeFuture<'a> {
        unreachable!("connecting changes no budget")
    }
}

async fn member(db: &PgPool) -> Member {
    let providers = Providers {
        ads: Arc::new(ConsentingPlatform),
        ..Providers::default()
    };
    Member::with_providers(db, &[PARABEL], providers).await
}

async fn accounts(member: &Member, organisation: &str) -> Vec<(String, bool)> {
    let body = member
        .call("GET", &format!("{organisation}/ad-accounts"), None)
        .await
        .body;
    body.as_array()
        .unwrap()
        .iter()
        .map(|account: &Value| {
            (
                account["name"].as_str().unwrap().to_owned(),
                account["needs_reconnect"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[sqlx::test]
async fn one_consent_connects_every_account_it_reaches(db: PgPool) {
    let member = member(&db).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();

    let start = member
        .navigate(&format!("/ads/connect/{organisation_id}"), &[])
        .await;
    let state = cookie_value(&start, COOKIE).unwrap();
    let back = member
        .navigate(
            &format!("/ads/callback?state={state}&code=BA"),
            &[(COOKIE, &state)],
        )
        .await;

    assert_eq!(start.status, StatusCode::SEE_OTHER);
    assert_eq!(start.location.as_deref(), Some("https://ads.test/consent"));
    assert_eq!(
        back.location,
        Some(format!("/o/{organisation_id}/budget?ads=connected"))
    );
    let listed = member
        .call("GET", &format!("{parabel}/ad-accounts"), None)
        .await
        .body;
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert_eq!(listed[0]["name"], "Account A");
    assert_eq!(listed[0]["external_id"], "a");
    assert_eq!(listed[0]["currency"], json!("SEK"));
    assert_eq!(listed[1]["name"], "Account B");
}

#[sqlx::test]
async fn connecting_again_renews_the_accounts_it_reaches_and_leaves_the_others(db: PgPool) {
    let member = member(&db).await;
    let parabel = member.organisation(PARABEL).await;
    let connect = format!("/ads/connect/{}", parabel.rsplit('/').next().unwrap());
    member.navigate(&connect, &[]).await;
    member
        .navigate(
            "/ads/callback?state=ads-state&code=ab",
            &[(COOKIE, "ads-state")],
        )
        .await;
    sqlx::query("update ad_accounts set needs_reconnect = true")
        .execute(&db)
        .await
        .unwrap();

    member.navigate(&connect, &[]).await;
    member
        .navigate(
            "/ads/callback?state=ads-state&code=A",
            &[(COOKIE, "ads-state")],
        )
        .await;

    assert_eq!(
        accounts(&member, &parabel).await,
        [
            ("Account A".to_owned(), false),
            ("Account b".to_owned(), true)
        ]
    );
}

#[sqlx::test]
async fn an_organisation_sees_only_its_own_ad_accounts(db: PgPool) {
    let providers = Providers {
        ads: Arc::new(ConsentingPlatform),
        ..Providers::default()
    };
    let member = Member::with_providers(&db, &[PARABEL, "Norclin"], providers).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let connect = format!("/ads/connect/{}", parabel.rsplit('/').next().unwrap());

    member.navigate(&connect, &[]).await;
    member
        .navigate(
            "/ads/callback?state=ads-state&code=a",
            &[(COOKIE, "ads-state")],
        )
        .await;

    assert_eq!(accounts(&member, &parabel).await.len(), 1);
    assert_eq!(accounts(&member, &norclin).await, []);
}

#[sqlx::test]
async fn a_server_without_an_ad_platform_says_connecting_is_unavailable(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap();

    let start = member
        .navigate(&format!("/ads/connect/{organisation_id}"), &[])
        .await;

    assert_eq!(
        start.location,
        Some(format!("/o/{organisation_id}/budget?ads=unavailable"))
    );
}
