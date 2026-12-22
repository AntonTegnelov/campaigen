//! What needs attention: contacts waiting for an answer, leads not
//! contacted and deliverables due, read from the state of the campaigns.

mod support;

use axum::http::StatusCode;
use campaigen_server::accounts::Email;
use campaigen_server::attention;
use campaigen_server::channels::mail::{
    self, ConnectedMailbox, FetchedMail, MailPage, Mailbox, MailboxFuture, OutgoingMail, SendFuture,
};
use campaigen_server::channels::twitch::{
    self, ConnectedTwitchAccount, ListenedAccount, ReceivedWhisper,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};
use time::Date;
use time::macros::{date, datetime};
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const STUDIO: &str = "studio@parabel.test";
const TODAY: Date = date!(2027 - 03 - 10);

/// A mailbox that fetches one fixed page.
struct FetchOnce(Vec<FetchedMail>);

impl Mailbox for FetchOnce {
    fn fetch(&self, _cursor: Option<String>) -> MailboxFuture<'_> {
        let page = MailPage {
            mail: self.0.clone(),
            next_cursor: "1".to_owned(),
            more: false,
        };
        Box::pin(async move { Ok(page) })
    }

    fn send(&self, _mail: OutgoingMail) -> SendFuture<'_> {
        unreachable!("only fetches")
    }
}

struct Studio {
    member: Member,
    parabel: String,
    organisation_id: Uuid,
}

fn id_of(response: &Response) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

