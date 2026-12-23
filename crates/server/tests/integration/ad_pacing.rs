//! Ads that would spend more than is left of their plan: the daily planning
//! run proposes lower budgets, and the inbox points out ads that still run
//! when nothing is left.

use crate::support::ads::{FakePlatform, no_criteria};
use crate::support::directory::{Studio, studio_with_groups};
use campaigen_server::ads::spend::read_due_accounts;
use campaigen_server::ads::{ConnectedAdAccount, connect_accounts};
use campaigen_server::agents::run::plan_organisation;
use campaigen_server::attention;
use campaigen_server::money::Currency;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::macros::date;
use time::{Date, Duration};
use uuid::Uuid;

const TODAY: Date = date!(2027 - 03 - 10);

/// A studio whose campaign Launch ends in ten days, today included, with an
/// ad campaign on 50 kronor a day charged to its group.
struct Pacing {
    db: PgPool,
    studio: Studio,
    organisation: Uuid,
}

impl Pacing {
    async fn new(db: &PgPool, paused: bool) -> Self {
        let studio = studio_with_groups(db, &[no_criteria()]).await;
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
        let platform = FakePlatform::default();
        *platform.paused.lock().unwrap() = paused;
        read_due_accounts(db, &platform, TODAY).await.unwrap();
        sqlx::query("update campaigns set starts_on = $1, duration_days = 20")
            .bind(TODAY - Duration::days(10))
            .execute(db)
            .await
            .unwrap();
        let pacing = Self {
            db: db.clone(),
            studio,
            organisation,
        };
        let ads = pacing.call("GET", "/ad-campaigns", None).await;
        let link = json!({ "target": pacing.group(), "charged_from": TODAY.to_string() });
        let path = format!("/ad-campaigns/{}/link", ads[0]["id"].as_str().unwrap());
        pacing.call("PUT", &path, Some(link)).await;
        pacing
    }

    fn group(&self) -> Value {
        json!({ "kind": "group", "id": self.studio.groups[0] })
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

    async fn plan_money(&self, target: Value, kronor: i64) {
        let line = json!({
            "target": target, "name": "Ads",
            "amount": { "amount_minor": kronor * 100, "currency": "SEK" }
        });
        self.call("POST", "/budget-lines", Some(line)).await;
    }

    async fn spend(&self, category: &str, kronor: i64) {
        self.pay(category, kronor, &Value::Null).await;
    }

    async fn pay(&self, category: &str, kronor: i64, party: &Value) {
        let entry = json!({
            "target": self.group(), "occurred_on": TODAY.to_string(),
            "amount": { "amount_minor": kronor * 100, "currency": "SEK" },
            "counterparty": "Someone", "party_id": party, "category": category, "description": "",
            "corrects_entry_id": null
        });
        self.call("POST", "/ledger", Some(entry)).await;
    }

    async fn campaign(&self) -> Value {
        self.call("GET", "/budget", None).await["brands"][0]["campaigns"][0]["id"].clone()
    }

    /// Changes the ad campaign's row, as a read or a link would.
    async fn set(&self, change: &str) {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "update ad_campaigns set {change}"
        )))
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// Adds an ad campaign on `kronor` a day, charged to the campaign.
    async fn another_ad(&self, name: &str, kronor: i64) {
        sqlx::query(
            "insert into ad_campaigns (organisation_id, ad_account_id, external_id, name,
                                       campaign_id, charged_from, budget_kind,
                                       daily_budget_minor, running)
             select organisation_id, ad_account_id, $1, $1,
                    (select campaign_id from campaign_groups limit 1), charged_from, 'daily', $2,
                    true
             from ad_campaigns limit 1",
        )
        .bind(name)
        .bind(kronor * 100)
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// Signs a contract with Yara for a fee, and returns Yara's id.
    async fn sign(&self, kronor: i64) -> Value {
        let party = json!({
            "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null, "identities": []
        });
        let party = self.call("POST", "/parties", Some(party)).await;
        let contract = json!({
            "party_id": party["id"], "group_id": self.studio.groups[0],
            "fee": { "amount_minor": kronor * 100, "currency": "SEK" }, "terms": "",
            "status": "signed"
        });
        self.call("POST", "/contracts", Some(contract)).await;
        party["id"].clone()
    }

    /// Runs the planning of the day `on`; returns how many budgets it
    /// proposed.
    async fn run(&self, on: Date) -> usize {
        plan_organisation(&self.db, None, self.organisation, on)
            .await
            .unwrap()
            .unwrap()
            .ad_budgets
    }

    async fn proposals(&self) -> Value {
        self.call("GET", "/ad-budget-changes", None).await
    }

    async fn over_plan(&self) -> Value {
        let attention = attention::of_organisation(&self.db, self.organisation, TODAY)
            .await
            .unwrap();
        serde_json::to_value(attention.ads_over_plan).unwrap()
    }
}

