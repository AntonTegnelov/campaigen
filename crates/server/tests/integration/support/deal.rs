//! A studio under contract with Yara, a creator on Twitch, for the tests of
//! deliverable verification and its evidence.

use axum::http::StatusCode;
use campaigen_server::attention;
use campaigen_server::discovery::{Archive, LiveStream};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::macros::datetime;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use super::Providers;
use super::directory::{Studio, stream, studio_with_providers};

pub fn criteria(categories: &[&str]) -> Value {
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
pub struct Deal {
    pub studio: Studio,
    pub yara: String,
}

impl Deal {
    pub async fn new(db: &PgPool, categories: &[&str]) -> Self {
        Self::with_providers(db, categories, Providers::default()).await
    }

    /// Like [`Deal::new`], with the server reaching the given systems.
    pub async fn with_providers(db: &PgPool, categories: &[&str], providers: Providers) -> Self {
        let studio = studio_with_providers(db, &[criteria(categories)], providers).await;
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

    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Value {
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

    pub fn contract_input(&self, status: &str) -> Value {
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
    pub async fn contract(&self, status: &str, deliverable: &str) -> String {
        self.contract_due(status, deliverable, json!({ "kind": "unscheduled" }))
            .await
            .0
    }

    /// Like [`Deal::contract`], due as `due` says; returns the ids of the
    /// contract and the deliverable.
    pub async fn contract_due(
        &self,
        status: &str,
        deliverable: &str,
        due: Value,
    ) -> (String, String) {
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
                    "kind": "stream",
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

    pub fn organisation_id(&self) -> Uuid {
        self.studio
            .organisation
            .rsplit('/')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    /// What the streams propose on `today`.
    pub async fn proposals(&self, db: &PgPool, today: Date) -> Vec<Value> {
        let attention = attention::of_organisation(db, self.organisation_id(), today)
            .await
            .unwrap();
        serde_json::to_value(attention.proposals)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }

    pub async fn set_status(&self, contract: &str, status: &str) {
        self.call(
            "PUT",
            &format!("/contracts/{contract}"),
            Some(self.contract_input(status)),
        )
        .await;
    }

    pub async fn streams(&self, contract: &str) -> Value {
        self.call("GET", &format!("/contracts/{contract}/streams"), None)
            .await
    }
}

/// Yara's broadcast `stream_id`, live in `category` with `viewers`.
pub fn yara(stream_id: &str, category: &str, viewers: u32) -> LiveStream {
    LiveStream {
        stream_id: stream_id.to_owned(),
        ..stream("yara", category, viewers, "en")
    }
}

/// Yara's broadcast `b1`, started an hour ago, live in `category`.
pub fn yara_now(category: &str) -> LiveStream {
    LiveStream {
        started_at: OffsetDateTime::now_utc() - Duration::hours(1),
        ..yara("b1", category, 30)
    }
}

pub fn archive_of_b1() -> (String, Archive) {
    (
        "yara".to_owned(),
        Archive {
            video_id: "77".to_owned(),
            stream_id: Some("b1".to_owned()),
            url: "https://www.twitch.tv/videos/77".to_owned(),
            created_at: datetime!(2026-12-01 12:00 UTC),
        },
    )
}
