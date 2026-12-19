mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

/// A member of Norclin and Parabel, with the party Yara in Parabel.
struct Conversation {
    member: Member,
    parabel: String,
    norclin: String,
    party: String,
}

async fn add_party(member: &Member, organisation: &str, name: &str) -> String {
    let input = json!({
        "kind": "person", "name": name, "notes": "", "pipeline_stage": null, "identities": []
    });
    let created = member
        .call("POST", &format!("{organisation}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    created.body["id"].as_str().unwrap().to_owned()
}

async fn conversation(db: &PgPool) -> Conversation {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let norclin = member.organisation("Norclin").await;
    let party = add_party(&member, &parabel, "Yara").await;
    Conversation {
        member,
        parabel,
        norclin,
        party,
    }
}

fn message(direction: &str, sent_at: &str, body: &str) -> Value {
    json!({ "channel": "email", "direction": direction, "sent_at": sent_at, "body": body })
}

impl Conversation {
    async fn log(&self, input: Value) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/parties/{}/messages", self.parabel, self.party),
                Some(input),
            )
            .await
    }

    async fn messages(&self) -> Value {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{}/messages", self.parabel, self.party),
                None,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        response.body
    }
}

fn bodies(messages: &Value) -> Vec<&str> {
    messages
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["body"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn a_logged_message_keeps_its_text_and_who_logged_it(db: PgPool) {
    let conversation = conversation(&db).await;
    let input = json!({
        "channel": "discord",
        "direction": "inbound",
        "sent_at": "2027-02-01T18:30:00+01:00",
        "body": "  Sounds fun!\nWhat is the fee?  "
    });

    let logged = conversation.log(input).await;

    assert_eq!(logged.status, StatusCode::CREATED, "{}", logged.body);
    let message = &logged.body[0];
    assert_eq!(message["channel"], "discord");
    assert_eq!(message["direction"], "inbound");
    assert_eq!(message["sent_at"], "2027-02-01T17:30:00Z");
    assert_eq!(message["body"], "Sounds fun!\nWhat is the fee?");
    assert_eq!(
        message["source"],
        json!({ "kind": "logged", "by": "member@example.com" })
    );
}

#[sqlx::test]
async fn messages_are_listed_newest_first_by_when_they_were_sent(db: PgPool) {
    let conversation = conversation(&db).await;
    conversation
        .log(message("outbound", "2027-02-01T09:00:00Z", "First"))
        .await;
    conversation
        .log(message("outbound", "2027-02-03T09:00:00Z", "Third"))
        .await;

    let logged = conversation
        .log(message("inbound", "2027-02-02T09:00:00Z", "Second"))
        .await;

    assert_eq!(bodies(&logged.body), ["Third", "Second", "First"]);
    assert_eq!(conversation.messages().await, logged.body);
}

#[sqlx::test]
async fn messages_sent_at_the_same_time_are_listed_latest_logged_first(db: PgPool) {
    let conversation = conversation(&db).await;
    for body in ["One", "Two", "Three", "Four", "Five"] {
        conversation
            .log(message("outbound", "2027-02-01T09:00:00Z", body))
            .await;
    }

    let listed = conversation.messages().await;

    assert_eq!(bodies(&listed), ["Five", "Four", "Three", "Two", "One"]);
}

#[sqlx::test]
async fn a_party_has_only_its_own_messages(db: PgPool) {
    let conversation = conversation(&db).await;
    let alva = add_party(&conversation.member, &conversation.parabel, "Alva").await;
    conversation
        .log(message("outbound", "2027-02-01T09:00:00Z", "To Yara"))
        .await;

    let of_alva = conversation
        .member
        .call(
            "GET",
            &format!("{}/parties/{alva}/messages", conversation.parabel),
            None,
        )
        .await;

    assert_eq!(of_alva.body, json!([]));
}

#[sqlx::test]
async fn a_deleted_message_leaves_the_others(db: PgPool) {
    let conversation = conversation(&db).await;
    conversation
        .log(message("outbound", "2027-02-01T09:00:00Z", "Keep"))
        .await;
    let logged = conversation
        .log(message(
            "outbound",
            "2027-02-02T09:00:00Z",
            "Logged by mistake",
        ))
        .await;
    let id = logged.body[0]["id"].as_str().unwrap();

    let remaining = conversation
        .member
        .call(
            "DELETE",
            &format!("{}/messages/{id}", conversation.parabel),
            None,
        )
        .await;

    assert_eq!(remaining.status, StatusCode::OK);
    assert_eq!(bodies(&remaining.body), ["Keep"]);
}

#[sqlx::test]
async fn deleting_a_party_deletes_its_messages(db: PgPool) {
    let conversation = conversation(&db).await;
    conversation
        .log(message("outbound", "2027-02-01T09:00:00Z", "Hello"))
        .await;

    let deleted = conversation
        .member
        .call(
            "DELETE",
            &format!("{}/parties/{}", conversation.parabel, conversation.party),
            None,
        )
        .await;

    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("select count(*) from messages")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test]
async fn invalid_messages_are_rejected(db: PgPool) {
    let conversation = conversation(&db).await;
    let mut on_fax = message("inbound", "2027-02-01T09:00:00Z", "Hello");
    on_fax["channel"] = json!("fax");

    for input in [
        message("inbound", "2027-02-01T09:00:00Z", "  "),
        message("inbound", "2027-02-01T09:00:00Z", &"x".repeat(20_001)),
        message("sideways", "2027-02-01T09:00:00Z", "Hello"),
        message("inbound", "last Tuesday", "Hello"),
        on_fax,
    ] {
        let response = conversation.log(input.clone()).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{input}");
    }
    assert_eq!(conversation.messages().await, json!([]));
}

#[sqlx::test]
async fn messages_of_another_organisation_do_not_exist(db: PgPool) {
    let conversation = conversation(&db).await;
    let logged = conversation
        .log(message("inbound", "2027-02-01T09:00:00Z", "Hello"))
        .await;
    let id = logged.body[0]["id"].as_str().unwrap();
    let norclin = &conversation.norclin;
    let party = &conversation.party;

    let listed = conversation
        .member
        .call("GET", &format!("{norclin}/parties/{party}/messages"), None)
        .await;
    let added = conversation
        .member
        .call(
            "POST",
            &format!("{norclin}/parties/{party}/messages"),
            Some(message("inbound", "2027-02-01T09:00:00Z", "Slipped in")),
        )
        .await;
    let deleted = conversation
        .member
        .call("DELETE", &format!("{norclin}/messages/{id}"), None)
        .await;

    assert_eq!(listed.body, json!([]));
    assert_eq!(added.status, StatusCode::NOT_FOUND);
    assert_eq!(deleted.status, StatusCode::NOT_FOUND);
    assert_eq!(bodies(&conversation.messages().await), ["Hello"]);
}
