mod support;

use axum::http::StatusCode;
use campaigen_server::accounts::{self, Email};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";

/// A member of Norclin and Parabel. Parabel has the brand Aeriasong with the
/// campaign Launch (from 2027-03-01) and the undated campaign Festival;
/// Launch has the phase Outreach and the group Streamers.
struct Plan {
    member: Member,
    parabel: String,
    norclin: String,
    brand: String,
    launch: String,
    festival: String,
    phase: String,
    group: String,
}

async fn plan(db: &PgPool) -> Plan {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let id_of = |response: Response| response.body["id"].as_str().unwrap().to_owned();
    let brand = id_of(
        member
            .call(
                "POST",
                &format!("{parabel}/brands"),
                Some(json!({ "name": "Aeriasong" })),
            )
            .await,
    );
    let campaign = |name: &str, timing: Value| json!({ "brand_id": brand, "name": name, "goal": "", "timing": timing });
    let launch = id_of(
        member
            .call(
                "POST",
                &format!("{parabel}/campaigns"),
                Some(campaign(
                    "Launch",
                    json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": null }),
                )),
            )
            .await,
    );
    let festival = id_of(
        member
            .call(
                "POST",
                &format!("{parabel}/campaigns"),
                Some(campaign("Festival", json!({ "kind": "undated" }))),
            )
            .await,
    );
    let with_phase = member
        .call(
            "POST",
            &format!("{parabel}/campaigns/{launch}/phases"),
            Some(json!({ "name": "Outreach", "start_day": null, "length_days": null })),
        )
        .await;
    let phase = with_phase.body["phases"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let with_group = member
        .call(
            "POST",
            &format!("{parabel}/campaigns/{launch}/groups"),
            Some(json!({ "name": "Streamers", "criteria": "" })),
        )
        .await;
    let group = with_group.body["groups"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    Plan {
        member,
        parabel,
        norclin,
        brand,
        launch,
        festival,
        phase,
        group,
    }
}

fn task(title: &str, attachment: Value, due: Value) -> Value {
    let mut task = json!({ "title": title, "notes": "", "assignee_id": null });
    task["attachment"] = attachment;
    task["due"] = due;
    task
}

fn on_campaign(campaign: &str) -> Value {
    json!({ "kind": "campaign", "campaign_id": campaign, "phase_id": null, "group_id": null })
}

fn unscheduled() -> Value {
    json!({ "kind": "unscheduled" })
}

impl Plan {
    async fn add(&self, task: Value) -> Response {
        self.member
            .call("POST", &format!("{}/tasks", self.parabel), Some(task))
            .await
    }

    async fn board(&self) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}/tasks", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        response.body
    }
}

fn titles(board: &Value) -> Vec<&str> {
    board["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["title"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn a_campaign_day_falls_on_a_date_once_the_campaign_has_one(db: PgPool) {
    let plan = plan(&db).await;
    let day_ten = json!({ "kind": "campaign_day", "day": 10 });
    plan.add(task(
        "Send keys",
        on_campaign(&plan.launch),
        day_ten.clone(),
    ))
    .await;
    plan.add(task("Book a booth", on_campaign(&plan.festival), day_ten))
        .await;

    let board = plan.board().await;

    let due_on = |title: &str| {
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["title"] == title)
            .unwrap()["due_on"]
            .clone()
    };
    assert_eq!(due_on("Send keys"), "2027-03-10");
    assert_eq!(due_on("Book a booth"), Value::Null);
}

#[sqlx::test]
async fn the_board_lists_open_tasks_by_due_date_then_done_ones(db: PgPool) {
    let plan = plan(&db).await;
    let brand = json!({ "kind": "brand", "brand_id": plan.brand });
    let on = |date: &str| json!({ "kind": "date", "on": date });
    plan.add(task("Someday", brand.clone(), unscheduled()))
        .await;
    plan.add(task("Later", brand.clone(), on("2027-05-01")))
        .await;
    let added = plan
        .add(task("Finished", brand.clone(), on("2027-01-01")))
        .await;
    plan.add(task("Sooner", brand, on("2027-04-01"))).await;
    let finished = added.body["tasks"][0]["id"].as_str().unwrap().to_owned();

    let done = plan
        .member
        .call(
            "PUT",
            &format!("{}/tasks/{finished}/done", plan.parabel),
            Some(json!({ "done": true })),
        )
        .await;

    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(
        titles(&done.body),
        ["Sooner", "Later", "Someday", "Finished"]
    );
    assert_eq!(done.body["tasks"][3]["done"], true);
}

#[sqlx::test]
async fn a_done_task_can_be_opened_again(db: PgPool) {
    let plan = plan(&db).await;
    let added = plan
        .add(task("Send keys", on_campaign(&plan.launch), unscheduled()))
        .await;
    let done_path = format!(
        "{}/tasks/{}/done",
        plan.parabel,
        added.body["tasks"][0]["id"].as_str().unwrap()
    );
    plan.member
        .call("PUT", &done_path, Some(json!({ "done": true })))
        .await;

    let reopened = plan
        .member
        .call("PUT", &done_path, Some(json!({ "done": false })))
        .await;

    assert_eq!(reopened.body["tasks"][0]["done"], false);
}

#[sqlx::test]
async fn a_task_names_where_it_belongs(db: PgPool) {
    let plan = plan(&db).await;
    let attachment = json!({
        "kind": "campaign",
        "campaign_id": plan.launch,
        "phase_id": plan.phase,
        "group_id": plan.group
    });

    let added = plan.add(task("Send keys", attachment, unscheduled())).await;

    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
    let task = &added.body["tasks"][0];
    assert_eq!(task["brand_name"], "Aeriasong");
    assert_eq!(task["campaign_name"], "Launch");
    assert_eq!(task["phase_name"], "Outreach");
    assert_eq!(task["group_name"], "Streamers");
}

