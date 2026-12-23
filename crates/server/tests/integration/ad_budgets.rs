//! Changes of ad campaigns' daily budgets: proposed by a member, and made
//! only when a member approves them.

use std::sync::Arc;

use crate::support::ads::{FakePlatform, no_criteria};
use crate::support::directory::{Studio, studio_with_providers};
use crate::support::{Member, Providers, Response};
use axum::http::StatusCode;
use campaigen_server::ads::spend::read_due_accounts;
use campaigen_server::ads::{
    BudgetChangeError, ConnectedAdAccount, PlatformBudget, connect_accounts,
};
use campaigen_server::money::Currency;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

/// A studio whose ad campaign, charged to its group, has 50 kronor a day
/// unless the platform says otherwise.
struct Budgets {
    db: PgPool,
    studio: Studio,
    platform: Arc<FakePlatform>,
    ad_campaign: String,
}

impl Budgets {
    async fn new(db: &PgPool, budget: Option<PlatformBudget>) -> Self {
        let platform = Arc::new(FakePlatform::default());
        *platform.budget.lock().unwrap() = budget;
        let providers = Providers {
            ads: Arc::clone(&platform) as _,
            ..Providers::default()
        };
        let studio = studio_with_providers(db, &[no_criteria()], providers).await;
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
        read_due_accounts(db, platform.as_ref(), OffsetDateTime::now_utc().date())
            .await
            .unwrap();
        let mut budgets = Self {
            db: db.clone(),
            studio,
            platform,
            ad_campaign: String::new(),
        };
        let listed = budgets.call("GET", "/ad-campaigns", None).await.body;
        listed[0]["id"]
            .as_str()
            .unwrap()
            .clone_into(&mut budgets.ad_campaign);
        let link = json!({
            "target": { "kind": "group", "id": budgets.studio.groups[0] },
            "charged_from": OffsetDateTime::now_utc().date().to_string()
        });
        let path = format!("/ad-campaigns/{}/link", budgets.ad_campaign);
        let linked = budgets.call("PUT", &path, Some(link)).await;
        assert_eq!(linked.status, StatusCode::OK, "{}", linked.body);
        budgets
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Response {
        self.studio
            .member
            .call(method, &format!("{}{path}", self.studio.organisation), body)
            .await
    }

    async fn propose(&self, to_minor: i64) -> Response {
        self.call(
            "POST",
            &format!("/ad-campaigns/{}/budget-changes", self.ad_campaign),
            Some(json!({ "to_minor": to_minor, "reason": "The trailer does well" })),
        )
        .await
    }

    /// Proposes 80 kronor a day and returns the change's id.
    async fn proposed(&self) -> String {
        let proposed = self.propose(8_000).await;
        assert_eq!(proposed.status, StatusCode::CREATED, "{}", proposed.body);
        proposed.body[0]["id"].as_str().unwrap().to_owned()
    }

    async fn approve(&self, id: &str) -> Response {
        self.call("POST", &format!("/ad-budget-changes/{id}/approve"), None)
            .await
    }

    async fn open(&self) -> Value {
        self.call("GET", "/ad-budget-changes", None).await.body
    }

    /// The budget changes the platform was asked for.
    fn asked(&self) -> Vec<i64> {
        self.platform.changes.lock().unwrap().clone()
    }

    async fn budget(&self) -> Value {
        self.call("GET", "/ad-campaigns", None).await.body[0]["budget"].clone()
    }
}

#[sqlx::test]
async fn a_proposed_change_reaches_the_platform_once_and_only_when_approved(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;

    let id = budgets.proposed().await;
    let waiting = budgets.open().await;
    let before = budgets.asked();
    let approved = budgets.approve(&id).await;
    let again = budgets.approve(&id).await;

    assert_eq!(waiting[0]["from"]["amount_minor"], 5_000);
    assert_eq!(
        waiting[0]["to"],
        json!({ "amount_minor": 8_000, "currency": "SEK" })
    );
    assert_eq!(waiting[0]["ad_campaign"], "Launch ads");
    assert_eq!(waiting[0]["reason"], "The trailer does well");
    assert_eq!(
        waiting[0]["proposed_by"],
        json!({ "kind": "member", "email": "member@example.com" })
    );
    assert_eq!(waiting[0]["status"], "awaiting_approval");
    assert_eq!(before, [] as [i64; 0]);
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert_eq!(approved.body, json!([]));
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(budgets.asked(), [8_000]);
    assert_eq!(
        budgets.budget().await,
        json!({ "kind": "daily", "amount": { "amount_minor": 8_000, "currency": "SEK" } })
    );
}

#[sqlx::test]
async fn an_ad_campaign_has_one_change_waiting_at_a_time(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;

    let second = budgets.propose(9_000).await;
    let deleted = budgets
        .call("DELETE", &format!("/ad-budget-changes/{id}"), None)
        .await;
    let after = budgets.propose(9_000).await;

    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(after.status, StatusCode::CREATED);
    assert_eq!(budgets.asked(), [] as [i64; 0]);
}

#[sqlx::test]
async fn a_change_that_makes_no_sense_is_not_proposed(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;

    for to_minor in [0, -100, 5_000, 1_000_000_000_001] {
        let refused = budgets.propose(to_minor).await;

        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{to_minor}"
        );
    }
    assert_eq!(budgets.open().await, json!([]));
}

