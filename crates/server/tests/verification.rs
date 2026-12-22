//! Deliverable verification: the streams of creators under contract,
//! looked up every sampling round while a deliverable is pending and listed
//! with their contract, and what they propose for its deliverables.

mod support;

use axum::http::StatusCode;
use campaigen_server::attention;
use campaigen_server::discovery::LiveStream;
use campaigen_server::discovery::sampling::sample_round;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::directory::{FakeDirectory, Studio, stream, studio_with_groups};
use time::macros::datetime;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

fn criteria(categories: &[&str]) -> Value {
    json!({
        "categories": categories
            .iter()
            .map(|id| json!({ "id": id, "name": format!("Category {id}") }))
            .collect::<Vec<_>>(),
        "languages": [],
        "min_average_viewers": null,
        "max_average_viewers": null,
        "min_hours_per_week": null,
        "youtube_terms": [],
        "min_average_views": null,
        "max_average_views": null
    })
}

/// A studio whose first group looks for `categories`, and Yara, reached on
/// Twitch as `Yara_Login`.
struct Deal {
    studio: Studio,
    yara: String,
}

impl Deal {
    async fn new(db: &PgPool, categories: &[&str]) -> Self {
        let studio = studio_with_groups(db, &[criteria(categories)]).await;
        let party = studio
            .member
            .call(
                "POST",
                &format!("{}/parties", studio.organisation),
                Some(json!({
                    "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
                    "identities": [{ "channel": "twitch", "handle": "Yara_Login" }]
                })),
            )
            .await;
        assert_eq!(party.status, StatusCode::CREATED, "{}", party.body);
        let yara = party.body["id"].as_str().unwrap().to_owned();
        Self { studio, yara }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let response = self
            .studio
            .member
            .call(method, &format!("{}{path}", self.studio.organisation), body)
            .await;
        assert!(
            response.status.is_success(),
            "{method} {path}: {} {}",
            response.status,
            response.body
        );
        response.body
    }

    fn contract_input(&self, status: &str) -> Value {
        json!({
            "party_id": self.yara,
            "group_id": self.studio.groups[0],
            "fee": { "amount_minor": 50_000, "currency": "EUR" },
            "terms": "Two hours of Aeriasong",
            "status": status
        })
    }

    /// Makes a contract with Yara with one deliverable of 120 minutes, and
    /// returns its id.
    async fn contract(&self, status: &str, deliverable: &str) -> String {
        self.contract_due(status, deliverable, json!({ "kind": "unscheduled" }))
            .await
            .0
    }