#[sqlx::test]
async fn ads_that_would_exceed_their_plan_get_a_lower_budget_proposed(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 400).await;
    pacing.spend("production", 100).await;

    let proposed = pacing.run(TODAY).await;

    // 300 kronor are left for ten days.
    assert_eq!(proposed, 1);
    let change = &pacing.proposals().await[0];
    assert_eq!(change["from"]["amount_minor"], 5_000);
    assert_eq!(change["to"]["amount_minor"], 3_000);
    assert_eq!(change["proposed_by"], json!({ "kind": "planning_agent" }));
    assert_eq!(
        change["reason"],
        "Launch / Group 0 has 400.00 SEK planned, of which 100.00 SEK is spent, owed under signed \
         contracts or not read from the ad account yet. It ends on 2027-03-19: until then its ads \
         would spend 500.00 SEK, and 300.00 SEK is left."
    );
    assert_eq!(pacing.over_plan().await, json!([]));
}

#[sqlx::test]
async fn ads_that_fit_their_plan_or_have_none_keep_their_budget(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;

    let without_plan = pacing.run(TODAY).await;
    pacing.plan_money(pacing.group(), 460).await;
    let within_a_tenth = pacing.run(TODAY + Duration::days(1)).await;

    assert_eq!((without_plan, within_a_tenth), (0, 0));
}

#[sqlx::test]
async fn a_signed_fee_counts_once_whether_it_is_paid_or_not(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 500).await;
    let yara = pacing.sign(250).await;
    pacing.pay("creator_fees", 100, &yara).await;

    pacing.run(TODAY).await;

    assert_eq!(pacing.proposals().await[0]["to"]["amount_minor"], 2_500);
}

#[sqlx::test]
async fn the_tighter_of_the_campaigns_and_the_groups_plan_decides(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    let campaign = pacing.campaign().await;
    pacing.plan_money(pacing.group(), 200).await;
    pacing
        .plan_money(json!({ "kind": "campaign", "id": campaign }), 100)
        .await;

    pacing.run(TODAY).await;

    // The campaign has 300 planned with its group's, the group 200.
    assert_eq!(pacing.proposals().await[0]["to"]["amount_minor"], 2_000);
}

#[sqlx::test]
async fn a_proposal_a_member_deleted_comes_back_after_a_week_at_the_earliest(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 100).await;

    let first = pacing.run(TODAY).await;
    pacing.set("read_through = '2027-03-10'").await;
    let waiting = pacing.run(TODAY + Duration::days(1)).await;
    let id = pacing.proposals().await[0]["id"].clone();
    let path = format!("/ad-budget-changes/{}", id.as_str().unwrap());
    pacing.call("DELETE", &path, None).await;
    pacing.set("read_through = '2027-03-15'").await;
    let soon = pacing.run(TODAY + Duration::days(6)).await;
    pacing.set("read_through = '2027-03-16'").await;
    let later = pacing.run(TODAY + Duration::days(7)).await;

    assert_eq!((first, waiting, soon, later), (1, 0, 0, 1));
}

#[sqlx::test]
async fn ads_that_run_with_nothing_left_need_attention(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 100).await;
    pacing.spend("advertising", 120).await;

    let proposed = pacing.run(TODAY).await;

    assert_eq!(proposed, 0);
    assert_eq!(
        pacing.over_plan().await,
        json!([{
            "target": { "kind": "campaign", "id": pacing.campaign().await },
            "name": "Launch",
            "planned": { "amount_minor": 10_000, "currency": "SEK" },
            "used": { "amount_minor": 12_000, "currency": "SEK" },
            "ad_campaigns": ["Launch ads"]
        }])
    );
}

#[sqlx::test]
async fn paused_ads_are_left_alone(db: PgPool) {
    let pacing = Pacing::new(&db, true).await;
    pacing.plan_money(pacing.group(), 100).await;

    let proposed = pacing.run(TODAY).await;
    pacing.spend("advertising", 120).await;

    assert_eq!(proposed, 0);
    assert_eq!(pacing.over_plan().await, json!([]));
}