#[sqlx::test]
async fn a_budget_shared_with_other_ad_campaigns_is_not_changed(db: PgPool) {
    let budgets = Budgets::new(&db, Some(PlatformBudget::Shared)).await;

    let refused = budgets.propose(8_000).await;

    assert_eq!(budgets.budget().await, json!({ "kind": "shared" }));
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn an_ad_campaign_charged_to_nothing_keeps_its_budget(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let link = format!("/ad-campaigns/{}/link", budgets.ad_campaign);
    budgets.call("DELETE", &link, None).await;

    let refused = budgets.propose(8_000).await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_change_that_was_not_made_says_why_and_can_be_approved_again(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    let refuse = |refusal| *budgets.platform.refusal.lock().unwrap() = Some(refusal);

    refuse(BudgetChangeError::Refused("too low".to_owned()));
    let refused = budgets.approve(&id).await;
    let after_refusal = budgets.open().await[0].clone();
    refuse(BudgetChangeError::Unconfirmed("no answer".to_owned()));
    budgets.approve(&id).await;
    let after_silence = budgets.open().await[0].clone();
    let made = budgets.approve(&id).await;

    assert_eq!(refused.status, StatusCode::BAD_GATEWAY);
    assert_eq!(after_refusal["status"], "failed");
    assert!(
        after_refusal["failure"]
            .as_str()
            .unwrap()
            .contains("too low"),
        "{after_refusal}"
    );
    assert_eq!(after_silence["status"], "unconfirmed");
    assert_eq!(made.body, json!([]));
}

#[sqlx::test]
async fn a_failed_retry_does_not_hide_that_an_earlier_try_may_have_worked(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    let refuse = |refusal| *budgets.platform.refusal.lock().unwrap() = Some(refusal);

    refuse(BudgetChangeError::Unconfirmed("no answer".to_owned()));
    budgets.approve(&id).await;
    refuse(BudgetChangeError::Refused("not reached".to_owned()));
    budgets.approve(&id).await;

    let change = budgets.open().await[0].clone();
    assert_eq!(change["status"], "unconfirmed");
    let failure = change["failure"].as_str().unwrap();
    assert!(
        failure.contains("earlier try") && failure.contains("not reached"),
        "{failure}"
    );
}

#[sqlx::test]
async fn a_change_is_not_made_once_its_ad_campaign_is_charged_to_nothing(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    let link = format!("/ad-campaigns/{}/link", budgets.ad_campaign);
    budgets.call("DELETE", &link, None).await;

    let refused = budgets.approve(&id).await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(budgets.asked(), [] as [i64; 0]);
    assert_eq!(budgets.open().await[0]["status"], "awaiting_approval");
}

#[sqlx::test]
async fn the_account_is_read_again_after_a_change_however_it_ended(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    let read = async || {
        let today = OffsetDateTime::now_utc().date();
        read_due_accounts(&db, budgets.platform.as_ref(), today)
            .await
            .unwrap()
            .accounts_read
    };
    read().await;
    let not_due = read().await;

    *budgets.platform.refusal.lock().unwrap() =
        Some(BudgetChangeError::Unconfirmed("no answer".to_owned()));
    budgets.approve(&id).await;
    let after_silence = read().await;
    budgets.approve(&id).await;
    let after_success = read().await;

    assert_eq!((not_due, after_silence, after_success), (0, 1, 1));
}

#[sqlx::test]
async fn an_account_refused_for_lost_access_needs_connecting_again(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    *budgets.platform.refusal.lock().unwrap() = Some(BudgetChangeError::Revoked);

    budgets.approve(&id).await;

    let accounts = budgets.call("GET", "/ad-accounts", None).await.body;
    assert_eq!(accounts[0]["needs_reconnect"], true);
}

#[sqlx::test]
async fn another_organisation_neither_sees_nor_approves_a_change(db: PgPool) {
    let budgets = Budgets::new(&db, None).await;
    let id = budgets.proposed().await;
    let stranger = Member::of(&budgets.db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let listed = stranger
        .call("GET", &format!("{norclin}/ad-budget-changes"), None)
        .await;
    let approved = stranger
        .call(
            "POST",
            &format!("{norclin}/ad-budget-changes/{id}/approve"),
            None,
        )
        .await;

    assert_eq!(listed.body, json!([]));
    assert_eq!(approved.status, StatusCode::NOT_FOUND);
    assert_eq!(budgets.asked(), [] as [i64; 0]);
}
