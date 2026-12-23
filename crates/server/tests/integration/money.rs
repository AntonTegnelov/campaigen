use crate::support::{Member, Response};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

const PARABEL: &str = "Parabel Game Studio";

/// A member of Norclin and Parabel, with the brand Aeriasong in Parabel,
/// its campaign Launch, and the group Streamers in that campaign.
struct Plan {
    member: Member,
    parabel: String,
    norclin: String,
    brand: String,
    campaign: String,
    group: String,
}

async fn plan(db: &PgPool) -> Plan {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let brand = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await
        .body["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand, "name": "Launch", "goal": "", "timing": { "kind": "undated" } })),
        )
        .await
        .body["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let detail = member
        .call(
            "POST",
            &format!("{parabel}/campaigns/{campaign}/groups"),
            Some(json!({ "name": "Streamers", "criteria": "" })),
        )
        .await;
    let group = detail.body["groups"][0]["id"].as_str().unwrap().to_owned();
    Plan {
        member,
        parabel,
        norclin,
        brand,
        campaign,
        group,
    }
}

fn money(amount_minor: i64, currency: &str) -> Value {
    json!({ "amount_minor": amount_minor, "currency": currency })
}

impl Plan {
    async fn add_line(&self, kind: &str, id: &str, amount: Value) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/budget-lines", self.parabel),
                Some(json!({ "target": { "kind": kind, "id": id }, "name": "Fees", "amount": amount })),
            )
            .await
    }

    async fn record(
        &self,
        kind: &str,
        id: &str,
        amount: Value,
        corrects: Option<&str>,
    ) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/ledger", self.parabel),
                Some(json!({
                    "target": { "kind": kind, "id": id },
                    "occurred_on": "2027-03-02",
                    "amount": amount,
                    "counterparty": "A streamer",
                    "category": "creator_fees",
                    "description": "",
                    "corrects_entry_id": corrects
                })),
            )
            .await
    }

    async fn overview(&self) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}/budget", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        response.body
    }
}

#[sqlx::test]
async fn planned_money_rolls_up_from_group_to_organisation(db: PgPool) {
    let plan = plan(&db).await;
    plan.add_line("group", &plan.group, money(100_000, "SEK"))
        .await;
    plan.add_line("campaign", &plan.campaign, money(50_000, "SEK"))
        .await;
    plan.add_line("brand", &plan.brand, money(30_000, "SEK"))
        .await;

    let overview = plan.overview().await;

    let brand = &overview["brands"][0];
    let campaign = &brand["campaigns"][0];
    assert_eq!(
        campaign["groups"][0]["totals"]["planned"],
        json!([money(100_000, "SEK")])
    );
    assert_eq!(
        campaign["totals"]["planned"],
        json!([money(150_000, "SEK")])
    );
    assert_eq!(brand["totals"]["planned"], json!([money(180_000, "SEK")]));
    assert_eq!(
        overview["totals"]["planned"],
        json!([money(180_000, "SEK")])
    );
}

#[sqlx::test]
async fn totals_are_kept_per_currency(db: PgPool) {
    let plan = plan(&db).await;
    plan.add_line("campaign", &plan.campaign, money(50_000, "SEK"))
        .await;
    plan.add_line("campaign", &plan.campaign, money(20_000, "USD"))
        .await;

    let overview = plan.overview().await;

    assert_eq!(
        overview["totals"]["planned"],
        json!([money(50_000, "SEK"), money(20_000, "USD")])
    );
}

#[sqlx::test]
async fn ledger_entries_count_as_spent_and_name_who_recorded_them(db: PgPool) {
    let plan = plan(&db).await;

    let recorded = plan
        .record("group", &plan.group, money(40_000, "SEK"), None)
        .await;

    assert_eq!(recorded.status, StatusCode::CREATED, "{}", recorded.body);
    let overview = &recorded.body;
    assert_eq!(
        overview["brands"][0]["campaigns"][0]["totals"]["spent"],
        json!([money(40_000, "SEK")])
    );
    assert_eq!(
        overview["entries"][0]["source"],
        json!({ "kind": "member", "email": "member@example.com" })
    );
}

