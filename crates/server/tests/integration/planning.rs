use crate::support::Member;
use axum::http::StatusCode;
use campaigen_server::accounts;
use serde_json::{Value, json};
use sqlx::PgPool;

const PARABEL: &str = "Parabel Game Studio";

async fn create_brand(member: &Member, organisation: &str, name: &str) -> Value {
    let created = member
        .call(
            "POST",
            &format!("{organisation}/brands"),
            Some(json!({ "name": name })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    created.body
}

async fn create_campaign(
    member: &Member,
    organisation: &str,
    brand: &Value,
    name: &str,
    timing: Value,
) -> Value {
    let created = member
        .call(
            "POST",
            &format!("{organisation}/campaigns"),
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
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    create_brand(&member, &parabel, "Parabel Game Studio").await;
    create_brand(&member, &parabel, "  Aeriasong ").await;

    let brands = member.call("GET", &format!("{parabel}/brands"), None).await;

    assert_eq!(brands.status, StatusCode::OK);
    assert_eq!(names(&brands.body), ["Aeriasong", "Parabel Game Studio"]);
}

#[sqlx::test]
async fn invalid_text_is_rejected_with_a_json_error(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;

    for name in ["  ", "a\u{0}b", "two\nlines"] {
        let response = member
            .call(
                "POST",
                &format!("{parabel}/brands"),
                Some(json!({ "name": name })),
            )
            .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?}"
        );
        assert!(response.body["error"].is_string(), "{}", response.body);
    }
}

#[sqlx::test]
async fn a_goal_with_nul_is_rejected(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;

    let response = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand["id"], "name": "Launch", "goal": "a\u{0}", "timing": { "kind": "undated" } })),
        )
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn brand_names_are_unique_within_an_organisation(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    create_brand(&member, &parabel, "Aeriasong").await;
    let other = create_brand(&member, &parabel, "Studio").await;

    let duplicate = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let renamed_onto = member
        .call(
            "PUT",
            &format!("{parabel}/brands/{}", other["id"].as_str().unwrap()),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;

    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(renamed_onto.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn organisations_do_not_see_or_touch_each_others_plans(db: PgPool) {
    let member = Member::of(&db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;
    let campaign = create_campaign(
        &member,
        &parabel,
        &brand,
        "Launch",
        json!({ "kind": "undated" }),
    )
    .await;
    let brand_id = brand["id"].as_str().unwrap();
    let campaign_id = campaign["id"].as_str().unwrap();

    let brands = member.call("GET", &format!("{norclin}/brands"), None).await;
    let campaigns = member
        .call("GET", &format!("{norclin}/campaigns"), None)
        .await;
    let rename = member
        .call(
            "PUT",
            &format!("{norclin}/brands/{brand_id}"),
            Some(json!({ "name": "Taken over" })),
        )
        .await;
    let delete_campaign = member
        .call(
            "DELETE",
            &format!("{norclin}/campaigns/{campaign_id}"),
            None,
        )
        .await;
    let campaign_under_foreign_brand = member
        .call(
            "POST",
            &format!("{norclin}/campaigns"),
            Some(json!({ "brand_id": brand_id, "name": "Sneaky", "goal": "", "timing": { "kind": "undated" } })),
        )
        .await;

    assert_eq!(brands.body, json!([]));
    assert_eq!(campaigns.body, json!([]));
    assert_eq!(rename.status, StatusCode::NOT_FOUND);
    assert_eq!(delete_campaign.status, StatusCode::NOT_FOUND);
    assert_eq!(campaign_under_foreign_brand.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn an_organisation_the_user_is_not_a_member_of_is_not_found(db: PgPool) {
    let outsider_organisation = accounts::create_organisation(&db, "Elsewhere")
        .await
        .unwrap()
        .id;
    let member = Member::of(&db, &[PARABEL]).await;

    let listed = member
        .call(
            "GET",
            &format!("/api/v1/organisations/{outsider_organisation}/brands"),
            None,
        )
        .await;
    let created = member
        .call(
            "POST",
            &format!("/api/v1/organisations/{outsider_organisation}/brands"),
            Some(json!({ "name": "Planted" })),
        )
        .await;
    let not_an_id = member
        .call("GET", "/api/v1/organisations/not-an-id/brands", None)
        .await;

    assert_eq!(listed.status, StatusCode::NOT_FOUND);
    assert_eq!(created.status, StatusCode::NOT_FOUND);
    assert_eq!(not_an_id.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn writes_go_to_the_named_organisation_whatever_the_session_last_switched_to(db: PgPool) {
    let member = Member::of(&db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    member.switch_to("Norclin").await;

    create_brand(&member, &parabel, "Aeriasong").await;

    let in_parabel = member.call("GET", &format!("{parabel}/brands"), None).await;
    let in_norclin = member.call("GET", &format!("{norclin}/brands"), None).await;
    assert_eq!(names(&in_parabel.body), ["Aeriasong"]);
    assert_eq!(in_norclin.body, json!([]));
}

#[sqlx::test]
async fn each_kind_of_timing_is_kept_and_a_dated_length_gives_an_end(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;

    let dated = create_campaign(
        &member,
        &parabel,
        &brand,
        "Launch",
        json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 }),
    )
    .await;
    let open_ended = create_campaign(
        &member,
        &parabel,
        &brand,
        "Always on",
        json!({ "kind": "dated", "starts_on": "2027-01-01", "duration_days": null }),
    )
    .await;
    let duration_only = create_campaign(
        &member,
        &parabel,
        &brand,
        "Demo push",
        json!({ "kind": "duration_only", "duration_days": 14 }),
    )
    .await;
    let undated = create_campaign(
        &member,
        &parabel,
        &brand,
        "Festival",
        json!({ "kind": "undated" }),
    )
    .await;

    assert_eq!(dated["ends_on"], "2027-03-28");
    assert_eq!(dated["timing"]["starts_on"], "2027-03-01");
    assert_eq!(open_ended["ends_on"], Value::Null);
    assert_eq!(
        duration_only["timing"],
        json!({ "kind": "duration_only", "duration_days": 14 })
    );
    assert_eq!(undated["timing"], json!({ "kind": "undated" }));
    let listed = member
        .call("GET", &format!("{parabel}/campaigns"), None)
        .await;
    assert_eq!(
        names(&listed.body),
        ["Always on", "Launch", "Demo push", "Festival"]
    );
}

#[sqlx::test]
async fn a_zero_length_campaign_is_rejected(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;

    let response = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand["id"], "name": "Launch", "goal": "", "timing": { "kind": "duration_only", "duration_days": 0 } })),
        )
        .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_campaign_dated_outside_the_supported_years_is_rejected(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;

    for starts_on in ["1999-12-31", "2201-01-01", "0027-03-01", "-9000-01-01"] {
        let response = member
            .call(
                "POST",
                &format!("{parabel}/campaigns"),
                Some(json!({ "brand_id": brand["id"], "name": "Launch", "goal": "", "timing": { "kind": "dated", "starts_on": starts_on, "duration_days": null } })),
            )
            .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{starts_on}"
        );
    }
}

#[sqlx::test]
async fn setting_the_date_turns_a_duration_only_campaign_into_a_dated_one(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;
    let campaign = create_campaign(
        &member,
        &parabel,
        &brand,
        "Launch",
        json!({ "kind": "duration_only", "duration_days": 28 }),
    )
    .await;

    let updated = member
        .call(
            "PUT",
            &format!("{parabel}/campaigns/{}", campaign["id"].as_str().unwrap()),
            Some(json!({
                "brand_id": brand["id"],
                "name": "Launch",
                "goal": " Wishlists ",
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
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let brand = create_brand(&member, &parabel, "Aeriasong").await;
    let campaign = create_campaign(
        &member,
        &parabel,
        &brand,
        "Launch",
        json!({ "kind": "undated" }),
    )
    .await;
    let brand_uri = format!("{parabel}/brands/{}", brand["id"].as_str().unwrap());

    let refused = member.call("DELETE", &brand_uri, None).await;
    member
        .call(
            "DELETE",
            &format!("{parabel}/campaigns/{}", campaign["id"].as_str().unwrap()),
            None,
        )
        .await;
    let deleted = member.call("DELETE", &brand_uri, None).await;

    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
}

#[sqlx::test]
async fn planning_needs_a_session(db: PgPool) {
    let organisation = accounts::create_organisation(&db, PARABEL)
        .await
        .unwrap()
        .id;
    let app = crate::support::TestApp::new(db);

    let response = app
        .request(
            "GET",
            &format!("/api/v1/organisations/{organisation}/brands"),
            &[],
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}
