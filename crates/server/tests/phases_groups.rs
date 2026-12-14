mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::Member;

const PARABEL: &str = "Parabel Game Studio";

/// A member of Parabel and Norclin with one campaign in Parabel, and the
/// Parabel and Norclin path prefixes.
async fn campaign(db: &PgPool, timing: Value) -> (Member, String, String, String) {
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
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand.body["id"], "name": "Launch", "goal": "", "timing": timing })),
        )
        .await;
    let campaign_path = format!(
        "{parabel}/campaigns/{}",
        campaign.body["id"].as_str().unwrap()
    );
    (member, parabel, norclin, campaign_path)
}

async fn add_phase(member: &Member, campaign_path: &str, phase: Value) -> Value {
    let response = member
        .call("POST", &format!("{campaign_path}/phases"), Some(phase))
        .await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body
}

fn phase_names(detail: &Value) -> Vec<&str> {
    detail["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| phase["name"].as_str().unwrap())
        .collect()
}

fn phase_ids(detail: &Value) -> Vec<Value> {
    detail["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| phase["id"].clone())
        .collect()
}

#[sqlx::test]
async fn phases_keep_the_order_they_were_added_in_until_reordered(db: PgPool) {
    let (member, _, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Outreach", "start_day": null, "length_days": null }),
    )
    .await;
    add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Announcement", "start_day": null, "length_days": null }),
    )
    .await;
    let detail = add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Launch week", "start_day": null, "length_days": null }),
    )
    .await;
    let ids = phase_ids(&detail);

    let reordered = member
        .call(
            "PUT",
            &format!("{campaign_path}/phase-order"),
            Some(json!({ "phase_ids": [ids[2], ids[0], ids[1]] })),
        )
        .await;

    assert_eq!(
        phase_names(&detail),
        ["Outreach", "Announcement", "Launch week"]
    );
    assert_eq!(reordered.status, StatusCode::OK);
    assert_eq!(
        phase_names(&reordered.body),
        ["Launch week", "Outreach", "Announcement"]
    );
}