async fn studio(db: &PgPool) -> Studio {
    let member = Member::of(db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id = parabel.rsplit('/').next().unwrap().parse().unwrap();
    Studio {
        member,
        parabel,
        organisation_id,
    }
}

impl Studio {
    async fn post(&self, path: &str, input: Value) -> Response {
        self.member
            .call("POST", &format!("{}{path}", self.parabel), Some(input))
            .await
    }

    async fn contact(&self, name: &str, stage: Option<&str>, identities: Value) -> Uuid {
        let input = json!({
            "kind": "person", "name": name, "notes": "", "pipeline_stage": stage,
            "identities": identities
        });
        id_of(&self.post("/parties", input).await).parse().unwrap()
    }

    async fn log(&self, party: Uuid, direction: &str, channel: &str, sent_at: &str) {
        let input = json!({
            "channel": channel, "direction": direction, "sent_at": sent_at, "body": "Hi"
        });
        let logged = self
            .post(&format!("/parties/{party}/messages"), input)
            .await;
        assert_eq!(logged.status, StatusCode::CREATED, "{}", logged.body);
    }

    async fn now(&self, db: &PgPool) -> attention::Attention {
        attention::of_organisation(db, self.organisation_id, TODAY)
            .await
            .unwrap()
    }
}

fn names_unanswered(found: &attention::Attention) -> Vec<&str> {
    found
        .unanswered
        .iter()
        .map(|waiting| waiting.name.as_str())
        .collect()
}

#[sqlx::test]
async fn a_contact_waits_for_an_answer_when_their_message_is_last_on_any_channel(db: PgPool) {
    let studio = studio(&db).await;
    let alva = studio
        .contact(
            "Alva",
            Some("contacted"),
            json!([{ "channel": "twitch", "handle": "Alva_Live" }]),
        )
        .await;
    let bo = studio
        .contact(
            "Bo",
            Some("negotiating"),
            json!([{ "channel": "email", "handle": "bo@example.com" }]),
        )
        .await;
    let dag = studio
        .contact(
            "Dag",
            Some("contacted"),
            json!([
                { "channel": "email", "handle": "Dag@Example.com" },
                { "channel": "email", "handle": "dag@work.example" }
            ]),
        )
        .await;
    let declined = studio.contact("Eir", Some("declined"), json!([])).await;
    studio
        .log(declined, "inbound", "discord", "2027-03-06T10:00:00Z")
        .await;
    let ads = studio
        .contact(
            "Ad platform",
            None,
            json!([{ "channel": "email", "handle": "ads@platform.test" }]),
        )
        .await;
    // Alva: we wrote, then she whispered back.
    studio
        .log(alva, "outbound", "twitch", "2027-03-01T10:00:00Z")
        .await;
    let account = ConnectedTwitchAccount {
        user_id: "1001".to_owned(),
        login: "parabelstudio".to_owned(),
        grant: "grant".to_owned(),
    };
    let account_id = twitch::connect_account(&db, studio.organisation_id, &account)
        .await
        .unwrap();
    let listened = ListenedAccount {
        id: account_id,
        organisation_id: studio.organisation_id,
        user_id: account.user_id,
        grant: account.grant,
    };
    let whisper = ReceivedWhisper {
        whisper_id: "w-1".to_owned(),
        from_user_id: "2002".to_owned(),
        from_login: "alva_live".to_owned(),
        body: "Sounds good!".to_owned(),
        sent_at: datetime!(2027-03-02 09:00 UTC),
    };
    twitch::keep_received(&db, &listened, &whisper)
        .await
        .unwrap();
    // Bo wrote, and we answered by mail; Dag's mail came in last.
    studio
        .log(bo, "inbound", "email", "2027-03-03T10:00:00Z")
        .await;
    let mailbox = ConnectedMailbox {
        address: Email::parse(STUDIO).unwrap(),
        grant: "grant".to_owned(),
    };
    let mailbox_id = mail::connect_mailbox(&db, studio.organisation_id, &mailbox)
        .await
        .unwrap();
    let synced = FetchOnce(vec![
        FetchedMail {
            provider_id: "m-1".to_owned(),
            from: STUDIO.to_owned(),
            to: vec!["bo@example.com".to_owned()],
            subject: "Re: keys".to_owned(),
            body: "Here you go.".to_owned(),
            sent_at: datetime!(2027-03-04 10:00 UTC),
        },
        FetchedMail {
            provider_id: "m-2".to_owned(),
            from: "dag@example.com".to_owned(),
            to: vec![STUDIO.to_owned(), "dag@work.example".to_owned()],
            subject: "Collab?".to_owned(),
            body: "Interested in a stream?".to_owned(),
            sent_at: datetime!(2027-03-05 10:00 UTC),
        },
    ]);
    mail::sync(&db, studio.organisation_id, mailbox_id, &synced)
        .await
        .unwrap();
    studio
        .log(ads, "inbound", "email", "2027-03-01T08:00:00Z")
        .await;

    let found = studio.now(&db).await;

    assert_eq!(names_unanswered(&found), ["Alva", "Dag"]);
    assert_eq!(found.unanswered[0].party_id, alva);
    assert_eq!(found.unanswered[0].since, datetime!(2027-03-02 09:00 UTC));
    assert_eq!(found.unanswered[1].party_id, dag);
    assert!(
        found
            .unanswered
            .iter()
            .all(|waiting| waiting.party_id != bo)
    );
}

#[sqlx::test]
async fn a_mail_to_two_addresses_of_one_contact_is_in_their_conversation_once(db: PgPool) {
    let studio = studio(&db).await;
    let dag = studio
        .contact(
            "Dag",
            Some("contacted"),
            json!([
                { "channel": "email", "handle": "dag@example.com" },
                { "channel": "email", "handle": "Dag@Work.example" }
            ]),
        )
        .await;
    let mailbox = ConnectedMailbox {
        address: Email::parse(STUDIO).unwrap(),
        grant: "grant".to_owned(),
    };
    let mailbox_id = mail::connect_mailbox(&db, studio.organisation_id, &mailbox)
        .await
        .unwrap();
    let synced = FetchOnce(vec![FetchedMail {
        provider_id: "m-1".to_owned(),
        from: STUDIO.to_owned(),
        to: vec!["dag@example.com".to_owned(), "dag@work.example".to_owned()],
        subject: "Keys".to_owned(),
        body: "Here you go.".to_owned(),
        sent_at: datetime!(2027-03-04 10:00 UTC),
    }]);
    mail::sync(&db, studio.organisation_id, mailbox_id, &synced)
        .await
        .unwrap();

    let conversation = studio
        .member
        .call(
            "GET",
            &format!("{}/parties/{dag}/messages", studio.parabel),
            None,
        )
        .await;

    assert_eq!(conversation.status, StatusCode::OK, "{}", conversation.body);
    assert_eq!(conversation.body.as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn a_lead_nobody_has_written_to_is_not_contacted(db: PgPool) {
    let studio = studio(&db).await;
    studio.contact("Cleo", Some("lead"), json!([])).await;
    let yara = studio.contact("Yara", Some("lead"), json!([])).await;
    studio
        .contact("Signed Sam", Some("signed"), json!([]))
        .await;
    studio
        .log(yara, "outbound", "discord", "2027-03-01T10:00:00Z")
        .await;

    let found = studio.now(&db).await;

    let names: Vec<&str> = found
        .not_contacted
        .iter()
        .map(|lead| lead.name.as_str())
        .collect();
    assert_eq!(names, ["Cleo"]);
}

#[sqlx::test]
async fn pending_deliverables_of_signed_contracts_due_within_a_week_need_attention(db: PgPool) {
    let studio = studio(&db).await;
    let brand = id_of(&studio.post("/brands", json!({ "name": "Aeriasong" })).await);
    let timing = json!({ "kind": "dated", "starts_on": "2027-03-01", "duration_days": 28 });
    let campaign = id_of(
        &studio
            .post(
                "/campaigns",
                json!({ "brand_id": brand, "name": "Launch", "goal": "", "timing": timing }),
            )
            .await,
    );
    let detail = studio
        .post(
            &format!("/campaigns/{campaign}/groups"),
            json!({ "name": "Streamers", "criteria": "" }),
        )
        .await;
    let group = detail.body["groups"][0]["id"].as_str().unwrap().to_owned();
    let yara = studio.contact("Yara", Some("signed"), json!([])).await;
    let contract = |status: &str| {
        json!({
            "party_id": yara, "group_id": group, "terms": "", "status": status,
            "fee": { "amount_minor": 100, "currency": "SEK" }
        })
    };
    let signed = studio.post("/contracts", contract("signed")).await;
    let signed = signed.body["contracts"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let draft = studio.post("/contracts", contract("draft")).await;
    let draft = draft.body["contracts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|listed| listed["status"] == "draft")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let add = |contract: String, description: &'static str, due: Value, status: &'static str| {
        let studio = &studio;
        async move {
            let input = json!({
                "description": description, "kind": "other", "duration_minutes": null, "due": due,
                "status": status, "evidence": ""
            });
            let added = studio
                .post(&format!("/contracts/{contract}/deliverables"), input)
                .await;
            assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
        }
    };
    let on = |day: &str| json!({ "kind": "date", "on": day });
    add(
        signed.clone(),
        "Overdue stream",
        on("2027-03-08"),
        "pending",
    )
    .await;
    add(
        signed.clone(),
        "Stream on day twelve",
        json!({ "kind": "campaign_day", "day": 12 }),
        "pending",
    )
    .await;
    add(signed.clone(), "Later stream", on("2027-03-20"), "pending").await;
    add(signed.clone(), "Done stream", on("2027-03-09"), "verified").await;
    add(
        signed.clone(),
        "Some day",
        json!({ "kind": "unscheduled" }),
        "pending",
    )
    .await;
    add(draft, "Draft stream", on("2027-03-11"), "pending").await;

    let found = studio.now(&db).await;

    let due: Vec<(&str, Date, bool)> = found
        .deliverables_due
        .iter()
        .map(|item| (item.description.as_str(), item.due_on, item.overdue))
        .collect();
    assert_eq!(
        due,
        [
            ("Overdue stream", date!(2027 - 03 - 08), true),
            ("Stream on day twelve", date!(2027 - 03 - 12), false),
        ]
    );
    assert_eq!(found.deliverables_due[0].party_name, "Yara");
}

#[sqlx::test]
async fn the_attention_route_answers_for_the_organisation(db: PgPool) {
    let studio = studio(&db).await;
    studio.contact("Cleo", Some("lead"), json!([])).await;

    let response = studio
        .member
        .call("GET", &format!("{}/attention", studio.parabel), None)
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(response.body["not_contacted"][0]["name"], "Cleo");
}
