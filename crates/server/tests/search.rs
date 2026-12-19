mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

async fn add_party(member: &Member, organisation: &str, input: Value) -> String {
    let created = member
        .call("POST", &format!("{organisation}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    created.body["id"].as_str().unwrap().to_owned()
}

fn person(name: &str, notes: &str, email: &str) -> Value {
    json!({
        "kind": "person", "name": name, "notes": notes, "pipeline_stage": null,
        "identities": [{ "channel": "email", "handle": email }]
    })
}

async fn log_message(member: &Member, organisation: &str, party: &str, body: &str) {
    let input = json!({
        "channel": "email", "direction": "inbound",
        "sent_at": "2026-12-01T10:00:00Z", "body": body
    });
    let logged = member
        .call(
            "POST",
            &format!("{organisation}/parties/{party}/messages"),
            Some(input),
        )
        .await;
    assert_eq!(logged.status, StatusCode::CREATED, "{}", logged.body);
}

async fn search(member: &Member, organisation: &str, text: &str) -> Response {
    member
        .call(
            "POST",
            &format!("{organisation}/contacts/search"),
            Some(json!({ "text": text })),
        )
        .await
}

/// Each hit as (party id, where it was found).
async fn hits(member: &Member, organisation: &str, text: &str) -> Vec<(String, String)> {
    let response = search(member, organisation, text).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    response
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            (
                hit["party_id"].as_str().unwrap().to_owned(),
                hit["found_in"]["kind"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[sqlx::test]
async fn a_contact_is_found_by_its_name_notes_and_addresses(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let yara = add_party(
        &member,
        &parabel,
        person(
            "Yara Stone",
            "Plays roguelikes on weekends",
            "yara@example.com",
        ),
    )
    .await;
    add_party(&member, &parabel, person("Alva", "", "alva@example.com")).await;

    for text in ["stone", "Roguelikes", "yara@example.com"] {
        let found = hits(&member, &parabel, text).await;

        assert_eq!(found, [(yara.clone(), "contact".to_owned())], "{text}");
    }
}

#[sqlx::test]
async fn a_message_is_found_by_its_words_and_names_its_contact(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let yara = add_party(&member, &parabel, person("Yara", "", "yara@example.com")).await;
    log_message(
        &member,
        &parabel,
        &yara,
        "Happy to stream the demo in March.",
    )
    .await;
    log_message(&member, &parabel, &yara, "What is the fee?").await;

    let response = search(&member, &parabel, "demo march").await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    let found = response.body.as_array().unwrap();
    assert_eq!(found.len(), 1, "{}", response.body);
    assert_eq!(found[0]["party_id"], yara.as_str());
    assert_eq!(found[0]["party_name"], "Yara");
    assert_eq!(found[0]["found_in"]["kind"], "message");
    assert!(
        found[0]["snippet"].as_str().unwrap().contains("demo"),
        "{}",
        found[0]
    );
}

#[sqlx::test]
async fn the_best_match_comes_first(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let once = add_party(&member, &parabel, person("Once", "", "once@example.com")).await;
    let often = add_party(&member, &parabel, person("Often", "", "often@example.com")).await;
    log_message(&member, &parabel, &once, "A word about the trailer.").await;
    log_message(
        &member,
        &parabel,
        &often,
        "Trailer, trailer, trailer: the trailer is great.",
    )
    .await;

    let found = hits(&member, &parabel, "trailer").await;

    let order: Vec<&str> = found.iter().map(|(party, _)| party.as_str()).collect();
    assert_eq!(order, [often.as_str(), once.as_str()]);
}

#[sqlx::test]
async fn a_search_never_finds_another_organisations_contacts(db: PgPool) {
    let member = Member::of(&db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let yara = add_party(
        &member,
        &parabel,
        person("Yara", "secret plans", "y@example.com"),
    )
    .await;
    log_message(&member, &parabel, &yara, "More secret plans.").await;

    let found = hits(&member, &norclin, "secret").await;

    assert!(found.is_empty(), "{found:?}");
}

#[sqlx::test]
async fn a_blank_search_is_refused(db: PgPool) {
    let member = Member::of(&db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;

    let response = search(&member, &parabel, "  ").await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}
