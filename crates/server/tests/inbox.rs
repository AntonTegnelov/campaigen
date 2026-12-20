//! The inbox: every draft in the organisation awaiting a decision.

mod support;

use axum::http::StatusCode;
use campaigen_server::accounts::Email;
use campaigen_server::channels::mail::{self, ConnectedMailbox};
use campaigen_server::channels::twitch::{self, ConnectedTwitchAccount};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::Member;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const OTHER: &str = "Other Studio";

struct Studio {
    member: Member,
    parabel: String,
    mailbox_id: Uuid,
    account_id: Uuid,
}

async fn studio(db: &PgPool) -> Studio {
    let member = Member::of(db, &[PARABEL, OTHER]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id: Uuid = parabel.rsplit('/').next().unwrap().parse().unwrap();
    let mailbox = ConnectedMailbox {
        address: Email::parse("studio@parabel.test").unwrap(),
        grant: "mail-grant".to_owned(),
    };
    let mailbox_id = mail::connect_mailbox(db, organisation_id, &mailbox)
        .await
        .unwrap();
    let account = ConnectedTwitchAccount {
        user_id: "1001".to_owned(),
        login: "parabelstudio".to_owned(),
        grant: "twitch-grant".to_owned(),
    };
    let account_id = twitch::connect_account(db, organisation_id, &account)
        .await
        .unwrap();
    Studio {
        member,
        parabel,
        mailbox_id,
        account_id,
    }
}

impl Studio {
    async fn contact(&self, organisation: &str, name: &str, identities: Value) -> String {
        let input = json!({
            "kind": "person", "name": name, "notes": "", "pipeline_stage": null,
            "identities": identities
        });
        let created = self
            .member
            .call("POST", &format!("{organisation}/parties"), Some(input))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
        created.body["id"].as_str().unwrap().to_owned()
    }

    async fn mail_draft(&self, party: &str, to: &str, subject: &str) -> String {
        let input = json!({
            "mailbox_id": self.mailbox_id, "to": to, "subject": subject, "body": "Hello"
        });
        let response = self
            .member
            .call(
                "POST",
                &format!("{}/parties/{party}/mail-drafts", self.parabel),
                Some(input),
            )
            .await;
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
        response.body.as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn whisper(&self, party: &str, to: &str, body: &str) {
        let input = json!({ "account_id": self.account_id, "to": to, "body": body });
        let response = self
            .member
            .call(
                "POST",
                &format!("{}/parties/{party}/whisper-drafts", self.parabel),
                Some(input),
            )
            .await;
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    }

    async fn inbox(&self, organisation: &str) -> Vec<Value> {
        let response = self
            .member
            .call("GET", &format!("{organisation}/inbox"), None)
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body.as_array().unwrap().clone()
    }
}

#[sqlx::test]
async fn the_inbox_lists_every_unsent_draft_of_every_contact_oldest_first(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio
        .contact(
            &studio.parabel,
            "Yara",
            json!([{ "channel": "email", "handle": "Yara@Example.com" }]),
        )
        .await;
    let alva = studio
        .contact(
            &studio.parabel,
            "Alva",
            json!([{ "channel": "twitch", "handle": "Alva_Live" }]),
        )
        .await;
    studio.mail_draft(&yara, "yara@example.com", "Keys").await;
    studio.whisper(&alva, "alva_live", "Hi Alva").await;
    let failed = studio
        .mail_draft(&yara, "yara@example.com", "Retry me")
        .await;
    let sent = studio.mail_draft(&yara, "yara@example.com", "Gone").await;
    sqlx::query("update mail_drafts set status = 'failed', failure = 'quota' where id = $1::uuid")
        .bind(&failed)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("update mail_drafts set status = 'sent' where id = $1::uuid")
        .bind(&sent)
        .execute(&db)
        .await
        .unwrap();

    let inbox = studio.inbox(&studio.parabel).await;

    let summary: Vec<(&str, &str, &str)> = inbox
        .iter()
        .map(|item| {
            (
                item["kind"].as_str().unwrap(),
                item["contact"]["name"].as_str().unwrap(),
                item["draft"]["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("mail", "Yara", "awaiting_approval"),
            ("whisper", "Alva", "awaiting_approval"),
            ("mail", "Yara", "failed"),
        ]
    );
    assert_eq!(inbox[0]["contact"]["id"], yara.as_str());
    assert_eq!(
        inbox[0]["contact"]["recipients"],
        json!(["yara@example.com"])
    );
    assert_eq!(inbox[1]["contact"]["recipients"], json!(["alva_live"]));
    assert_eq!(inbox[1]["draft"]["body"], "Hi Alva");
}

#[sqlx::test]
async fn the_inbox_holds_only_its_own_organisations_drafts(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio
        .contact(
            &studio.parabel,
            "Yara",
            json!([{ "channel": "email", "handle": "yara@example.com" }]),
        )
        .await;
    studio.mail_draft(&yara, "yara@example.com", "Keys").await;
    let other = studio.member.organisation(OTHER).await;

    assert_eq!(studio.inbox(&other).await, Vec::<Value>::new());
}