#[sqlx::test]
async fn a_correction_offsets_the_entry_it_corrects(db: PgPool) {
    let plan = plan(&db).await;
    let recorded = plan
        .record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;
    let entry_id = recorded.body["entries"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let corrected = plan
        .record(
            "campaign",
            &plan.campaign,
            money(-40_000, "SEK"),
            Some(&entry_id),
        )
        .await;

    assert_eq!(corrected.status, StatusCode::CREATED, "{}", corrected.body);
    assert_eq!(corrected.body["totals"]["spent"], json!([]));
    let entries = corrected.body["entries"].as_array().unwrap();
    let original = entries
        .iter()
        .find(|entry| entry["id"] == entry_id.as_str())
        .unwrap();
    let correction = entries
        .iter()
        .find(|entry| entry["id"] != entry_id.as_str())
        .unwrap();
    assert_eq!(original["corrected_by_entry_id"], correction["id"]);
    assert_eq!(correction["corrects_entry_id"], entry_id.as_str());
}

#[sqlx::test]
async fn a_correction_in_another_currency_is_rejected(db: PgPool) {
    let plan = plan(&db).await;
    let recorded = plan
        .record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;
    let entry_id = recorded.body["entries"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let response = plan
        .record(
            "campaign",
            &plan.campaign,
            money(-40_000, "USD"),
            Some(&entry_id),
        )
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn an_entry_is_corrected_only_once(db: PgPool) {
    let plan = plan(&db).await;
    let recorded = plan
        .record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;
    let entry_id = recorded.body["entries"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    plan.record(
        "campaign",
        &plan.campaign,
        money(-40_000, "SEK"),
        Some(&entry_id),
    )
    .await;

    let second = plan
        .record(
            "campaign",
            &plan.campaign,
            money(-40_000, "SEK"),
            Some(&entry_id),
        )
        .await;

    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(plan.overview().await["totals"]["spent"], json!([]));
}

#[sqlx::test]
async fn a_correction_is_charged_to_what_it_corrects(db: PgPool) {
    let plan = plan(&db).await;
    let recorded = plan
        .record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;
    let entry_id = recorded.body["entries"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let response = plan
        .record("brand", &plan.brand, money(-40_000, "SEK"), Some(&entry_id))
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn ledger_entries_cannot_be_changed_or_deleted(db: PgPool) {
    let plan = plan(&db).await;
    plan.record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;

    let update = sqlx::query("update ledger_entries set amount_minor = 1")
        .execute(&db)
        .await;
    let delete = sqlx::query("delete from ledger_entries").execute(&db).await;

    assert!(update.is_err());
    assert!(delete.is_err());
}

#[sqlx::test]
async fn what_has_recorded_spend_cannot_be_deleted(db: PgPool) {
    let plan = plan(&db).await;
    plan.record("group", &plan.group, money(40_000, "SEK"), None)
        .await;
    let group = format!("{}/groups/{}", plan.parabel, plan.group);
    let campaign = format!("{}/campaigns/{}", plan.parabel, plan.campaign);

    let group_delete = plan.member.call("DELETE", &group, None).await;
    let campaign_delete = plan.member.call("DELETE", &campaign, None).await;

    assert_eq!(group_delete.status, StatusCode::CONFLICT);
    assert_eq!(campaign_delete.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn deleting_a_campaign_removes_its_budget_lines(db: PgPool) {
    let plan = plan(&db).await;
    plan.add_line("group", &plan.group, money(100_000, "SEK"))
        .await;

    let deleted = plan
        .member
        .call(
            "DELETE",
            &format!("{}/campaigns/{}", plan.parabel, plan.campaign),
            None,
        )
        .await;

    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let overview = plan.overview().await;
    assert_eq!(overview["lines"], json!([]));
    assert_eq!(overview["totals"]["planned"], json!([]));
}

#[sqlx::test]
async fn a_budget_line_is_edited_and_moved_to_another_target(db: PgPool) {
    let plan = plan(&db).await;
    let created = plan
        .add_line("group", &plan.group, money(100_000, "SEK"))
        .await;
    let line_id = created.body["lines"][0]["id"].as_str().unwrap();

    let updated = plan
        .member
        .call(
            "PUT",
            &format!("{}/budget-lines/{line_id}", plan.parabel),
            Some(json!({
                "target": { "kind": "brand", "id": plan.brand },
                "name": "Always on",
                "amount": money(5_000, "SEK")
            })),
        )
        .await;

    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.body["lines"][0]["name"], "Always on");
    assert_eq!(
        updated.body["brands"][0]["campaigns"][0]["totals"]["planned"],
        json!([])
    );
    assert_eq!(
        updated.body["brands"][0]["totals"]["planned"],
        json!([money(5_000, "SEK")])
    );
}

#[sqlx::test]
async fn a_budget_line_is_deleted(db: PgPool) {
    let plan = plan(&db).await;
    let created = plan
        .add_line("campaign", &plan.campaign, money(100_000, "SEK"))
        .await;
    let line_id = created.body["lines"][0]["id"].as_str().unwrap();

    let deleted = plan
        .member
        .call(
            "DELETE",
            &format!("{}/budget-lines/{line_id}", plan.parabel),
            None,
        )
        .await;

    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.body["lines"], json!([]));
}

#[sqlx::test]
async fn invalid_amounts_are_rejected(db: PgPool) {
    let plan = plan(&db).await;

    let negative_plan = plan
        .add_line("campaign", &plan.campaign, money(-1, "SEK"))
        .await;
    let zero_entry = plan
        .record("campaign", &plan.campaign, money(0, "SEK"), None)
        .await;
    let huge_entry = plan
        .record(
            "campaign",
            &plan.campaign,
            money(1_000_000_000_001, "SEK"),
            None,
        )
        .await;
    let lowest_entry = plan
        .record("campaign", &plan.campaign, money(i64::MIN, "SEK"), None)
        .await;
    let bad_currency = plan
        .add_line("campaign", &plan.campaign, money(1, "sek"))
        .await;

    for response in [
        negative_plan,
        zero_entry,
        huge_entry,
        lowest_entry,
        bad_currency,
    ] {
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            response.body
        );
    }
}

#[sqlx::test]
async fn money_cannot_target_or_correct_another_organisations_plan(db: PgPool) {
    let plan = plan(&db).await;
    let recorded = plan
        .record("campaign", &plan.campaign, money(40_000, "SEK"), None)
        .await;
    let entry_id = recorded.body["entries"][0]["id"].as_str().unwrap();
    let norclin_brand = plan
        .member
        .call(
            "POST",
            &format!("{}/brands", plan.norclin),
            Some(json!({ "name": "Norclin" })),
        )
        .await
        .body["id"]
        .clone();

    let line_on_foreign_campaign = plan
        .member
        .call(
            "POST",
            &format!("{}/budget-lines", plan.norclin),
            Some(json!({ "target": { "kind": "campaign", "id": plan.campaign }, "name": "Fees", "amount": money(1, "SEK") })),
        )
        .await;
    let foreign_correction = plan
        .member
        .call(
            "POST",
            &format!("{}/ledger", plan.norclin),
            Some(json!({
                "target": { "kind": "brand", "id": norclin_brand },
                "occurred_on": "2027-03-02",
                "amount": money(-40_000, "SEK"),
                "counterparty": "A streamer",
                "category": "creator_fees",
                "description": "",
                "corrects_entry_id": entry_id
            })),
        )
        .await;
    let norclin_overview = plan
        .member
        .call("GET", &format!("{}/budget", plan.norclin), None)
        .await;

    assert_eq!(line_on_foreign_campaign.status, StatusCode::NOT_FOUND);
    assert_eq!(foreign_correction.status, StatusCode::NOT_FOUND);
    assert_eq!(norclin_overview.body["entries"], json!([]));
}

async fn add_party(plan: &Plan, organisation: &str, name: &str) -> String {
    let input = json!({
        "kind": "person", "name": name, "notes": "", "pipeline_stage": null, "identities": []
    });
    let created = plan
        .member
        .call("POST", &format!("{organisation}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    created.body["id"].as_str().unwrap().to_owned()
}

impl Plan {
    async fn record_paid_to(&self, party: &str) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/ledger", self.parabel),
                Some(json!({
                    "target": { "kind": "group", "id": self.group },
                    "occurred_on": "2027-03-02",
                    "amount": money(5_000, "SEK"),
                    "counterparty": "Yara",
                    "party_id": party,
                    "category": "creator_fees",
                    "description": "",
                    "corrects_entry_id": null
                })),
            )
            .await
    }
}

#[sqlx::test]
async fn an_entry_can_name_the_party_it_was_paid_to(db: PgPool) {
    let plan = plan(&db).await;
    let yara = add_party(&plan, &plan.parabel, "Yara").await;
    plan.record("group", &plan.group, money(100, "SEK"), None)
        .await;

    let recorded = plan.record_paid_to(&yara).await;

    assert_eq!(recorded.status, StatusCode::CREATED, "{}", recorded.body);
    let party_ids: Vec<&Value> = recorded.body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| &entry["party_id"])
        .collect();
    assert!(party_ids.contains(&&json!(yara)), "{party_ids:?}");
    assert!(party_ids.contains(&&Value::Null), "{party_ids:?}");
}

#[sqlx::test]
async fn an_entry_cannot_name_a_party_of_another_organisation(db: PgPool) {
    let plan = plan(&db).await;
    let outsider = add_party(&plan, &plan.norclin, "Outsider").await;

    let recorded = plan.record_paid_to(&outsider).await;

    assert_eq!(recorded.status, StatusCode::NOT_FOUND);
    assert_eq!(plan.overview().await["entries"], json!([]));
}

#[sqlx::test]
async fn a_party_with_recorded_spend_cannot_be_deleted(db: PgPool) {
    let plan = plan(&db).await;
    let yara = add_party(&plan, &plan.parabel, "Yara").await;
    plan.record_paid_to(&yara).await;

    let deleted = plan
        .member
        .call("DELETE", &format!("{}/parties/{yara}", plan.parabel), None)
        .await;

    assert_eq!(deleted.status, StatusCode::CONFLICT);
    assert_eq!(
        plan.overview().await["entries"][0]["party_id"],
        yara.as_str()
    );
}

#[sqlx::test]
async fn a_correction_names_the_party_of_the_entry_it_corrects(db: PgPool) {
    let plan = plan(&db).await;
    let yara = add_party(&plan, &plan.parabel, "Yara").await;
    let alva = add_party(&plan, &plan.parabel, "Alva").await;
    let recorded = plan.record_paid_to(&yara).await;
    let entry = recorded.body["entries"][0]["id"].as_str().unwrap();
    let correction = |party: Value| {
        json!({
            "target": { "kind": "group", "id": plan.group },
            "occurred_on": "2027-03-02",
            "amount": money(-5_000, "SEK"),
            "counterparty": "Yara",
            "party_id": party,
            "category": "creator_fees",
            "description": "",
            "corrects_entry_id": entry
        })
    };
    let uri = format!("{}/ledger", plan.parabel);

    let to_another = plan
        .member
        .call("POST", &uri, Some(correction(json!(alva))))
        .await;
    let to_nobody = plan
        .member
        .call("POST", &uri, Some(correction(Value::Null)))
        .await;
    let to_the_same = plan
        .member
        .call("POST", &uri, Some(correction(json!(yara))))
        .await;

    assert_eq!(to_another.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(to_nobody.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        to_the_same.status,
        StatusCode::CREATED,
        "{}",
        to_the_same.body
    );
}
