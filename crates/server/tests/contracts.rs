mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

/// A member of Norclin and Parabel, with the brand Aeriasong in Parabel,
/// its campaign Launch starting 2027-03-01, the group Streamers in that
/// campaign, and the party Yara.
struct Deal {
    member: Member,
    parabel: String,
    norclin: String,
    campaign: String,
    group: String,
    party: String,
}

fn id_of(response: &Response) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

async fn add_party(member: &Member, organisation: &str, name: &str) -> String {
    let input = json!({
        "kind": "person", "name": name, "notes": "", "pipeline_stage": null, "identities": []
    });
    let created = member
        .call("POST", &format!("{organisation}/parties"), Some(input))
        .await;
    id_of(&created)
}

async fn add_group(member: &Member, organisation: &str, campaign: &str, name: &str) -> String {
    let detail = member
        .call(
            "POST",
            &format!("{organisation}/campaigns/{campaign}/groups"),
            Some(json!({ "name": name, "criteria": "" })),
        )
        .await;
    assert_eq!(detail.status, StatusCode::CREATED, "{}", detail.body);
    detail.body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == name)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn deal(db: &PgPool) -> Deal {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let brand = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let brand = id_of(&brand);
    let timing = json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 });
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand, "name": "Launch", "goal": "", "timing": timing })),
        )
        .await;
    let campaign = id_of(&campaign);
    let group = add_group(&member, &parabel, &campaign, "Streamers").await;
    let party = add_party(&member, &parabel, "Yara").await;
    Deal {
        member,
        parabel,
        norclin,
        campaign,
        group,
        party,
    }
}

fn money(amount_minor: i64, currency: &str) -> Value {
    json!({ "amount_minor": amount_minor, "currency": currency })
}

fn deliverable(description: &str, due: Value) -> Value {
    let mut deliverable = json!({
        "description": description,
        "kind": "other",
        "duration_minutes": null,
        "status": "pending",
        "evidence": ""
    });
    deliverable["due"] = due;
    deliverable
}

impl Deal {
    fn contract(&self, fee: Value, status: &str) -> Value {
        let mut contract = json!({
            "party_id": self.party, "group_id": self.group, "terms": "", "status": status
        });
        contract["fee"] = fee;
        contract
    }

    async fn post(&self, path: &str, input: Value) -> Response {
        self.member
            .call("POST", &format!("{}{path}", self.parabel), Some(input))
            .await
    }

    async fn put(&self, path: &str, input: Value) -> Response {
        self.member
            .call("PUT", &format!("{}{path}", self.parabel), Some(input))
            .await
    }

    /// Calls the API of Norclin, the organisation the deal is not in.
    async fn elsewhere(&self, method: &str, path: &str, body: Option<Value>) -> Response {
        self.member
            .call(method, &format!("{}{path}", self.norclin), body)
            .await
    }

    /// Makes a contract with Yara for the Streamers group and returns its id.
    async fn sign(&self, fee: Value, status: &str) -> String {
        let board = self.post("/contracts", self.contract(fee, status)).await;
        assert_eq!(board.status, StatusCode::CREATED, "{}", board.body);
        board.body["contracts"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn board(&self) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}/contracts", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        response.body
    }

    async fn budget(&self) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}/budget", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        response.body
    }
}

#[sqlx::test]
async fn a_contract_names_its_party_and_where_its_group_sits(db: PgPool) {
    let deal = deal(&db).await;
    let mut input = deal.contract(money(500_000, "SEK"), "draft");
    input["terms"] = json!("Two streams in launch week.");

    let board = deal.post("/contracts", input).await;

    assert_eq!(board.status, StatusCode::CREATED, "{}", board.body);
    let contract = &board.body["contracts"][0];
    assert_eq!(contract["party_id"], deal.party.as_str());
    assert_eq!(contract["party_name"], "Yara");
    assert_eq!(contract["group_id"], deal.group.as_str());
    assert_eq!(contract["group_name"], "Streamers");
    assert_eq!(contract["campaign_id"], deal.campaign.as_str());
    assert_eq!(contract["campaign_name"], "Launch");
    assert_eq!(contract["brand_name"], "Aeriasong");
    assert_eq!(contract["fee"], money(500_000, "SEK"));
    assert_eq!(contract["terms"], "Two streams in launch week.");
    assert_eq!(contract["status"], "draft");
    assert_eq!(contract["deliverables"], json!([]));
}

