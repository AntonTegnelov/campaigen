//! What ad campaigns cost, read into the ledger for the campaigns a member
//! linked to the plan.

use std::sync::Mutex;

use crate::support::directory::{Studio, studio_with_groups};
use axum::http::StatusCode;
use campaigen_server::ads::spend::{SpendRound, read_due_accounts};
use campaigen_server::ads::{
    AdCampaign, AdCampaignsFuture, AdConnectionFuture, AdPlatform, AdPlatformError,
    ConnectedAdAccount, DailyCost, DailyCostsFuture, connect_accounts,
};
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use campaigen_server::money::Currency;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

/// A platform with the ad campaign Launch, whose costs a test sets.
#[derive(Default)]
struct FakePlatform {
    /// Costs in whole units of the currency per day.
    costs: Mutex<Vec<(Date, i64)>>,
    /// Answered instead of the campaigns, once.
    failure: Mutex<Option<AdPlatformError>>,
    /// The periods asked about.
    asks: Mutex<Vec<(Date, Date)>>,
}

impl AdPlatform for FakePlatform {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("reading spend connects nothing")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> AdConnectionFuture<'_> {
        unreachable!("reading spend connects nothing")
    }

    fn campaigns<'a>(&'a self, external_id: &'a str, grant: &'a str) -> AdCampaignsFuture<'a> {
        assert_eq!((external_id, grant), ("11", "grant"));
        let answer = match self.failure.lock().unwrap().take() {
            Some(error) => Err(error),
            None => Ok(vec![AdCampaign {
                campaign_id: "5".to_owned(),
                name: "Launch ads".to_owned(),
            }]),
        };
        Box::pin(async move { answer })
    }

    fn daily_costs<'a>(
        &'a self,
        _external_id: &'a str,
        _grant: &'a str,
        from: Date,
        until: Date,
    ) -> DailyCostsFuture<'a> {
        self.asks.lock().unwrap().push((from, until));
        let costs = self
            .costs
            .lock()
            .unwrap()
            .iter()
            .filter(|(day, _)| (from..=until).contains(day))
            .map(|(day, units)| DailyCost {
                campaign_id: "5".to_owned(),
                day: *day,
                cost_micros: units * 1_000_000,
            })
            .collect();
        Box::pin(async move { Ok(costs) })
    }
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

fn days_ago(days: i64) -> Date {
    today() - Duration::days(days)
}

/// A studio with an ad account whose campaign has been read once, and two
/// groups to charge it to.
struct Ads {
    db: PgPool,
    studio: Studio,
    platform: FakePlatform,
    ad_campaign: String,
}

fn no_criteria() -> Value {
    json!({
        "categories": [], "languages": [], "min_average_viewers": null,
        "max_average_viewers": null, "min_hours_per_week": null, "youtube_terms": [],
        "min_average_views": null, "max_average_views": null
    })
}

impl Ads {
    async fn new(db: &PgPool) -> Self {
        let studio = studio_with_groups(db, &[no_criteria(), no_criteria()]).await;
        let organisation: Uuid = studio
            .organisation
            .rsplit('/')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let account = ConnectedAdAccount {
            external_id: "11".to_owned(),
            name: "Aeriasong ads".to_owned(),
            currency: Currency::parse("SEK").unwrap(),
            grant: "grant".to_owned(),
        };
        connect_accounts(db, organisation, &[account])
            .await
            .unwrap();
        let ads = Self {
            db: db.clone(),
            studio,
            platform: FakePlatform::default(),
            ad_campaign: String::new(),
        };
        ads.read(today()).await;
        let listed = ads.call("GET", "/ad-campaigns", None).await;
        Self {
            ad_campaign: listed[0]["id"].as_str().unwrap().to_owned(),
            ..ads
        }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let response = self
            .studio
            .member
            .call(method, &format!("{}{path}", self.studio.organisation), body)
            .await;
        assert!(
            response.status.is_success(),
            "{method} {path}: {}",
            response.body
        );
        response.body
    }

    async fn link(&self, group: usize, from: Date) {
        self.call(
            "PUT",
            &format!("/ad-campaigns/{}/link", self.ad_campaign),
            Some(json!({
                "target": { "kind": "group", "id": self.studio.groups[group] },
                "charged_from": from.to_string()
            })),
        )
        .await;
    }

    /// Reads the accounts that are due, as if it were `on`.
    async fn read(&self, on: Date) -> SpendRound {
        read_due_accounts(&self.db, &self.platform, on)
            .await
            .unwrap()
    }

