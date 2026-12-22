//! The daily planning run, with a fake planning agent.

mod support;

use std::sync::Mutex;

use axum::http::StatusCode;
use campaigen_server::accounts::Email;
use campaigen_server::agents::run::{RunSummary, plan_organisation};
use campaigen_server::agents::{
    AgentDraft, AgentError, DraftFuture, DraftKind, DraftRequest, PlanningAgent,
};
use campaigen_server::channels::mail::{self, ConnectedMailbox};
use campaigen_server::channels::twitch::{self, ConnectedTwitchAccount};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Response};
use time::Date;
use time::macros::date;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const TODAY: Date = date!(2027 - 03 - 10);
const TOMORROW: Date = date!(2027 - 03 - 11);

/// Drafts a fixed message, or fails, and remembers who it drafted for.
struct FakeAgent {
    fails: bool,
    asked: Mutex<Vec<(String, DraftKind, usize)>>,
}

impl FakeAgent {
    fn drafting() -> Self {
        Self {
            fails: false,
            asked: Mutex::new(Vec::new()),
        }
    }

    fn failing() -> Self {
        Self {
            fails: true,
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<(String, DraftKind, usize)> {
        self.asked.lock().unwrap().clone()
    }
}

impl PlanningAgent for FakeAgent {
    fn draft<'a>(&'a self, request: DraftRequest<'a>) -> DraftFuture<'a> {
        self.asked.lock().unwrap().push((
            request.contact.name.clone(),
            request.kind,
            request.conversation.len(),
        ));
        let drafted = if self.fails {
            Err(AgentError::Unavailable("overloaded".to_owned()))
        } else {
            Ok(AgentDraft {
                subject: (request.kind == DraftKind::Mail).then(|| "Aeriasong".to_owned()),
                body: format!("Hi {}!", request.contact.name),
            })
        };
        Box::pin(async move { drafted })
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

    async fn get(&self, path: &str) -> Value {
        let response = self
            .member
            .call("GET", &format!("{}{path}", self.parabel), None)
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body
    }

    async fn contact(&self, name: &str, stage: &str, identities: Value) -> Uuid {
        let input = json!({
            "kind": "person", "name": name, "notes": "", "pipeline_stage": stage,
            "identities": identities
        });
        id_of(&self.post("/parties", input).await).parse().unwrap()
    }

    async fn wrote(&self, party: Uuid, sent_at: &str) {
        let input = json!({
            "channel": "discord", "direction": "inbound", "sent_at": sent_at, "body": "Hey!"
        });
        let logged = self
            .post(&format!("/parties/{party}/messages"), input)
            .await;
        assert_eq!(logged.status, StatusCode::CREATED, "{}", logged.body);
    }

    async fn connect_mailbox(&self, db: &PgPool) {
        let mailbox = ConnectedMailbox {
            address: Email::parse("studio@parabel.test").unwrap(),
            grant: "grant".to_owned(),
        };
        mail::connect_mailbox(db, self.organisation_id, &mailbox)
            .await
            .unwrap();
    }

    async fn connect_twitch(&self, db: &PgPool) {
        let account = ConnectedTwitchAccount {
            user_id: "1001".to_owned(),
            login: "parabelstudio".to_owned(),
            grant: "grant".to_owned(),
        };
        twitch::connect_account(db, self.organisation_id, &account)
            .await
            .unwrap();
    }

    async fn plan(&self, db: &PgPool, agent: Option<&FakeAgent>, on: Date) -> Option<RunSummary> {
        let agent = agent.map(|agent| agent as &dyn PlanningAgent);
        plan_organisation(db, agent, self.organisation_id, on)
            .await
            .unwrap()
    }

    async fn inbox(&self) -> Vec<Value> {
        self.get("/inbox").await.as_array().unwrap().clone()
    }
}

#[sqlx::test]
async fn a_contact_waiting_for_an_answer_gets_a_mail_draft_from_the_agent(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    studio.connect_twitch(&db).await;
    let alva = studio
        .contact(
            "Alva",
            "contacted",
            json!([
                { "channel": "email", "handle": "alva@example.com" },
                { "channel": "twitch", "handle": "alva_live" }
            ]),
        )
        .await;
    studio.wrote(alva, "2027-03-09T10:00:00Z").await;
    let agent = FakeAgent::drafting();

    let summary = studio.plan(&db, Some(&agent), TODAY).await.unwrap();

    assert_eq!(summary.drafted, 1);
    assert_eq!(agent.asked(), [("Alva".to_owned(), DraftKind::Mail, 1)]);
    let inbox = studio.inbox().await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0]["kind"], "mail");
    assert_eq!(inbox[0]["draft"]["to"], "alva@example.com");
    assert_eq!(inbox[0]["draft"]["subject"], "Aeriasong");
    assert_eq!(inbox[0]["draft"]["status"], "awaiting_approval");
    assert_eq!(
        inbox[0]["draft"]["written_by"],
        json!({ "kind": "planning_agent" })
    );
}

#[sqlx::test]
async fn a_lead_with_only_a_twitch_login_gets_a_whisper_draft(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    studio.connect_twitch(&db).await;
    studio
        .contact(
            "Cleo",
            "lead",
            json!([{ "channel": "twitch", "handle": "Cleo_Plays" }]),
        )
        .await;
    let agent = FakeAgent::drafting();

    studio.plan(&db, Some(&agent), TODAY).await.unwrap();

    assert_eq!(agent.asked(), [("Cleo".to_owned(), DraftKind::Whisper, 0)]);
    let inbox = studio.inbox().await;
    assert_eq!(inbox[0]["kind"], "whisper");
    assert_eq!(inbox[0]["draft"]["to"], "cleo_plays");
}

#[sqlx::test]
async fn a_contact_with_nothing_to_send_on_keeps_its_reminder_without_a_draft(db: PgPool) {
    let studio = studio(&db).await;
    let dag = studio
        .contact(
            "Dag",
            "contacted",
            json!([{ "channel": "email", "handle": "dag@example.com" }]),
        )
        .await;
    studio.wrote(dag, "2027-03-09T10:00:00Z").await;
    let agent = FakeAgent::drafting();

    let summary = studio.plan(&db, Some(&agent), TODAY).await.unwrap();

    assert_eq!(summary.without_channel, 1);
    assert_eq!(agent.asked(), []);
    assert_eq!(studio.inbox().await, Vec::<Value>::new());
    assert_eq!(
        studio.get("/attention").await["unanswered"][0]["name"],
        "Dag"
    );
}

#[sqlx::test]
async fn a_contact_gets_a_new_draft_only_after_writing_again(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    let alva = studio
        .contact(
            "Alva",
            "contacted",
            json!([{ "channel": "email", "handle": "alva@example.com" }]),
        )
        .await;
    studio.wrote(alva, "2027-03-09T10:00:00Z").await;
    let agent = FakeAgent::drafting();
    studio.plan(&db, Some(&agent), TODAY).await.unwrap();
    let draft = studio.inbox().await[0]["draft"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let deleted = studio
        .member
        .call(
            "DELETE",
            &format!("{}/mail-drafts/{draft}", studio.parabel),
            None,
        )
        .await;
    assert!(deleted.status.is_success(), "{}", deleted.body);

    studio.plan(&db, Some(&agent), TOMORROW).await.unwrap();
    let after_deleting = studio.inbox().await.len();
    studio.wrote(alva, "2027-03-11T08:00:00Z").await;
    studio
        .plan(&db, Some(&agent), date!(2027 - 03 - 12))
        .await
        .unwrap();

    assert_eq!(after_deleting, 0);
    assert_eq!(agent.asked().len(), 2);
    assert_eq!(studio.inbox().await.len(), 1);
}

#[sqlx::test]
async fn a_contact_with_an_unsent_draft_gets_no_second_one(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    let alva = studio
        .contact(
            "Alva",
            "contacted",
            json!([{ "channel": "email", "handle": "alva@example.com" }]),
        )
        .await;
    studio.wrote(alva, "2027-03-09T10:00:00Z").await;
    let agent = FakeAgent::drafting();
    studio.plan(&db, Some(&agent), TODAY).await.unwrap();
    studio.wrote(alva, "2027-03-10T18:00:00Z").await;

    studio.plan(&db, Some(&agent), TOMORROW).await.unwrap();

    assert_eq!(agent.asked().len(), 1);
    assert_eq!(studio.inbox().await.len(), 1);
}

#[sqlx::test]
async fn a_run_that_stopped_partway_is_finished_the_same_day(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    let alva = studio
        .contact(
            "Alva",
            "contacted",
            json!([{ "channel": "email", "handle": "alva@example.com" }]),
        )
        .await;
    studio.wrote(alva, "2027-03-09T10:00:00Z").await;
    sqlx::query("insert into planning_runs (organisation_id, ran_on) values ($1, $2)")
        .bind(studio.organisation_id)
        .bind(TODAY)
        .execute(&db)
        .await
        .unwrap();
    let agent = FakeAgent::drafting();

    let resumed = studio.plan(&db, Some(&agent), TODAY).await;

    assert_eq!(resumed.map(|summary| summary.drafted), Some(1));
    assert_eq!(studio.inbox().await.len(), 1);
}

#[sqlx::test]
async fn an_organisation_is_planned_once_a_day(db: PgPool) {
    let studio = studio(&db).await;
    let agent = FakeAgent::drafting();
    studio.plan(&db, Some(&agent), TODAY).await.unwrap();

    let again = studio.plan(&db, Some(&agent), TODAY).await;

    assert_eq!(again, None);
}

#[sqlx::test]
async fn a_failed_draft_is_tried_again_the_next_day(db: PgPool) {
    let studio = studio(&db).await;
    studio.connect_mailbox(&db).await;
    let alva = studio
        .contact(
            "Alva",
            "contacted",
            json!([{ "channel": "email", "handle": "alva@example.com" }]),
        )
        .await;
    studio.wrote(alva, "2027-03-09T10:00:00Z").await;
    let failing = FakeAgent::failing();
    let summary = studio.plan(&db, Some(&failing), TODAY).await.unwrap();
    let agent = FakeAgent::drafting();

    studio.plan(&db, Some(&agent), TOMORROW).await.unwrap();

    assert_eq!(summary.failed, 1);
    assert_eq!(agent.asked().len(), 1);
    assert_eq!(studio.inbox().await.len(), 1);
}

/// A signed contract with Yara in the campaign Launch, whose deliverable
/// "Launch stream" was due on 2027-03-08.
async fn overdue_deliverable(studio: &Studio) {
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
    let yara = studio.contact("Yara", "signed", json!([])).await;
    let contract = json!({
        "party_id": yara, "group_id": group, "terms": "", "status": "signed",
        "fee": { "amount_minor": 100, "currency": "SEK" }
    });
    let board = studio.post("/contracts", contract).await;
    let contract = board.body["contracts"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let deliverable = json!({
        "description": "Launch stream", "kind": "stream", "duration_minutes": null,
        "due": { "kind": "date", "on": "2027-03-08" }, "status": "pending", "evidence": ""
    });
    let added = studio
        .post(&format!("/contracts/{contract}/deliverables"), deliverable)
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
}

#[sqlx::test]
async fn an_overdue_deliverable_becomes_one_task_in_its_campaign_even_without_the_agent(
    db: PgPool,
) {
    let studio = studio(&db).await;
    overdue_deliverable(&studio).await;

    let summary = studio.plan(&db, None, TODAY).await.unwrap();
    studio.plan(&db, None, TOMORROW).await.unwrap();

    assert_eq!(summary.tasks, 1);
    let tasks = studio.get("/tasks").await["tasks"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0]["title"],
        "Follow up with Yara on the overdue deliverable: Launch stream"
    );
    assert_eq!(tasks[0]["campaign_name"], "Launch");
    assert_eq!(tasks[0]["due_on"], "2027-03-08");
}

#[sqlx::test]
async fn a_deleted_task_for_an_overdue_deliverable_is_not_made_again(db: PgPool) {
    let studio = studio(&db).await;
    overdue_deliverable(&studio).await;
    studio.plan(&db, None, TODAY).await.unwrap();
    let task = studio.get("/tasks").await["tasks"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let deleted = studio
        .member
        .call("DELETE", &format!("{}/tasks/{task}", studio.parabel), None)
        .await;
    assert!(deleted.status.is_success(), "{}", deleted.body);

    let summary = studio.plan(&db, None, TOMORROW).await.unwrap();

    assert_eq!(summary.tasks, 0);
    assert_eq!(studio.get("/tasks").await["tasks"], json!([]));
}