#[sqlx::test]
async fn a_fee_paid_to_someone_else_leaves_a_signed_fee_owed(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 500).await;
    pacing.sign(100).await;
    pacing.spend("creator_fees", 100).await;

    pacing.run(TODAY).await;

    assert_eq!(pacing.proposals().await[0]["to"]["amount_minor"], 3_000);
}

#[sqlx::test]
async fn a_campaigns_other_ads_keep_their_budget_when_a_groups_cut_makes_it_fit(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    let campaign = json!({ "kind": "campaign", "id": pacing.campaign().await });
    pacing.plan_money(pacing.group(), 100).await;
    pacing.plan_money(campaign, 400).await;
    pacing.another_ad("Wishlists", 40).await;

    let proposed = pacing.run(TODAY).await;

    // The group's ad falls to 10 a day, which with 40 fits the 500 planned.
    assert_eq!(proposed, 1);
    let change = &pacing.proposals().await[0];
    assert_eq!(change["ad_campaign"], "Launch ads");
    assert_eq!(change["to"]["amount_minor"], 1_000);
}

#[sqlx::test]
async fn cost_not_read_yet_counts_as_spent(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 500).await;
    pacing
        .set("charged_from = '2027-03-01', read_through = '2027-03-07'")
        .await;

    pacing.run(TODAY).await;

    // Two days are unread, so 400 kronor are left for ten days.
    assert_eq!(pacing.proposals().await[0]["to"]["amount_minor"], 4_000);
}

#[sqlx::test]
async fn an_ad_charged_from_a_later_day_counts_from_then(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 300).await;
    pacing.set("charged_from = '2027-03-15'").await;

    let proposed = pacing.run(TODAY).await;

    // Five days at 50 kronor fit 300.
    assert_eq!(proposed, 0);
}

#[sqlx::test]
async fn ads_of_a_campaign_with_nothing_left_get_no_budget_proposed(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    let campaign = json!({ "kind": "campaign", "id": pacing.campaign().await });
    pacing.plan_money(pacing.group(), 300).await;
    let entry = json!({
        "target": campaign, "occurred_on": TODAY.to_string(),
        "amount": { "amount_minor": 40_000, "currency": "SEK" }, "counterparty": "Printer",
        "party_id": null, "category": "other", "description": "", "corrects_entry_id": null
    });
    pacing.call("POST", "/ledger", Some(entry)).await;

    let proposed = pacing.run(TODAY).await;

    assert_eq!(proposed, 0);
    assert_eq!(pacing.over_plan().await[0]["name"], "Launch");
}

#[sqlx::test]
async fn any_running_ad_is_pointed_out_whatever_its_budget_or_the_campaigns_end(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 100).await;
    pacing.spend("advertising", 120).await;

    pacing
        .set("budget_kind = 'shared', daily_budget_minor = null")
        .await;
    let shared = pacing.over_plan().await;
    sqlx::query("update campaigns set duration_days = 1")
        .execute(&db)
        .await
        .unwrap();
    let after_the_end = pacing.over_plan().await;
    sqlx::query("update campaigns set duration_days = null")
        .execute(&db)
        .await
        .unwrap();
    let without_an_end = pacing.over_plan().await;

    for over in [shared, after_the_end, without_an_end] {
        assert_eq!(over[0]["ad_campaigns"], json!(["Launch ads"]));
    }
}

#[sqlx::test]
async fn ads_that_are_gone_or_cannot_be_read_say_nothing(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    pacing.plan_money(pacing.group(), 100).await;
    pacing.spend("advertising", 120).await;

    sqlx::query("update ad_accounts set needs_reconnect = true")
        .execute(&db)
        .await
        .unwrap();
    let without_access = pacing.over_plan().await;
    sqlx::query("update ad_accounts set needs_reconnect = false, read_due_at = now()")
        .execute(&db)
        .await
        .unwrap();
    let with_access = pacing.over_plan().await;
    let platform = FakePlatform::default();
    *platform.deleted.lock().unwrap() = true;
    read_due_accounts(&db, &platform, TODAY).await.unwrap();
    let deleted = pacing.over_plan().await;

    assert_eq!(without_access, json!([]));
    assert_eq!(with_access.as_array().unwrap().len(), 1);
    assert_eq!(deleted, json!([]));
}
