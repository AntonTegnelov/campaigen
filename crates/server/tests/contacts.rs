mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

fn party(name: &str, stage: Option<&str>, identities: Value) -> Value {
    let mut party = json!({
        "kind": "person",
        "name": name,
        "notes": "",
        "pipeline_stage": stage
    });
    party["identities"] = identities;
    party
}

async fn create(member: &Member, organisation: &str, input: Value) -> Response {
    member
        .call("POST", &format!("{organisation}/parties"), Some(input))
        .await
}

async fn created(member: &Member, organisation: &str, input: Value) -> Value {
    let response = create(member, organisation, input).await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body
}

async fn parties(member: &Member, organisation: &str) -> Value {
    let response = member
        .call("GET", &format!("{organisation}/parties"), None)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    response.body
}

#[sqlx::test]
async fn parties_are_listed_by_name_whatever_their_case(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    created(&member, &parabel, party("zed", None, json!([]))).await;
    created(&member, &parabel, party("Yara", None, json!([]))).await;
    created(&member, &parabel, party("  alva ", None, json!([]))).await;

    let listed = parties(&member, &parabel).await;

    let names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|party| party["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["alva", "Yara", "zed"]);
}

#[sqlx::test]
async fn a_party_keeps_what_it_was_created_with(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let input = json!({
        "kind": "company",
        "name": "Talent Agency",
        "notes": "Represents three streamers.",
        "pipeline_stage": "contacted",
        "identities": [
            { "channel": "twitch", "handle": "talentagency" },
            { "channel": "email", "handle": "hello@agency.example" }
        ]
    });

    let party = created(&member, &parabel, input).await;

    let fetched = member
        .call(
            "GET",
            &format!("{parabel}/parties/{}", party["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(fetched.body, party);
    assert_eq!(party["kind"], "company");
    assert_eq!(party["notes"], "Represents three streamers.");
    assert_eq!(party["pipeline_stage"], "contacted");
    assert_eq!(
        party["identities"],
        json!([
            { "channel": "email", "handle": "hello@agency.example" },
            { "channel": "twitch", "handle": "talentagency" }
        ])
    );
}

#[sqlx::test]
async fn saving_a_party_replaces_its_identities(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let before = json!([{ "channel": "twitch", "handle": "old_handle" }]);
    let party = created(&member, &parabel, party("Yara", None, before)).await;
    let uri = format!("{parabel}/parties/{}", party["id"].as_str().unwrap());
    let after = json!([{ "channel": "discord", "handle": "yara#1" }]);

    let updated = member
        .call(
            "PUT",
            &uri,
            Some(self::party("Yara S", Some("lead"), after.clone())),
        )
        .await;

    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.body["name"], "Yara S");
    assert_eq!(updated.body["pipeline_stage"], "lead");
    assert_eq!(updated.body["identities"], after);
    assert_eq!(parties(&member, &parabel).await, json!([updated.body]));
}

#[sqlx::test]
async fn an_address_or_handle_leads_to_one_party_only(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let handle = json!([{ "channel": "twitch", "handle": "Yara_Plays" }]);
    created(&member, &parabel, party("Yara", None, handle)).await;
    let same_in_other_case = json!([{ "channel": "twitch", "handle": "yara_plays" }]);
    let other = created(&member, &parabel, party("Other", None, json!([]))).await;

    let second = create(
        &member,
        &parabel,
        party("Impostor", None, same_in_other_case.clone()),
    )
    .await;
    let moved = member
        .call(
            "PUT",
            &format!("{parabel}/parties/{}", other["id"].as_str().unwrap()),
            Some(party("Other", None, same_in_other_case)),
        )
        .await;

    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(moved.status, StatusCode::CONFLICT);
    let listed = parties(&member, &parabel).await;
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
    assert_eq!(
        listed[0]["identities"],
        json!([]),
        "a refused save changes nothing"
    );
}

#[sqlx::test]
async fn the_same_handle_on_another_channel_is_another_identity(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let on_twitch = json!([{ "channel": "twitch", "handle": "yara" }]);
    let on_youtube = json!([{ "channel": "youtube", "handle": "yara" }]);
    created(&member, &parabel, party("Yara", None, on_twitch)).await;

    let second = create(&member, &parabel, party("Another Yara", None, on_youtube)).await;

    assert_eq!(second.status, StatusCode::CREATED);
}

#[sqlx::test]
async fn parties_may_share_a_handle_on_the_other_channel(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let on_some_service = json!([{ "channel": "other", "handle": "yara" }]);
    created(
        &member,
        &parabel,
        party("Yara", None, on_some_service.clone()),
    )
    .await;

    let second = create(
        &member,
        &parabel,
        party("Another Yara", None, on_some_service),
    )
    .await;

    assert_eq!(second.status, StatusCode::CREATED);
}

#[sqlx::test]
async fn a_party_moves_between_pipeline_stages_and_off_the_pipeline(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let party = created(&member, &parabel, party("Yara", Some("lead"), json!([]))).await;
    let uri = format!(
        "{parabel}/parties/{}/pipeline-stage",
        party["id"].as_str().unwrap()
    );

    let moved = member
        .call(
            "PUT",
            &uri,
            Some(json!({ "pipeline_stage": "negotiating" })),
        )
        .await;
    let taken_off = member
        .call("PUT", &uri, Some(json!({ "pipeline_stage": null })))
        .await;

    assert_eq!(moved.status, StatusCode::OK);
    assert_eq!(moved.body[0]["pipeline_stage"], "negotiating");
    assert_eq!(taken_off.body[0]["pipeline_stage"], Value::Null);
}

#[sqlx::test]
async fn a_deleted_party_frees_its_identities(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let handle = json!([{ "channel": "email", "handle": "yara@example.com" }]);
    let party = created(&member, &parabel, self::party("Yara", None, handle.clone())).await;

    let deleted = member
        .call(
            "DELETE",
            &format!("{parabel}/parties/{}", party["id"].as_str().unwrap()),
            None,
        )
        .await;

    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(parties(&member, &parabel).await, json!([]));
    created(&member, &parabel, self::party("Yara again", None, handle)).await;
}

#[sqlx::test]
async fn invalid_parties_are_rejected(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let blank_handle = json!([{ "channel": "email", "handle": " " }]);
    let unknown_channel = json!([{ "channel": "fax", "handle": "123" }]);

    for input in [
        party(" ", None, json!([])),
        party("Yara", Some("famous"), json!([])),
        party("Yara", None, blank_handle),
        party("Yara", None, unknown_channel),
    ] {
        let response = create(&member, &parabel, input.clone()).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{input}");
    }
    assert_eq!(parties(&member, &parabel).await, json!([]));
}

#[sqlx::test]
async fn parties_of_another_organisation_do_not_exist(db: PgPool) {
    let member = Member::of(&db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let handle = json!([{ "channel": "twitch", "handle": "yara" }]);
    let party = created(
        &member,
        &parabel,
        self::party("Yara", Some("lead"), handle.clone()),
    )
    .await;
    let id = party["id"].as_str().unwrap();

    let fetched = member
        .call("GET", &format!("{norclin}/parties/{id}"), None)
        .await;
    let updated = member
        .call(
            "PUT",
            &format!("{norclin}/parties/{id}"),
            Some(self::party("Taken over", None, json!([]))),
        )
        .await;
    let moved = member
        .call(
            "PUT",
            &format!("{norclin}/parties/{id}/pipeline-stage"),
            Some(json!({ "pipeline_stage": "signed" })),
        )
        .await;
    let deleted = member
        .call("DELETE", &format!("{norclin}/parties/{id}"), None)
        .await;

    for response in [fetched, updated, moved, deleted] {
        assert_eq!(response.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(parties(&member, &norclin).await, json!([]));
    assert_eq!(parties(&member, &parabel).await, json!([party]));
    let same_handle_elsewhere = create(&member, &norclin, self::party("Yara", None, handle)).await;
    assert_eq!(same_handle_elsewhere.status, StatusCode::CREATED);
}