    /// Makes the account due again, as a day's wait does.
    async fn wait(&self) {
        sqlx::query("update ad_accounts set read_due_at = now()")
            .execute(&self.db)
            .await
            .unwrap();
    }

    fn set_costs(&self, costs: &[(Date, i64)]) {
        *self.platform.costs.lock().unwrap() = costs.to_vec();
    }

    async fn entries(&self) -> Vec<Value> {
        self.call("GET", "/budget", None).await["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// What each entry charges, oldest first: day, amount and group.
    async fn charged(&self) -> Vec<(String, i64, usize)> {
        let mut entries = self.entries().await;
        entries.sort_by_key(|entry| {
            (
                entry["occurred_on"].as_str().unwrap().to_owned(),
                entry["recorded_at"].as_str().unwrap().to_owned(),
            )
        });
        entries
            .iter()
            .map(|entry| {
                let group = entry["target"]["id"].as_str().unwrap();
                (
                    entry["occurred_on"].as_str().unwrap().to_owned(),
                    entry["amount"]["amount_minor"].as_i64().unwrap(),
                    self.studio
                        .groups
                        .iter()
                        .position(|id| id == group)
                        .unwrap(),
                )
            })
            .collect()
    }
}

#[sqlx::test]
async fn a_linked_campaigns_days_are_charged_from_the_day_chosen_until_yesterday(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.set_costs(&[
        (days_ago(4), 1),
        (days_ago(3), 2),
        (days_ago(1), 3),
        (today(), 4),
    ]);

    ads.link(0, days_ago(3)).await;
    let round = ads.read(today()).await;
    ads.wait().await;
    let again = ads.read(today()).await;

    assert_eq!((round.accounts_read, round.entries), (1, 2));
    assert_eq!(again.entries, 0);
    assert_eq!(
        ads.charged().await,
        [
            (days_ago(3).to_string(), 200, 0),
            (days_ago(1).to_string(), 300, 0)
        ]
    );
    let entry = &ads.entries().await[0];
    assert_eq!(entry["counterparty"], "Google Ads");
    assert_eq!(entry["category"], "advertising");
    assert_eq!(entry["description"], "Launch ads");
    assert_eq!(entry["amount"]["currency"], "SEK");
    assert_eq!(
        entry["source"],
        json!({ "kind": "ad_account", "name": "Aeriasong ads" })
    );
    let parties = ads.call("GET", "/parties", None).await;
    let platform = parties
        .as_array()
        .unwrap()
        .iter()
        .find(|party| party["id"] == entry["party_id"])
        .unwrap();
    assert_eq!(platform["name"], "Google Ads");
    assert_eq!(platform["pipeline_stage"], Value::Null);
}

#[sqlx::test]
async fn a_campaign_nobody_linked_charges_nothing(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.set_costs(&[(days_ago(1), 5)]);

    ads.wait().await;
    let round = ads.read(today()).await;

    assert_eq!((round.accounts_read, round.entries), (1, 0));
    assert!(ads.platform.asks.lock().unwrap().is_empty());
}

#[sqlx::test]
async fn a_day_revised_again_and_again_is_corrected_each_time(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.link(0, days_ago(2)).await;

    for cost in [10, 12, 7] {
        ads.set_costs(&[(days_ago(2), cost)]);
        ads.wait().await;
        ads.read(today()).await;
    }
    // Google leaves a day without cost out.
    ads.set_costs(&[]);
    ads.wait().await;
    ads.read(today()).await;

    let day = days_ago(2).to_string();
    assert_eq!(
        ads.charged().await,
        [
            (day.clone(), 1000, 0),
            (day.clone(), 200, 0),
            (day.clone(), -500, 0),
            (day, -700, 0)
        ]
    );
    let entries = ads.entries().await;
    let originals = entries
        .iter()
        .filter(|entry| entry["corrects_entry_id"].is_null())
        .count();
    assert_eq!(originals, 1);
}

#[sqlx::test]
async fn a_changed_link_charges_new_days_and_corrects_old_ones_where_they_were(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.set_costs(&[(days_ago(3), 1)]);
    ads.link(0, days_ago(3)).await;
    ads.read(days_ago(2)).await;

    ads.link(1, days_ago(3)).await;
    ads.set_costs(&[(days_ago(3), 4), (days_ago(2), 5)]);
    ads.read(today()).await;

    assert_eq!(
        ads.charged().await,
        [
            (days_ago(3).to_string(), 100, 0),
            (days_ago(3).to_string(), 300, 0),
            (days_ago(2).to_string(), 500, 1)
        ]
    );
}

#[sqlx::test]
async fn recorded_days_are_still_corrected_after_their_link_moves_on_or_ends(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.link(0, days_ago(5)).await;
    ads.set_costs(&[(days_ago(4), 1)]);
    ads.read(today()).await;

    ads.link(1, days_ago(2)).await;
    ads.set_costs(&[(days_ago(4), 3), (days_ago(3), 9)]);
    let moved = ads.read(today()).await;
    ads.call(
        "DELETE",
        &format!("/ad-campaigns/{}/link", ads.ad_campaign),
        None,
    )
    .await;
    ads.set_costs(&[(days_ago(3), 9), (days_ago(1), 9)]);
    let ended = ads.read(today()).await;

    assert_eq!((moved.entries, ended.entries), (1, 1));
    let day = days_ago(4).to_string();
    assert_eq!(
        ads.charged().await,
        [(day.clone(), 100, 0), (day.clone(), 200, 0), (day, -300, 0)]
    );
}

#[sqlx::test]
async fn a_long_interruption_loses_no_day(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.link(0, days_ago(200)).await;
    ads.read(days_ago(100)).await;
    ads.set_costs(&[(days_ago(90), 1), (days_ago(1), 2)]);

    ads.wait().await;
    ads.read(today()).await;

    let asks = ads.platform.asks.lock().unwrap().clone();
    assert_eq!(asks[0], (days_ago(200), days_ago(101)));
    assert_eq!(asks[1], (days_ago(130), days_ago(1)));
    assert_eq!(ads.charged().await.len(), 2);
}

#[sqlx::test]
async fn an_account_that_fails_waits_and_one_without_access_needs_connecting_again(db: PgPool) {
    let ads = Ads::new(&db).await;
    let needs_reconnect =
        async || ads.call("GET", "/ad-accounts", None).await[0]["needs_reconnect"].clone();

    *ads.platform.failure.lock().unwrap() = Some(AdPlatformError::Failed("busy".to_owned()));
    ads.wait().await;
    let failed = ads.read(today()).await;
    let waiting = ads.read(today()).await;
    let after_failure = needs_reconnect().await;
    *ads.platform.failure.lock().unwrap() = Some(AdPlatformError::Revoked);
    ads.wait().await;
    ads.read(today()).await;
    ads.wait().await;
    let left_alone = ads.read(today()).await;

    assert_eq!(failed.accounts_failed, 1);
    assert_eq!(waiting, SpendRound::default());
    assert_eq!(after_failure, false);
    assert_eq!(needs_reconnect().await, true);
    assert_eq!(left_alone, SpendRound::default());
}

#[sqlx::test]
async fn spend_read_from_an_ad_account_is_not_corrected_by_hand(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.set_costs(&[(days_ago(1), 3)]);
    ads.link(0, days_ago(1)).await;
    ads.read(today()).await;
    let entry = ads.entries().await[0].clone();

    let refused = ads
        .studio
        .member
        .call(
            "POST",
            &format!("{}/ledger", ads.studio.organisation),
            Some(json!({
                "target": entry["target"], "occurred_on": entry["occurred_on"],
                "amount": { "amount_minor": -300, "currency": "SEK" },
                "counterparty": "Google Ads", "party_id": entry["party_id"],
                "category": "advertising", "description": "", "corrects_entry_id": entry["id"]
            })),
        )
        .await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(ads.entries().await.len(), 1);
}

#[sqlx::test]
async fn a_link_can_be_ended_and_names_only_the_organisations_own(db: PgPool) {
    let ads = Ads::new(&db).await;
    ads.link(0, days_ago(1)).await;
    let path = format!("/ad-campaigns/{}/link", ads.ad_campaign);
    let put = async |target: Uuid, from: Date| {
        ads.studio
            .member
            .call(
                "PUT",
                &format!("{}{path}", ads.studio.organisation),
                Some(json!({
                    "target": { "kind": "group", "id": target }, "charged_from": from.to_string()
                })),
            )
            .await
            .status
    };

    let unknown_target = put(Uuid::new_v4(), today()).await;
    let too_early = put(ads.studio.groups[0].parse().unwrap(), days_ago(1200)).await;
    let ended = ads.call("DELETE", &path, None).await;

    assert_eq!(unknown_target, StatusCode::NOT_FOUND);
    assert_eq!(too_early, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(ended[0]["link"], Value::Null);
}
