//! The streams of creators under contract: looked up every sampling round
//! while a deliverable is pending, and listed with their contract.

mod support;

use axum::http::StatusCode;
use campaigen_server::discovery::LiveStream;
use campaigen_server::discovery::sampling::sample_round;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::directory::{FakeDirectory, Studio, stream, studio_with_groups};
use time::macros::datetime;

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

    /// Makes a contract with Yara with one deliverable, and returns its id.
    async fn contract(&self, status: &str, deliverable: &str) -> String {
        let board = self
            .call("POST", "/contracts", Some(self.contract_input(status)))
            .await;
        let id = board["contracts"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        self.call(
            "POST",
            &format!("/contracts/{id}/deliverables"),
            Some(json!({
                "description": "Two hours of Aeriasong",
                "duration_minutes": 120,
                "due": { "kind": "unscheduled" },
                "status": deliverable,
                "evidence": ""
            })),
        )
        .await;
        id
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