#[sqlx::test]
async fn a_phase_or_group_must_belong_to_the_tasks_campaign(db: PgPool) {
    let plan = plan(&db).await;
    let with_phase_of_launch = json!({
        "kind": "campaign", "campaign_id": plan.festival, "phase_id": plan.phase, "group_id": null
    });
    let with_group_of_launch = json!({
        "kind": "campaign", "campaign_id": plan.festival, "phase_id": null, "group_id": plan.group
    });

    let phase_response = plan
        .add(task("Send keys", with_phase_of_launch, unscheduled()))
        .await;
    let group_response = plan
        .add(task("Send keys", with_group_of_launch, unscheduled()))
        .await;

    assert_eq!(phase_response.status, StatusCode::NOT_FOUND);
    assert_eq!(group_response.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_brand_task_cannot_be_due_on_a_campaign_day(db: PgPool) {
    let plan = plan(&db).await;

    let response = plan
        .add(task(
            "Post a short",
            json!({ "kind": "brand", "brand_id": plan.brand }),
            json!({ "kind": "campaign_day", "day": 3 }),
        ))
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn tasks_are_assigned_to_members_only(db: PgPool) {
    let plan = plan(&db).await;
    let outsider = Email::parse("outsider@example.com").unwrap();
    accounts::add_member(&db, "Norclin", &outsider)
        .await
        .unwrap();
    let outsider_id: Uuid = sqlx::query_scalar("select id from users where email = $1")
        .bind(outsider.as_str())
        .fetch_one(&db)
        .await
        .unwrap();
    let board = plan.board().await;
    let member_id = board["members"][0]["user_id"].clone();
    let assigned_to = |assignee: Value| {
        let mut task = task("Send keys", on_campaign(&plan.launch), unscheduled());
        task["assignee_id"] = assignee;
        task
    };

    let to_member = plan.add(assigned_to(member_id)).await;
    let to_outsider = plan.add(assigned_to(json!(outsider_id))).await;

    assert_eq!(board["members"].as_array().unwrap().len(), 1);
    assert_eq!(
        to_member.body["tasks"][0]["assignee"]["email"],
        "member@example.com"
    );
    assert_eq!(to_outsider.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn deleting_a_phase_keeps_its_tasks_in_the_campaign(db: PgPool) {
    let plan = plan(&db).await;
    let attachment = json!({
        "kind": "campaign", "campaign_id": plan.launch, "phase_id": plan.phase, "group_id": null
    });
    plan.add(task("Send keys", attachment, unscheduled())).await;

    plan.member
        .call(
            "DELETE",
            &format!("{}/phases/{}", plan.parabel, plan.phase),
            None,
        )
        .await;

    let board = plan.board().await;
    let task = &board["tasks"][0];
    assert_eq!(task["campaign_name"], "Launch");
    assert_eq!(task["phase_name"], Value::Null);
    assert_eq!(task["attachment"]["phase_id"], Value::Null);
}

/// Adds the task Send keys to Launch and returns its API path.
async fn send_keys(plan: &Plan) -> String {
    let added = plan
        .add(task("Send keys", on_campaign(&plan.launch), unscheduled()))
        .await;
    format!(
        "{}/tasks/{}",
        plan.parabel,
        added.body["tasks"][0]["id"].as_str().unwrap()
    )
}

#[sqlx::test]
async fn a_task_is_edited(db: PgPool) {
    let plan = plan(&db).await;
    let path = send_keys(&plan).await;

    let edited = plan
        .member
        .call(
            "PUT",
            &path,
            Some(task(
                "Send keys to streamers",
                on_campaign(&plan.festival),
                unscheduled(),
            )),
        )
        .await;

    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    assert_eq!(edited.body["tasks"][0]["title"], "Send keys to streamers");
    assert_eq!(edited.body["tasks"][0]["campaign_name"], "Festival");
}

#[sqlx::test]
async fn a_task_is_deleted(db: PgPool) {
    let plan = plan(&db).await;
    let path = send_keys(&plan).await;

    let deleted = plan.member.call("DELETE", &path, None).await;

    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.body["tasks"], json!([]));
}

#[sqlx::test]
async fn another_organisations_tasks_are_not_listed(db: PgPool) {
    let plan = plan(&db).await;
    send_keys(&plan).await;

    let norclin_board = plan
        .member
        .call("GET", &format!("{}/tasks", plan.norclin), None)
        .await;

    assert_eq!(norclin_board.body["tasks"], json!([]));
}

#[sqlx::test]
async fn another_organisations_task_cannot_be_deleted(db: PgPool) {
    let plan = plan(&db).await;
    let path = send_keys(&plan).await;
    let foreign_path = path.replace(&plan.parabel, &plan.norclin);

    let foreign_delete = plan.member.call("DELETE", &foreign_path, None).await;

    assert_eq!(foreign_delete.status, StatusCode::NOT_FOUND);
    assert_eq!(plan.board().await["tasks"].as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn a_task_cannot_belong_to_another_organisations_campaign(db: PgPool) {
    let plan = plan(&db).await;

    let response = plan
        .member
        .call(
            "POST",
            &format!("{}/tasks", plan.norclin),
            Some(task("Send keys", on_campaign(&plan.launch), unscheduled())),
        )
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
