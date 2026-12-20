//! Discord conversations pasted on a contact's page.

mod support;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};

const PARABEL: &str = "Parabel Game Studio";

/// Times are in the member's zone, UTC+1 here; the files say when.
const PASTE: &str = "Yara Plays — 2026-12-18 14:02\nHey! Got a key for the demo?\n[14:02]\nI stream Fridays.\n\
                     Parabel Studio — 2026-12-18 14:10\nSure, here it is:\nABC-123\n";

struct Contact {
    member: Member,
    parabel: String,
    party: String,
}

async fn contact(db: &PgPool, discord_handle: &str) -> Contact {
    let member = Member::of(db, &["Norclin", PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [{ "channel": "discord", "handle": discord_handle }]
    });
    let created = member
        .call("POST", &format!("{parabel}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    Contact {
        member,
        parabel,
        party: created.body["id"].as_str().unwrap().to_owned(),
    }
}

fn paste(text: &str, contact_author: Option<&str>) -> Value {
    json!({ "text": text, "utc_offset_minutes": 60, "contact_author": contact_author })
}

impl Contact {
    async fn preview(&self, text: &str) -> Response {
        self.member
            .call(
                "POST",
                &format!(
                    "{}/parties/{}/discord-paste/preview",
                    self.parabel, self.party
                ),
                Some(paste(text, None)),
            )
            .await
    }

    async fn file(&self, text: &str, contact_author: Option<&str>) -> Response {
        self.member
            .call(
                "POST",
                &format!("{}/parties/{}/discord-paste", self.parabel, self.party),
                Some(paste(text, contact_author)),
            )
            .await
    }

    /// The conversation as (direction, time, text), newest first.
    async fn conversation(&self) -> Vec<(String, String, String)> {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{}/messages", self.parabel, self.party),
                None,
            )
            .await;
        response
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|message| {
                assert_eq!(message["channel"], "discord");
                (
                    message["direction"].as_str().unwrap().to_owned(),
                    message["sent_at"].as_str().unwrap().to_owned(),
                    message["body"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }
}

fn entry(direction: &str, sent_at: &str, body: &str) -> (String, String, String) {
    (direction.to_owned(), sent_at.to_owned(), body.to_owned())
}

#[sqlx::test]
async fn a_preview_shows_the_messages_and_picks_the_author_that_is_the_contact(db: PgPool) {
    let yara = contact(&db, "yara plays").await;

    let preview = yara.preview(PASTE).await;

    assert_eq!(preview.status, StatusCode::OK, "{}", preview.body);
    assert_eq!(
        preview.body["authors"],
        json!(["Yara Plays", "Parabel Studio"])
    );
    assert_eq!(preview.body["contact_author"], "Yara Plays");
    assert_eq!(
        preview.body["messages"][2]["body"],
        "Sure, here it is:\nABC-123"
    );
    assert_eq!(
        preview.body["messages"][0]["sent_at"],
        "2026-12-18T14:02:00+01:00"
    );
}

#[sqlx::test]
async fn a_preview_picks_no_author_when_no_name_is_a_handle_of_the_contact(db: PgPool) {
    let yara = contact(&db, "yara_streams").await;

    let preview = yara.preview(PASTE).await;

    assert_eq!(preview.body["contact_author"], Value::Null);
}

#[sqlx::test]
async fn a_filed_paste_joins_the_conversation_as_received_and_sent_messages_in_order(db: PgPool) {
    let yara = contact(&db, "yara_streams").await;

    let filed = yara.file(PASTE, Some("Yara Plays")).await;

    assert_eq!(filed.status, StatusCode::OK, "{}", filed.body);
    assert_eq!(
        yara.conversation().await,
        [
            entry(
                "outbound",
                "2026-12-18T13:10:00Z",
                "Sure, here it is:\nABC-123"
            ),
            entry("inbound", "2026-12-18T13:02:00Z", "I stream Fridays."),
            entry(
                "inbound",
                "2026-12-18T13:02:00Z",
                "Hey! Got a key for the demo?"
            ),
        ]
    );
}

#[sqlx::test]
async fn pasting_a_conversation_again_files_only_what_is_new(db: PgPool) {
    let yara = contact(&db, "yara plays").await;
    yara.file(PASTE, Some("Yara Plays")).await;
    let longer = format!("{PASTE}Yara Plays — 2026-12-18 15:00\nThanks!\n");

    yara.file(&longer, Some("Yara Plays")).await;

    let conversation = yara.conversation().await;
    assert_eq!(conversation.len(), 4, "{conversation:?}");
    assert_eq!(
        conversation[0],
        entry("inbound", "2026-12-18T14:00:00Z", "Thanks!")
    );
}

#[sqlx::test]
async fn a_paste_is_filed_only_with_an_author_from_it_as_the_contact(db: PgPool) {
    let yara = contact(&db, "yara plays").await;

    for author in [None, Some("Someone Else")] {
        let refused = yara.file(PASTE, author).await;

        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{author:?}"
        );
    }
    assert_eq!(yara.conversation().await, []);
}

#[sqlx::test]
async fn text_that_is_not_a_discord_conversation_is_refused_saying_where(db: PgPool) {
    let yara = contact(&db, "yara plays").await;

    let refused = yara.preview("Dear Yara,\nthanks for the stream.").await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        refused.body["error"].as_str().unwrap().contains("Line 1"),
        "{}",
        refused.body
    );
}

#[sqlx::test]
async fn a_paste_cannot_be_filed_on_a_party_of_another_organisation(db: PgPool) {
    let yara = contact(&db, "yara plays").await;
    let norclin = yara.member.organisation("Norclin").await;

    let filed = yara
        .member
        .call(
            "POST",
            &format!("{norclin}/parties/{}/discord-paste", yara.party),
            Some(paste(PASTE, Some("Yara Plays"))),
        )
        .await;

    assert_eq!(filed.status, StatusCode::NOT_FOUND);
}