#[sqlx::test]
async fn an_order_that_misses_or_repeats_a_phase_is_rejected(db: PgPool) {
    let (member, _, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Outreach", "start_day": null, "length_days": null }),
    )
    .await;
    let detail = add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Launch", "start_day": null, "length_days": null }),
    )
    .await;
    let ids = phase_ids(&detail);

    for order in [json!([ids[0]]), json!([ids[0], ids[0]])] {
        let response = member
            .call(
                "PUT",
                &format!("{campaign_path}/phase-order"),
                Some(json!({ "phase_ids": order })),
            )
            .await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[sqlx::test]
async fn phases_get_dates_once_the_campaign_has_one(db: PgPool) {
    let (member, _, _, campaign_path) =
        campaign(&db, json!({ "kind": "duration_only", "duration_days": 28 })).await;
    let before = add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Launch week", "start_day": 8, "length_days": 7 }),
    )
    .await;
    let campaign = &before["campaign"];

    let dated = member
        .call(
            "PUT",
            &campaign_path,
            Some(json!({
                "brand_id": campaign["brand_id"],
                "name": "Launch",
                "goal": "",
                "timing": { "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 }
            })),
        )
        .await;
    let after = member.call("GET", &campaign_path, None).await;

    assert_eq!(dated.status, StatusCode::OK);
    assert_eq!(before["phases"][0]["starts_on"], Value::Null);
    assert_eq!(after.body["phases"][0]["start_day"], 8);
    assert_eq!(after.body["phases"][0]["starts_on"], "2027-03-08");
    assert_eq!(after.body["phases"][0]["ends_on"], "2027-03-14");
}

async fn phase_path(member: &Member, parabel: &str, campaign_path: &str) -> String {
    let detail = add_phase(
        member,
        campaign_path,
        json!({ "name": "Outreach", "start_day": null, "length_days": null }),
    )
    .await;
    format!(
        "{parabel}/phases/{}",
        detail["phases"][0]["id"].as_str().unwrap()
    )
}

#[sqlx::test]
async fn a_phase_is_edited(db: PgPool) {
    let (member, parabel, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    let phase_path = phase_path(&member, &parabel, &campaign_path).await;

    let edited = member
        .call(
            "PUT",
            &phase_path,
            Some(json!({ "name": "Creator outreach", "start_day": 1, "length_days": 14 })),
        )
        .await;

    assert_eq!(edited.status, StatusCode::OK);
    assert_eq!(edited.body["phases"][0]["name"], "Creator outreach");
    assert_eq!(edited.body["phases"][0]["length_days"], 14);
}

#[sqlx::test]
async fn a_phase_is_deleted(db: PgPool) {
    let (member, parabel, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    let phase_path = phase_path(&member, &parabel, &campaign_path).await;

    let deleted = member.call("DELETE", &phase_path, None).await;

    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.body["phases"], json!([]));
}

#[sqlx::test]
async fn phases_added_at_the_same_moment_are_all_kept(db: PgPool) {
    let (member, _, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    let phases_path = format!("{campaign_path}/phases");
    let add = |name: &'static str| {
        member.call(
            "POST",
            &phases_path,
            Some(json!({ "name": name, "start_day": null, "length_days": null })),
        )
    };

    let responses = tokio::join!(add("One"), add("Two"), add("Three"), add("Four"));

    for response in [responses.0, responses.1, responses.2, responses.3] {
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    }
    let detail = member.call("GET", &campaign_path, None).await;
    assert_eq!(phase_ids(&detail.body).len(), 4);
}

async fn add_group(member: &Member, campaign_path: &str, name: &str, criteria: &str) -> Value {
    let response = member
        .call(
            "POST",
            &format!("{campaign_path}/groups"),
            Some(json!({ "name": name, "criteria": criteria })),
        )
        .await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body
}

fn group_names(detail: &Value) -> Vec<&str> {
    detail["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["name"].as_str().unwrap())
        .collect()
}

fn first_group_path(parabel: &str, detail: &Value) -> String {
    format!(
        "{parabel}/groups/{}",
        detail["groups"][0]["id"].as_str().unwrap()
    )
}

#[sqlx::test]
async fn groups_are_listed_by_name(db: PgPool) {
    let (member, _, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    add_group(
        &member,
        &campaign_path,
        "Small streamers",
        "50 to 500 viewers",
    )
    .await;

    let detail = add_group(&member, &campaign_path, "Headliner", "").await;

    assert_eq!(group_names(&detail), ["Headliner", "Small streamers"]);
    assert_eq!(detail["groups"][1]["criteria"], "50 to 500 viewers");
}

#[sqlx::test]
async fn a_second_group_with_the_same_name_is_refused(db: PgPool) {
    let (member, _, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    add_group(&member, &campaign_path, "Headliner", "").await;

    let duplicate = member
        .call(
            "POST",
            &format!("{campaign_path}/groups"),
            Some(json!({ "name": "Headliner", "criteria": "" })),
        )
        .await;

    assert_eq!(duplicate.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn a_group_cannot_be_renamed_onto_another(db: PgPool) {
    let (member, parabel, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    add_group(&member, &campaign_path, "Small streamers", "").await;
    let detail = add_group(&member, &campaign_path, "Headliner", "").await;

    let renamed_onto = member
        .call(
            "PUT",
            &first_group_path(&parabel, &detail),
            Some(json!({ "name": "Small streamers", "criteria": "" })),
        )
        .await;

    assert_eq!(renamed_onto.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn a_group_is_edited(db: PgPool) {
    let (member, parabel, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    let detail = add_group(&member, &campaign_path, "Headliner", "").await;

    let edited = member
        .call(
            "PUT",
            &first_group_path(&parabel, &detail),
            Some(json!({ "name": "Main act", "criteria": " One big streamer " })),
        )
        .await;

    assert_eq!(edited.status, StatusCode::OK);
    assert_eq!(edited.body["groups"][0]["name"], "Main act");
    assert_eq!(edited.body["groups"][0]["criteria"], "One big streamer");
}

#[sqlx::test]
async fn a_group_is_deleted(db: PgPool) {
    let (member, parabel, _, campaign_path) = campaign(&db, json!({ "kind": "undated" })).await;
    let detail = add_group(&member, &campaign_path, "Headliner", "").await;

    let deleted = member
        .call("DELETE", &first_group_path(&parabel, &detail), None)
        .await;

    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.body["groups"], json!([]));
}

#[sqlx::test]
async fn another_organisation_cannot_read_or_change_a_campaigns_phases_and_groups(db: PgPool) {
    let (member, parabel, norclin, campaign_path) =
        campaign(&db, json!({ "kind": "undated" })).await;
    let detail = add_phase(
        &member,
        &campaign_path,
        json!({ "name": "Outreach", "start_day": null, "length_days": null }),
    )
    .await;
    let with_group = member
        .call(
            "POST",
            &format!("{campaign_path}/groups"),
            Some(json!({ "name": "Headliner", "criteria": "" })),
        )
        .await;
    let as_norclin = campaign_path.replace(&parabel, &norclin);
    let phase_id = detail["phases"][0]["id"].as_str().unwrap();
    let group_id = with_group.body["groups"][0]["id"].as_str().unwrap();
    let phase = json!({ "name": "Taken", "start_day": null, "length_days": null });

    let responses = [
        member.call("GET", &as_norclin, None).await,
        member
            .call("POST", &format!("{as_norclin}/phases"), Some(phase.clone()))
            .await,
        member
            .call(
                "POST",
                &format!("{as_norclin}/groups"),
                Some(json!({ "name": "Taken", "criteria": "" })),
            )
            .await,
        member
            .call(
                "PUT",
                &format!("{as_norclin}/phase-order"),
                Some(json!({ "phase_ids": [phase_id] })),
            )
            .await,
        member
            .call("PUT", &format!("{norclin}/phases/{phase_id}"), Some(phase))
            .await,
        member
            .call("DELETE", &format!("{norclin}/phases/{phase_id}"), None)
            .await,
        member
            .call("DELETE", &format!("{norclin}/groups/{group_id}"), None)
            .await,
    ];

    for response in responses {
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{}", response.body);
    }
    let unchanged = member.call("GET", &campaign_path, None).await;
    assert_eq!(phase_names(&unchanged.body), ["Outreach"]);
    assert_eq!(unchanged.body["groups"][0]["name"], "Headliner");
}
