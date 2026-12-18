mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

/// A member of Norclin and Parabel. Parabel's brand Aeriasong has the
/// campaign Launch (ten days from 2027-03-01), the duration-only campaigns
/// Tour and Demo, and the undated campaign Festival. The brand Studio has
/// nothing yet.
struct Plan {
    member: Member,
    parabel: String,
    norclin: String,
    brand: String,
    studio: String,
    launch: String,
    tour: String,
    demo: String,
}

async fn create(member: &Member, path: &str, body: Value) -> String {
    let response = member.call("POST", path, Some(body)).await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

async fn plan(db: &PgPool) -> Plan {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let brands = format!("{parabel}/brands");
    let brand = create(&member, &brands, json!({ "name": "Aeriasong" })).await;
    let studio = create(&member, &brands, json!({ "name": "Studio" })).await;
    let campaigns = format!("{parabel}/campaigns");
    let campaign = |name: &str, timing: Value| json!({ "brand_id": brand, "name": name, "goal": "", "timing": timing });
    let launch = create(
        &member,
        &campaigns,
        campaign(
            "Launch",
            json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": 10 }),
        ),
    )
    .await;
    let duration_only = json!({ "kind": "duration_only", "duration_days": 14 });
    let tour = create(&member, &campaigns, campaign("Tour", duration_only.clone())).await;
    let demo = create(&member, &campaigns, campaign("Demo", duration_only)).await;
    create(
        &member,
        &campaigns,
        campaign("Festival", json!({ "kind": "undated" })),
    )
    .await;
    Plan {
        member,
        parabel,
        norclin,
        brand,
        studio,
        launch,
        tour,
        demo,
    }
}

impl Plan {
    async fn timeline(&self) -> Value {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/brands/{}/timeline", self.parabel, self.brand),
                None,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body
    }

    async fn put(&self, path: &str, body: Value) -> Response {
        self.member
            .call("PUT", &format!("{}{path}", self.parabel), Some(body))
            .await
    }

    /// Adds a task to Launch due as given and returns its id.
    async fn launch_task(&self, due: Value) -> String {
        let added = self
            .member
            .call(
                "POST",
                &format!("{}/tasks", self.parabel),
                Some(json!({
                    "attachment": {
                        "kind": "campaign", "campaign_id": self.launch,
                        "phase_id": null, "group_id": null
                    },
                    "title": "Send keys",
                    "notes": "",
                    "due": due,
                    "assignee_id": null
                })),
            )
            .await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
        added.body["tasks"][0]["id"].as_str().unwrap().to_owned()
    }
}

fn names(campaigns: &Value) -> Vec<&str> {
    campaigns
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["campaign"]["name"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn campaigns_are_laid_out_by_what_is_known_about_their_timing(db: PgPool) {
    let plan = plan(&db).await;

    let timeline = plan.timeline().await;

    assert_eq!(names(&timeline["dated"]), ["Launch"]);
    assert_eq!(names(&timeline["lane"]), ["Demo", "Tour"]);
    assert_eq!(names(&timeline["undated"]), ["Festival"]);
}

#[sqlx::test]
async fn the_timeline_shows_only_the_brands_own_tasks(db: PgPool) {
    let plan = plan(&db).await;
    plan.launch_task(json!({ "kind": "unscheduled" })).await;
    plan.member
        .call(
            "POST",
            &format!("{}/tasks", plan.parabel),
            Some(json!({
                "attachment": { "kind": "brand", "brand_id": plan.studio },
                "title": "Studio newsletter",
                "notes": "",
                "due": { "kind": "unscheduled" },
                "assignee_id": null
            })),
        )
        .await;

    let timeline = plan.timeline().await;

    let titles: Vec<&str> = timeline["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Send keys"]);
}

#[sqlx::test]
async fn moving_a_campaign_keeps_its_length(db: PgPool) {
    let plan = plan(&db).await;

    let moved = plan
        .put(
            &format!("/campaigns/{}/start", plan.launch),
            json!({ "starts_on": "2027-04-05" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    let launch = &moved.body["dated"][0]["campaign"];
    assert_eq!(launch["timing"]["starts_on"], "2027-04-05");
    assert_eq!(launch["ends_on"], "2027-04-14");
}

#[sqlx::test]
async fn a_pinned_campaign_stays_where_it_is(db: PgPool) {
    let plan = plan(&db).await;
    plan.put(
        &format!("/campaigns/{}/pinned", plan.launch),
        json!({ "pinned": true }),
    )
    .await;

    let moved = plan
        .put(
            &format!("/campaigns/{}/start", plan.launch),
            json!({ "starts_on": "2027-04-05" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::CONFLICT);
    let launch = &plan.timeline().await["dated"][0]["campaign"];
    assert_eq!(launch["timing"]["starts_on"], "2027-03-01");
    assert_eq!(launch["pinned"], true);
}

#[sqlx::test]
async fn an_unpinned_campaign_moves_again(db: PgPool) {
    let plan = plan(&db).await;
    let pinned = format!("/campaigns/{}/pinned", plan.launch);
    plan.put(&pinned, json!({ "pinned": true })).await;
    plan.put(&pinned, json!({ "pinned": false })).await;

    let moved = plan
        .put(
            &format!("/campaigns/{}/start", plan.launch),
            json!({ "starts_on": "2027-04-05" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
}

#[sqlx::test]
async fn a_task_due_on_a_campaign_day_moves_to_another_campaign_day(db: PgPool) {
    let plan = plan(&db).await;
    let task = plan
        .launch_task(json!({ "kind": "campaign_day", "day": 2 }))
        .await;

    let moved = plan
        .put(
            &format!("/tasks/{task}/due-on"),
            json!({ "on": "2027-03-05" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    let moved_task = &moved.body["tasks"][0];
    assert_eq!(
        moved_task["due"],
        json!({ "kind": "campaign_day", "day": 5 })
    );
    assert_eq!(moved_task["due_on"], "2027-03-05");
}

#[sqlx::test]
async fn a_task_due_on_a_date_moves_to_another_date(db: PgPool) {
    let plan = plan(&db).await;
    let task = plan
        .launch_task(json!({ "kind": "date", "on": "2027-03-02" }))
        .await;

    let moved = plan
        .put(
            &format!("/tasks/{task}/due-on"),
            json!({ "on": "2027-02-20" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    assert_eq!(
        moved.body["tasks"][0]["due"],
        json!({ "kind": "date", "on": "2027-02-20" })
    );
}

#[sqlx::test]
async fn a_campaign_day_task_cannot_move_before_its_campaign(db: PgPool) {
    let plan = plan(&db).await;
    let task = plan
        .launch_task(json!({ "kind": "campaign_day", "day": 2 }))
        .await;

    let moved = plan
        .put(
            &format!("/tasks/{task}/due-on"),
            json!({ "on": "2027-02-28" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_pinned_task_stays_where_it_is(db: PgPool) {
    let plan = plan(&db).await;
    let task = plan
        .launch_task(json!({ "kind": "date", "on": "2027-03-02" }))
        .await;
    let pinned = plan
        .put(&format!("/tasks/{task}/pinned"), json!({ "pinned": true }))
        .await;

    let moved = plan
        .put(
            &format!("/tasks/{task}/due-on"),
            json!({ "on": "2027-03-09" }),
        )
        .await;

    assert_eq!(pinned.body["tasks"][0]["pinned"], true);
    assert_eq!(moved.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn the_unscheduled_lane_is_ordered_by_hand(db: PgPool) {
    let plan = plan(&db).await;

    let ordered = plan
        .put(
            &format!("/brands/{}/lane-order", plan.brand),
            json!({ "campaign_ids": [plan.tour, plan.demo] }),
        )
        .await;

    assert_eq!(ordered.status, StatusCode::OK, "{}", ordered.body);
    assert_eq!(names(&ordered.body["lane"]), ["Tour", "Demo"]);
}

#[sqlx::test]
async fn a_lane_order_must_name_each_duration_only_campaign_once(db: PgPool) {
    let plan = plan(&db).await;

    let ordered = plan
        .put(
            &format!("/brands/{}/lane-order", plan.brand),
            json!({ "campaign_ids": [plan.tour, plan.launch] }),
        )
        .await;

    assert_eq!(ordered.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn another_organisations_brand_has_no_timeline_here(db: PgPool) {
    let plan = plan(&db).await;

    let response = plan
        .member
        .call(
            "GET",
            &format!("{}/brands/{}/timeline", plan.norclin, plan.brand),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn moving_a_campaign_leaves_its_pinned_tasks_on_their_dates(db: PgPool) {
    let plan = plan(&db).await;
    let task = plan
        .launch_task(json!({ "kind": "campaign_day", "day": 5 }))
        .await;
    plan.put(&format!("/tasks/{task}/pinned"), json!({ "pinned": true }))
        .await;

    let moved = plan
        .put(
            &format!("/campaigns/{}/start", plan.launch),
            json!({ "starts_on": "2027-04-05" }),
        )
        .await;

    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    assert_eq!(moved.body["tasks"][0]["due_on"], "2027-03-05");
}

#[sqlx::test]
async fn a_campaign_back_in_the_lane_follows_the_campaigns_placed_there(db: PgPool) {
    let plan = plan(&db).await;
    plan.put(
        &format!("/brands/{}/lane-order", plan.brand),
        json!({ "campaign_ids": [plan.demo, plan.tour] }),
    )
    .await;
    plan.put(
        &format!("/campaigns/{}/start", plan.demo),
        json!({ "starts_on": "2027-06-01" }),
    )
    .await;

    plan.put(
        &format!("/campaigns/{}", plan.demo),
        json!({
            "brand_id": plan.brand,
            "name": "Demo",
            "goal": "",
            "timing": { "kind": "duration_only", "duration_days": 14 }
        }),
    )
    .await;

    assert_eq!(names(&plan.timeline().await["lane"]), ["Tour", "Demo"]);
}
