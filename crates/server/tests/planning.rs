mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::Member;

async fn create_brand(member: &Member, name: &str) -> Value {
    let created = member
        .call("POST", "/api/v1/brands", Some(json!({ "name": name })))
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    created.body
}

async fn create_campaign(member: &Member, brand: &Value, name: &str, timing: Value) -> Value {
    let created = member
        .call(
            "POST",
            "/api/v1/campaigns",
            Some(json!({ "brand_id": brand["id"], "name": name, "goal": "", "timing": timing })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    created.body
}

fn names(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn brands_are_listed_by_name(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    create_brand(&member, "Parabel Game Studio").await;
    create_brand(&member, "  Aeriasong ").await;

    let brands = member.call("GET", "/api/v1/brands", None).await;

    assert_eq!(brands.status, StatusCode::OK);
    assert_eq!(names(&brands.body), ["Aeriasong", "Parabel Game Studio"]);
}

#[sqlx::test]
async fn a_blank_brand_name_is_rejected(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;

    let response = member
        .call("POST", "/api/v1/brands", Some(json!({ "name": "  " })))
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn brand_names_are_unique_within_an_organisation(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    create_brand(&member, "Aeriasong").await;
    let other = create_brand(&member, "Studio").await;

    let duplicate = member
        .call(
            "POST",
            "/api/v1/brands",
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let renamed_onto = member
        .call(
            "PUT",
            &format!("/api/v1/brands/{}", other["id"].as_str().unwrap()),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;

    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(renamed_onto.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn organisations_do_not_see_or_touch_each_others_plans(db: PgPool) {
    let member = Member::of(&db, &["Norclin", "Parabel Game Studio"]).await;
    member.switch_to("Parabel Game Studio").await;
    let brand = create_brand(&member, "Aeriasong").await;
    let campaign = create_campaign(&member, &brand, "Launch", json!({ "kind": "undated" })).await;
    let brand_uri = format!("/api/v1/brands/{}", brand["id"].as_str().unwrap());
    let campaign_uri = format!("/api/v1/campaigns/{}", campaign["id"].as_str().unwrap());

    member.switch_to("Norclin").await;
    let brands = member.call("GET", "/api/v1/brands", None).await;
    let campaigns = member.call("GET", "/api/v1/campaigns", None).await;
    let rename = member
        .call("PUT", &brand_uri, Some(json!({ "name": "Taken over" })))
        .await;
    let delete_campaign = member.call("DELETE", &campaign_uri, None).await;
    let campaign_under_foreign_brand = member
        .call(
            "POST",
            "/api/v1/campaigns",
            Some(json!({ "brand_id": brand["id"], "name": "Sneaky", "goal": "", "timing": { "kind": "undated" } })),
        )
        .await;

    assert_eq!(brands.body, json!([]));
    assert_eq!(campaigns.body, json!([]));
    assert_eq!(rename.status, StatusCode::NOT_FOUND);
    assert_eq!(delete_campaign.status, StatusCode::NOT_FOUND);
    assert_eq!(campaign_under_foreign_brand.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn each_kind_of_timing_is_kept_and_a_dated_length_gives_an_end(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    let brand = create_brand(&member, "Aeriasong").await;

    let dated = create_campaign(
        &member,
        &brand,
        "Launch",
        json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 }),
    )
    .await;
    let open_ended = create_campaign(
        &member,
        &brand,
        "Always on",
        json!({ "kind": "dated", "starts_on": "2027-01-01", "duration_days": null }),
    )
    .await;
    let duration_only = create_campaign(
        &member,
        &brand,
        "Demo push",
        json!({ "kind": "duration_only", "duration_days": 14 }),
    )
    .await;
    let undated = create_campaign(&member, &brand, "Festival", json!({ "kind": "undated" })).await;

    assert_eq!(dated["ends_on"], "2027-03-28");
    assert_eq!(dated["timing"]["starts_on"], "2027-03-01");
    assert_eq!(open_ended["ends_on"], Value::Null);
    assert_eq!(
        duration_only["timing"],
        json!({ "kind": "duration_only", "duration_days": 14 })
    );
    assert_eq!(undated["timing"], json!({ "kind": "undated" }));
    let listed = member.call("GET", "/api/v1/campaigns", None).await;
    assert_eq!(
        names(&listed.body),
        ["Always on", "Launch", "Demo push", "Festival"]
    );
}

#[sqlx::test]
async fn a_zero_length_campaign_is_rejected(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    let brand = create_brand(&member, "Aeriasong").await;

    let response = member
        .call(
            "POST",
            "/api/v1/campaigns",
            Some(json!({ "brand_id": brand["id"], "name": "Launch", "goal": "", "timing": { "kind": "duration_only", "duration_days": 0 } })),
        )
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_campaign_ending_past_the_last_supported_date_is_rejected(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    let brand = create_brand(&member, "Aeriasong").await;

    let response = member
        .call(
            "POST",
            "/api/v1/campaigns",
            Some(json!({ "brand_id": brand["id"], "name": "Launch", "goal": "", "timing": { "kind": "dated", "starts_on": "9999-12-01", "duration_days": 60 } })),
        )
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn setting_the_date_turns_a_duration_only_campaign_into_a_dated_one(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    let brand = create_brand(&member, "Aeriasong").await;
    let campaign = create_campaign(
        &member,
        &brand,
        "Launch",
        json!({ "kind": "duration_only", "duration_days": 28 }),
    )
    .await;

    let updated = member
        .call(
            "PUT",
            &format!("/api/v1/campaigns/{}", campaign["id"].as_str().unwrap()),
            Some(json!({
                "brand_id": brand["id"],
                "name": "Launch",
                "goal": "Wishlists",
                "timing": { "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 }
            })),
        )
        .await;

    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(updated.body["goal"], "Wishlists");
    assert_eq!(updated.body["ends_on"], "2027-03-28");
}

#[sqlx::test]
async fn a_brand_with_campaigns_cannot_be_deleted(db: PgPool) {
    let member = Member::of(&db, &["Parabel Game Studio"]).await;
    let brand = create_brand(&member, "Aeriasong").await;
    let campaign = create_campaign(&member, &brand, "Launch", json!({ "kind": "undated" })).await;
    let brand_uri = format!("/api/v1/brands/{}", brand["id"].as_str().unwrap());

    let refused = member.call("DELETE", &brand_uri, None).await;
    member
        .call(
            "DELETE",
            &format!("/api/v1/campaigns/{}", campaign["id"].as_str().unwrap()),
            None,
        )
        .await;
    let deleted = member.call("DELETE", &brand_uri, None).await;

    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
}

#[sqlx::test]
async fn planning_needs_a_session(db: PgPool) {
    let app = support::TestApp::new(db);

    let response = app.request("GET", "/api/v1/brands", &[], None).await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}
