mod support;

use axum::http::StatusCode;
use campaigen_server::accounts::{self, Email};
use serde_json::json;
use sqlx::PgPool;
use support::{TestApp, cookie_value};

async fn organisation(db: &PgPool, name: &str) -> String {
    accounts::create_organisation(db, name)
        .await
        .unwrap()
        .id
        .to_string()
}

async fn member(db: &PgPool, organisation: &str, email: &str) {
    accounts::add_member(db, organisation, &Email::parse(email).unwrap())
        .await
        .unwrap();
}

#[sqlx::test]
async fn a_member_signs_in_with_their_first_organisation_active(db: PgPool) {
    let parabel = organisation(&db, "Parabel Game Studio").await;
    organisation(&db, "Norclin").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    member(&db, "Norclin", "anton@example.com").await;
    let app = TestApp::new(db);

    let session = app.session_for("google-1", "Anton@Example.com").await;
    let me = app
        .request(
            "GET",
            "/api/v1/me",
            &[("campaigen_session", &session)],
            None,
        )
        .await;

    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["email"], "anton@example.com");
    let names: Vec<&str> = me.body["organisations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|organisation| organisation["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Norclin", "Parabel Game Studio"]);
    assert_ne!(me.body["active_organisation_id"], parabel.as_str());
}

#[sqlx::test]
async fn a_person_without_membership_is_denied(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    let app = TestApp::new(db);

    let response = app.sign_in("google-2", "stranger@example.com").await;

    assert_eq!(response.location.as_deref(), Some("/?sign_in=denied"));
    assert_eq!(cookie_value(&response, "campaigen_session"), None);
}

#[sqlx::test]
async fn a_bound_email_cannot_be_claimed_by_another_account(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db);
    app.session_for("google-1", "anton@example.com").await;

    let response = app.sign_in("google-other", "anton@example.com").await;

    assert_eq!(response.location.as_deref(), Some("/?sign_in=denied"));
}

#[sqlx::test]
async fn a_callback_from_another_browser_is_rejected(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db);
    let start = app.request("GET", "/auth/sign-in", &[], None).await;
    let state = cookie_value(&start, "campaigen_sign_in").unwrap();

    let uri = format!("/auth/callback?state={state}&code=google-1%7Canton@example.com");
    let response = app.request("GET", &uri, &[], None).await;

    assert_eq!(response.location.as_deref(), Some("/?sign_in=failed"));
    assert_eq!(cookie_value(&response, "campaigen_session"), None);
}

#[sqlx::test]
async fn a_pending_sign_in_completes_only_once(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db);
    let start = app.request("GET", "/auth/sign-in", &[], None).await;
    let state = cookie_value(&start, "campaigen_sign_in").unwrap();
    let uri = format!("/auth/callback?state={state}&code=google-1%7Canton@example.com");
    app.request("GET", &uri, &[("campaigen_sign_in", &state)], None)
        .await;

    let replay = app
        .request("GET", &uri, &[("campaigen_sign_in", &state)], None)
        .await;

    assert_eq!(replay.location.as_deref(), Some("/?sign_in=failed"));
}

#[sqlx::test]
async fn the_api_requires_a_session(db: PgPool) {
    let app = TestApp::new(db);

    let response = app
        .request(
            "GET",
            "/api/v1/me",
            &[("campaigen_session", "forged")],
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn a_member_switches_between_their_organisations(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    let norclin = organisation(&db, "Norclin").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    member(&db, "Norclin", "anton@example.com").await;
    let app = TestApp::new(db);
    let session = app.session_for("google-1", "anton@example.com").await;
    let cookies = [("campaigen_session", session.as_str())];
    let body = json!({ "organisation_id": norclin });

    let switched = app
        .request(
            "PUT",
            "/api/v1/session/active-organisation",
            &cookies,
            Some(body),
        )
        .await;
    let me = app.request("GET", "/api/v1/me", &cookies, None).await;

    assert_eq!(switched.status, StatusCode::OK);
    assert_eq!(me.body["active_organisation_id"], norclin.as_str());
}

#[sqlx::test]
async fn switching_to_an_organisation_without_membership_is_not_found(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    let other = organisation(&db, "Other Company").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db);
    let session = app.session_for("google-1", "anton@example.com").await;
    let cookies = [("campaigen_session", session.as_str())];
    let body = json!({ "organisation_id": other });

    let response = app
        .request(
            "PUT",
            "/api/v1/session/active-organisation",
            &cookies,
            Some(body),
        )
        .await;
    let me = app.request("GET", "/api/v1/me", &cookies, None).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_ne!(me.body["active_organisation_id"], other.as_str());
}

#[sqlx::test]
async fn losing_a_membership_clears_it_as_the_active_organisation(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db.clone());
    let session = app.session_for("google-1", "anton@example.com").await;

    sqlx::query("delete from memberships")
        .execute(&db)
        .await
        .unwrap();
    let me = app
        .request(
            "GET",
            "/api/v1/me",
            &[("campaigen_session", &session)],
            None,
        )
        .await;

    assert_eq!(me.body["active_organisation_id"], serde_json::Value::Null);
    assert_eq!(me.body["organisations"], json!([]));
}

#[sqlx::test]
async fn signing_out_ends_the_session(db: PgPool) {
    organisation(&db, "Parabel Game Studio").await;
    member(&db, "Parabel Game Studio", "anton@example.com").await;
    let app = TestApp::new(db);
    let session = app.session_for("google-1", "anton@example.com").await;
    let cookies = [("campaigen_session", session.as_str())];

    let signed_out = app.request("POST", "/auth/sign-out", &cookies, None).await;
    let me = app.request("GET", "/api/v1/me", &cookies, None).await;

    assert_eq!(signed_out.status, StatusCode::NO_CONTENT);
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn unknown_paths_serve_the_web_app(db: PgPool) {
    let app = TestApp::new(db);

    let response = app.request("GET", "/campaigns/some-page", &[], None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(response.body.as_str().unwrap().contains("web app fixture"));
}

#[test]
fn emails_are_normalised_and_validated() {
    assert_eq!(
        Email::parse("  Anton@Example.COM ").unwrap().as_str(),
        "anton@example.com"
    );
    assert!(Email::parse("no-at-sign").is_err());
    assert!(Email::parse("@example.com").is_err());
    assert!(Email::parse("anton@").is_err());
}
