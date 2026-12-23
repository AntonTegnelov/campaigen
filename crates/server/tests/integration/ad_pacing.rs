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
        let entry = json!({
            "target": self.group(), "occurred_on": TODAY.to_string(),
            "amount": { "amount_minor": kronor * 100, "currency": "SEK" },
            "counterparty": "Yara", "party_id": null, "category": category, "description": "",
            "corrects_entry_id": null
        });
        self.call("POST", "/ledger", Some(entry)).await;
    }

    /// Signs a contract with Yara for a fee.
    async fn sign(&self, kronor: i64) {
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
        "Launch has 400.00 SEK planned, and 100.00 SEK is spent or owed under signed \
         contracts. It ends on 2027-03-19: until then its ads would spend 500.00 SEK on the \
         budgets they have, and 300.00 SEK is left."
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
    pacing.sign(250).await;
    pacing.spend("creator_fees", 100).await;

    pacing.run(TODAY).await;

    assert_eq!(pacing.proposals().await[0]["to"]["amount_minor"], 2_500);
}

#[sqlx::test]
async fn the_tighter_of_the_campaigns_and_the_groups_plan_decides(db: PgPool) {
    let pacing = Pacing::new(&db, false).await;
    let overview = pacing.call("GET", "/budget", None).await;
    let campaign = overview["brands"][0]["campaigns"][0]["id"].clone();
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
    let waiting = pacing.run(TODAY + Duration::days(1)).await;
    let id = pacing.proposals().await[0]["id"].clone();
    let path = format!("/ad-budget-changes/{}", id.as_str().unwrap());
    pacing.call("DELETE", &path, None).await;
    let soon = pacing.run(TODAY + Duration::days(6)).await;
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
            "planned_for": "Launch",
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