    /// Like [`Deal::contract`], due as `due` says; returns the ids of the
    /// contract and the deliverable.
    async fn contract_due(&self, status: &str, deliverable: &str, due: Value) -> (String, String) {
        let board = self
            .call("POST", "/contracts", Some(self.contract_input(status)))
            .await;
        let id = board["contracts"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let board = self
            .call(
                "POST",
                &format!("/contracts/{id}/deliverables"),
                Some(json!({
                    "description": "Two hours of Aeriasong",
                    "duration_minutes": 120,
                    "due": due,
                    "status": deliverable,
                    "evidence": ""
                })),
            )
            .await;
        let contract = board["contracts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|contract| contract["id"] == id.as_str())
            .unwrap();
        let deliverable = contract["deliverables"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        (id, deliverable)
    }

    fn organisation_id(&self) -> Uuid {
        self.studio
            .organisation
            .rsplit('/')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    /// What the streams propose on `today`.
    async fn proposals(&self, db: &PgPool, today: Date) -> Vec<Value> {
        let attention = attention::of_organisation(db, self.organisation_id(), today)
            .await
            .unwrap();
        serde_json::to_value(attention.proposals)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }

    async fn set_status(&self, contract: &str, status: &str) {
        self.call(
            "PUT",
            &format!("/contracts/{contract}"),
            Some(self.contract_input(status)),
        )
        .await;
    }

    async fn streams(&self, contract: &str) -> Value {
        self.call("GET", &format!("/contracts/{contract}/streams"), None)
            .await
    }
}

/// Yara's broadcast `stream_id`, live in `category` with `viewers`.
fn yara(stream_id: &str, category: &str, viewers: u32) -> LiveStream {
    LiveStream {
        stream_id: stream_id.to_owned(),
        ..stream("yara", category, viewers, "en")
    }
}

#[sqlx::test]
async fn a_creator_under_contract_is_looked_up_by_login_wherever_they_stream(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    let contract = studio.contract("signed", "pending").await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![yara("b1", "other", 40)]);

    let summary = sample_round(&db, &twitch).await.unwrap();

    assert_eq!((summary.contracted, summary.contracted_live), (1, 1));
    assert_eq!(twitch.asks(), ["logins yara_login"]);
    let streams = studio.streams(&contract).await;
    assert_eq!(streams["streams"][0]["stream_id"], "b1");
    assert_eq!(
        streams["streams"][0]["categories"],
        json!([{ "category_id": "other", "name": "Category other", "minutes": 15 }])
    );
}

#[sqlx::test]
async fn contracts_delivered_or_not_signed_look_up_no_one(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    studio.contract("signed", "verified").await;
    studio.contract("draft", "pending").await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![yara("b1", "other", 40)]);

    let summary = sample_round(&db, &twitch).await.unwrap();

    assert_eq!(summary.contracted, 0);
    assert!(twitch.asks().is_empty(), "{:?}", twitch.asks());
}

#[sqlx::test]
async fn each_broadcast_since_signing_is_listed_with_what_it_played(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let contract = studio.contract("draft", "pending").await;
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![yara("before", "1", 10)]);
    sample_round(&db, &twitch).await.unwrap();
    studio.set_status(&contract, "signed").await;
    let rounds = [
        yara("b1", "1", 20),
        yara("b1", "1", 40),
        yara("b1", "2", 30),
        LiveStream {
            started_at: datetime!(2027-03-11 18:00 UTC),
            ..yara("b2", "2", 50)
        },
    ];
    for live in rounds {
        twitch.set_live(vec![live]);
        sample_round(&db, &twitch).await.unwrap();
    }

    let streams = studio.streams(&contract).await;

    let streams = streams["streams"].as_array().unwrap();
    let ids: Vec<&str> = streams
        .iter()
        .map(|stream| stream["stream_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["b2", "b1"]);
    let b1 = &streams[1];
    assert_eq!(b1["login"], "yara_login");
    assert_eq!(b1["started_at"], "2027-03-10T12:00:00Z");
    assert_eq!(
        (b1["average_viewers"].clone(), b1["peak_viewers"].clone()),
        (json!(30), json!(40))
    );
    assert_eq!(
        b1["categories"],
        json!([
            { "category_id": "1", "name": "Category 1", "minutes": 30 },
            { "category_id": "2", "name": "Category 2", "minutes": 15 }
        ])
    );
}

#[sqlx::test]
async fn a_contract_is_signed_from_when_it_first_was_until_it_no_longer_is(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    let contract = studio.contract("draft", "pending").await;
    let draft = studio.streams(&contract).await["signed_at"].clone();

    studio.set_status(&contract, "signed").await;
    let signed = studio.streams(&contract).await["signed_at"].clone();
    studio.set_status(&contract, "signed").await;
    let still = studio.streams(&contract).await["signed_at"].clone();
    studio.set_status(&contract, "cancelled").await;
    let cancelled = studio.streams(&contract).await["signed_at"].clone();

    assert_eq!(draft, Value::Null);
    assert!(signed.is_string(), "{signed}");
    assert_eq!(still, signed);
    assert_eq!(cancelled, Value::Null);
}

#[sqlx::test]
async fn another_organisations_contract_is_not_found(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    let contract = studio.contract("signed", "pending").await;
    let stranger = support::Member::of(&db, &["Other Studio"]).await;
    let other = stranger.organisation("Other Studio").await;

    let response = stranger
        .call(
            "GET",
            &format!("{other}/contracts/{contract}/streams"),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn only_handles_shaped_like_a_twitch_login_are_asked_about(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    studio.contract("signed", "pending").await;
    let ola = studio
        .call(
            "POST",
            "/parties",
            Some(json!({
                "kind": "person", "name": "Ola", "notes": "", "pipeline_stage": null,
                "identities": [{ "channel": "twitch", "handle": "twitch.tv/ola plays" }]
            })),
        )
        .await;
    let mut contract = studio.contract_input("signed");
    contract["party_id"] = ola["id"].clone();
    let board = studio.call("POST", "/contracts", Some(contract)).await;
    let id = board["contracts"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    studio
        .call(
            "POST",
            &format!("/contracts/{id}/deliverables"),
            Some(json!({
                "description": "A stream", "duration_minutes": null,
                "due": { "kind": "unscheduled" }, "status": "pending", "evidence": ""
            })),
        )
        .await;
    let twitch = FakeDirectory::default();

    let summary = sample_round(&db, &twitch).await.unwrap();

    assert_eq!(summary.contracted, 1);
    assert_eq!(twitch.asks(), ["logins yara_login"]);
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

fn on(date: Date) -> Value {
    json!({ "kind": "date", "on": date.to_string() })
}

/// Samples Yara live in `category` for `rounds` rounds.
async fn stream_rounds(db: &PgPool, category: &str, rounds: usize) {
    let twitch = FakeDirectory::default();
    twitch.set_live(vec![yara("b1", category, 30)]);
    for _ in 0..rounds {
        sample_round(db, &twitch).await.unwrap();
    }
}

#[sqlx::test]
async fn enough_minutes_in_the_groups_categories_propose_a_deliverable_verified(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let (_, deliverable) = studio
        .contract_due("signed", "pending", on(today() + Duration::days(30)))
        .await;
    stream_rounds(&db, "2", 8).await;
    let elsewhere = studio.proposals(&db, today()).await;
    stream_rounds(&db, "1", 8).await;

    let proposals = studio.proposals(&db, today()).await;

    assert!(elsewhere.is_empty(), "{elsewhere:?}");
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["deliverable_id"], deliverable.as_str());
    assert_eq!(proposals[0]["proposed"], "verified");
    assert_eq!(
        (
            proposals[0]["minutes_streamed"].clone(),
            proposals[0]["minutes_needed"].clone()
        ),
        (json!(120), json!(120))
    );
    let evidence = proposals[0]["evidence"].as_str().unwrap();
    assert!(
        evidence
            .contains("Twitch stream b1 started 2027-03-10 12:00 UTC: 120 minutes of Category 1"),
        "{evidence}"
    );
}

#[sqlx::test]
async fn an_overdue_deliverable_without_its_minutes_by_then_is_proposed_missed(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let yesterday = today() - Duration::days(1);
    let (_, overdue) = studio
        .contract_due("signed", "pending", on(yesterday))
        .await;
    studio
        .contract_due("signed", "pending", on(today() + Duration::days(1)))
        .await;
    stream_rounds(&db, "1", 3).await;

    let proposals = studio.proposals(&db, today()).await;

    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["deliverable_id"], overdue.as_str());
    assert_eq!(proposals[0]["proposed"], "missed");
    assert_eq!(proposals[0]["minutes_streamed"], 0);
}

#[sqlx::test]
async fn a_group_without_categories_proposes_nothing(db: PgPool) {
    let studio = Deal::new(&db, &[]).await;
    studio
        .contract_due("signed", "pending", on(today() - Duration::days(1)))
        .await;
    stream_rounds(&db, "1", 8).await;

    let proposals = studio.proposals(&db, today()).await;

    assert!(proposals.is_empty(), "{proposals:?}");
}

#[sqlx::test]
async fn confirming_a_proposal_sets_the_deliverable_with_its_evidence_once(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let (_, deliverable) = studio
        .contract_due("signed", "pending", on(today() + Duration::days(30)))
        .await;
    stream_rounds(&db, "1", 8).await;
    let path = format!(
        "{}/deliverables/{deliverable}/confirm",
        studio.studio.organisation
    );

    let first = studio.studio.member.call("POST", &path, None).await;
    let again = studio.studio.member.call("POST", &path, None).await;

    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.body["proposals"], json!([]));
    assert_eq!(again.status, StatusCode::CONFLICT);
    let board = studio.call("GET", "/contracts", None).await;
    let confirmed = &board["contracts"][0]["deliverables"][0];
    assert_eq!(confirmed["status"], "verified");
    assert!(
        confirmed["evidence"]
            .as_str()
            .unwrap()
            .starts_with("Streamed 120 of 120 minutes"),
        "{confirmed}"
    );
}

#[sqlx::test]
async fn another_organisations_deliverable_cannot_be_confirmed(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let (_, deliverable) = studio
        .contract_due("signed", "pending", on(today() + Duration::days(30)))
        .await;
    stream_rounds(&db, "1", 8).await;
    let stranger = support::Member::of(&db, &["Other Studio"]).await;
    let other = stranger.organisation("Other Studio").await;

    let response = stranger
        .call(
            "POST",
            &format!("{other}/deliverables/{deliverable}/confirm"),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_contracts_deliverables_take_its_minutes_in_the_order_they_are_due(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let (contract, first) = studio
        .contract_due("signed", "pending", on(today() + Duration::days(10)))
        .await;
    studio
        .call(
            "POST",
            &format!("/contracts/{contract}/deliverables"),
            Some(json!({
                "description": "Two more hours", "duration_minutes": 120,
                "due": on(today() + Duration::days(20)), "status": "pending", "evidence": ""
            })),
        )
        .await;
    stream_rounds(&db, "1", 8).await;

    let proposals = studio.proposals(&db, today()).await;

    let proposed: Vec<&str> = proposals
        .iter()
        .map(|proposal| proposal["deliverable_id"].as_str().unwrap())
        .collect();
    assert_eq!(proposed, [first.as_str()]);
}

#[sqlx::test]
async fn an_overdue_deliverable_is_proposed_missed_only_when_sampling_ran_until_it_was_due(
    db: PgPool,
) {
    let studio = Deal::new(&db, &["1"]).await;
    let (contract, deliverable) = studio
        .contract_due("signed", "pending", on(today() - Duration::days(1)))
        .await;
    sqlx::query("update contracts set signed_at = now() - interval '3 days' where id = $1::uuid")
        .bind(&contract)
        .execute(&db)
        .await
        .unwrap();
    let unsampled = studio.proposals(&db, today()).await;
    sqlx::query(
        "insert into sampling_rounds (started_at, finished_at)
         select at, at from generate_series(now() - interval '3 days', now(), interval '15 minutes') as at",
    )
    .execute(&db)
    .await
    .unwrap();

    let sampled = studio.proposals(&db, today()).await;

    assert!(unsampled.is_empty(), "{unsampled:?}");
    assert_eq!(sampled.len(), 1, "{sampled:?}");
    assert_eq!(sampled[0]["deliverable_id"], deliverable.as_str());
    assert_eq!(sampled[0]["proposed"], "missed");
}

#[sqlx::test]
async fn confirming_keeps_the_evidence_a_member_wrote_before(db: PgPool) {
    let studio = Deal::new(&db, &["1"]).await;
    let (_, deliverable) = studio
        .contract_due("signed", "pending", on(today() + Duration::days(30)))
        .await;
    sqlx::query("update deliverables set evidence = 'VOD noted by hand' where id = $1::uuid")
        .bind(&deliverable)
        .execute(&db)
        .await
        .unwrap();
    stream_rounds(&db, "1", 8).await;

    studio
        .call(
            "POST",
            &format!("/deliverables/{deliverable}/confirm"),
            None,
        )
        .await;

    let board = studio.call("GET", "/contracts", None).await;
    let evidence = board["contracts"][0]["deliverables"][0]["evidence"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        evidence.starts_with("VOD noted by hand\n\nStreamed 120 of 120 minutes"),
        "{evidence}"
    );
}