#[sqlx::test]
async fn the_board_offers_every_party_and_group_to_contract(db: PgPool) {
    let deal = deal(&db).await;
    add_party(&deal.member, &deal.parabel, "Alva").await;

    let board = deal.board().await;

    assert_eq!(board["contracts"], json!([]));
    let party_names: Vec<&str> = board["parties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|party| party["name"].as_str().unwrap())
        .collect();
    assert_eq!(party_names, ["Alva", "Yara"]);
    assert_eq!(
        board["groups"],
        json!([{
            "id": deal.group, "name": "Streamers", "campaign_name": "Launch",
            "brand_name": "Aeriasong"
        }])
    );
}

#[sqlx::test]
async fn deliverables_are_listed_by_the_date_they_fall_on(db: PgPool) {
    let deal = deal(&db).await;
    let contract = deal.sign(money(1, "SEK"), "signed").await;
    let path = format!("/contracts/{contract}/deliverables");
    deal.post(
        &path,
        deliverable("Whenever", json!({ "kind": "unscheduled" })),
    )
    .await;
    deal.post(
        &path,
        deliverable("Day ten", json!({ "kind": "campaign_day", "day": 10 })),
    )
    .await;
    let dated = json!({ "kind": "date", "on": "2027-03-05" });

    let board = deal.post(&path, deliverable("Fifth of March", dated)).await;

    assert_eq!(board.status, StatusCode::CREATED, "{}", board.body);
    let listed: Vec<(&str, Option<&str>)> = board.body["contracts"][0]["deliverables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["description"].as_str().unwrap(),
                item["due_on"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("Fifth of March", Some("2027-03-05")),
            ("Day ten", Some("2027-03-10")),
            ("Whenever", None)
        ]
    );
}

#[sqlx::test]
async fn a_deliverable_is_verified_with_its_evidence(db: PgPool) {
    let deal = deal(&db).await;
    let contract = deal.sign(money(1, "SEK"), "signed").await;
    let added = deal
        .post(
            &format!("/contracts/{contract}/deliverables"),
            deliverable("Stream the demo", json!({ "kind": "unscheduled" })),
        )
        .await;
    let id = added.body["contracts"][0]["deliverables"][0]["id"]
        .as_str()
        .unwrap();
    let verified = json!({
        "description": "Stream the demo",
        "kind": "stream",
        "duration_minutes": 120,
        "due": { "kind": "unscheduled" },
        "status": "verified",
        "evidence": "https://vods.example/123 from 0:10 to 2:15"
    });

    let board = deal.put(&format!("/deliverables/{id}"), verified).await;

    assert_eq!(board.status, StatusCode::OK, "{}", board.body);
    let shown = &board.body["contracts"][0]["deliverables"][0];
    assert_eq!(shown["status"], "verified");
    assert_eq!(shown["duration_minutes"], 120);
    assert_eq!(shown["kind"], "stream");
    assert_eq!(
        shown["evidence"],
        "https://vods.example/123 from 0:10 to 2:15"
    );
}

#[sqlx::test]
async fn deleting_a_contract_takes_its_deliverables_along(db: PgPool) {
    let deal = deal(&db).await;
    let contract = deal.sign(money(1, "SEK"), "draft").await;
    let added = deal
        .post(
            &format!("/contracts/{contract}/deliverables"),
            deliverable("Stream", json!({ "kind": "unscheduled" })),
        )
        .await;
    let deliverable_id = added.body["contracts"][0]["deliverables"][0]["id"]
        .as_str()
        .unwrap();

    let board = deal
        .member
        .call(
            "DELETE",
            &format!("{}/contracts/{contract}", deal.parabel),
            None,
        )
        .await;
    let orphan = deal
        .member
        .call(
            "DELETE",
            &format!("{}/deliverables/{deliverable_id}", deal.parabel),
            None,
        )
        .await;

    assert_eq!(board.status, StatusCode::OK);
    assert_eq!(board.body["contracts"], json!([]));
    assert_eq!(orphan.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn only_signed_contracts_commit_their_fee_up_the_hierarchy(db: PgPool) {
    let deal = deal(&db).await;
    let other_group = add_group(&deal.member, &deal.parabel, &deal.campaign, "Headliner").await;
    deal.sign(money(100_000, "SEK"), "signed").await;
    deal.sign(money(20_000, "USD"), "signed").await;
    deal.sign(money(7_000, "SEK"), "draft").await;
    deal.sign(money(9_000, "SEK"), "cancelled").await;
    let mut headliner = deal.contract(money(50_000, "SEK"), "signed");
    headliner["group_id"] = json!(other_group);
    deal.post("/contracts", headliner).await;

    let budget = deal.budget().await;

    let brand = &budget["brands"][0];
    let campaign = &brand["campaigns"][0];
    let committed_of = |group_name: &str| {
        campaign["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == group_name)
            .unwrap()["totals"]["committed"]
            .clone()
    };
    assert_eq!(
        committed_of("Streamers"),
        json!([money(100_000, "SEK"), money(20_000, "USD")])
    );
    assert_eq!(committed_of("Headliner"), json!([money(50_000, "SEK")]));
    let rolled_up = json!([money(150_000, "SEK"), money(20_000, "USD")]);
    assert_eq!(campaign["totals"]["committed"], rolled_up);
    assert_eq!(brand["totals"]["committed"], rolled_up);
    assert_eq!(budget["totals"]["committed"], rolled_up);
}

#[sqlx::test]
async fn a_party_or_group_with_a_contract_cannot_be_deleted(db: PgPool) {
    let deal = deal(&db).await;
    deal.sign(money(1, "SEK"), "draft").await;

    let party = deal
        .member
        .call(
            "DELETE",
            &format!("{}/parties/{}", deal.parabel, deal.party),
            None,
        )
        .await;
    let group = deal
        .member
        .call(
            "DELETE",
            &format!("{}/groups/{}", deal.parabel, deal.group),
            None,
        )
        .await;
    let campaign = deal
        .member
        .call(
            "DELETE",
            &format!("{}/campaigns/{}", deal.parabel, deal.campaign),
            None,
        )
        .await;

    assert_eq!(party.status, StatusCode::CONFLICT);
    assert_eq!(group.status, StatusCode::CONFLICT);
    assert_eq!(campaign.status, StatusCode::CONFLICT);
    assert_eq!(deal.board().await["contracts"].as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn a_party_page_lists_only_that_partys_contracts(db: PgPool) {
    let deal = deal(&db).await;
    let alva = add_party(&deal.member, &deal.parabel, "Alva").await;
    deal.sign(money(1, "SEK"), "signed").await;
    let mut with_alva = deal.contract(money(2, "SEK"), "draft");
    with_alva["party_id"] = json!(alva);
    deal.post("/contracts", with_alva).await;

    let of_alva = deal
        .member
        .call(
            "GET",
            &format!("{}/parties/{alva}/contracts", deal.parabel),
            None,
        )
        .await;

    assert_eq!(of_alva.status, StatusCode::OK);
    let contracts = of_alva.body.as_array().unwrap();
    assert_eq!(contracts.len(), 1);
    assert_eq!(contracts[0]["party_name"], "Alva");
    assert_eq!(contracts[0]["fee"], money(2, "SEK"));
}

#[sqlx::test]
async fn invalid_contracts_and_deliverables_are_rejected(db: PgPool) {
    let deal = deal(&db).await;
    let contract = deal.sign(money(1, "SEK"), "draft").await;
    let path = format!("/contracts/{contract}/deliverables");
    let mut too_long = deliverable("Stream", json!({ "kind": "unscheduled" }));
    too_long["duration_minutes"] = json!(65_536);

    let negative_fee = deal
        .post("/contracts", deal.contract(money(-1, "SEK"), "draft"))
        .await;
    let unknown_status = deal
        .post("/contracts", deal.contract(money(1, "SEK"), "agreed"))
        .await;
    let blank = deal
        .post(&path, deliverable(" ", json!({ "kind": "unscheduled" })))
        .await;
    let day_zero = deal
        .post(
            &path,
            deliverable("Stream", json!({ "kind": "campaign_day", "day": 0 })),
        )
        .await;
    let too_long = deal.post(&path, too_long).await;

    for response in [negative_fee, unknown_status, blank, day_zero, too_long] {
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            response.body
        );
    }
    let board = deal.board().await;
    assert_eq!(board["contracts"].as_array().unwrap().len(), 1);
    assert_eq!(board["contracts"][0]["deliverables"], json!([]));
}

#[sqlx::test]
async fn contracts_of_another_organisation_do_not_exist(db: PgPool) {
    let deal = deal(&db).await;
    let contract = deal.sign(money(1, "SEK"), "signed").await;
    let added = deal
        .post(
            &format!("/contracts/{contract}/deliverables"),
            deliverable("Stream", json!({ "kind": "unscheduled" })),
        )
        .await;
    let deliverable_id = added.body["contracts"][0]["deliverables"][0]["id"]
        .as_str()
        .unwrap();
    let input = deal.contract(money(2, "SEK"), "signed");
    let item = deliverable("Taken over", json!({ "kind": "unscheduled" }));
    let contract_path = format!("/contracts/{contract}");
    let deliverables_path = format!("/contracts/{contract}/deliverables");
    let deliverable_path = format!("/deliverables/{deliverable_id}");

    let created = deal
        .elsewhere("POST", "/contracts", Some(input.clone()))
        .await;
    let updated = deal.elsewhere("PUT", &contract_path, Some(input)).await;
    let deleted = deal.elsewhere("DELETE", &contract_path, None).await;
    let added = deal
        .elsewhere("POST", &deliverables_path, Some(item.clone()))
        .await;
    let changed = deal.elsewhere("PUT", &deliverable_path, Some(item)).await;
    let removed = deal.elsewhere("DELETE", &deliverable_path, None).await;
    let board = deal.elsewhere("GET", "/contracts", None).await;
    let of_party = deal
        .elsewhere("GET", &format!("/parties/{}/contracts", deal.party), None)
        .await;

    for response in [created, updated, deleted, added, changed, removed] {
        assert_eq!(response.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(
        board.body,
        json!({ "contracts": [], "parties": [], "groups": [] })
    );
    assert_eq!(of_party.body, json!([]));
    let untouched = deal.board().await;
    assert_eq!(untouched["contracts"][0]["fee"], money(1, "SEK"));
    assert_eq!(
        untouched["contracts"][0]["deliverables"][0]["description"],
        "Stream"
    );
}
