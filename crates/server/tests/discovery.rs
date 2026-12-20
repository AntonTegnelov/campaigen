//! A campaign group's discovery criteria, and searching Twitch's categories
//! for them.

mod support;

use std::sync::Arc;

use axum::http::StatusCode;
use campaigen_server::discovery::{
    DirectoryError, DirectoryFuture, StreamDirectory, TwitchCategory,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Member, Providers, Response};

const PARABEL: &str = "Parabel Game Studio";

/// A directory that knows two categories.
struct FakeDirectory;

impl StreamDirectory for FakeDirectory {
    fn search_categories<'a>(&'a self, query: &'a str) -> DirectoryFuture<'a, Vec<TwitchCategory>> {
        let found = ["Slay the Spire", "Slime Rancher"]
            .iter()
            .enumerate()
            .filter(|(_, name)| name.to_lowercase().contains(&query.to_lowercase()))
            .map(|(index, name)| TwitchCategory {
                id: (1000 + index).to_string(),
                name: (*name).to_owned(),
            })
            .collect();
        Box::pin(async move { Ok::<_, DirectoryError>(found) })
    }
}

struct Studio {
    member: Member,
    parabel: String,
    group: String,
}

fn id_of(response: &Response) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

async fn studio_with(member: Member) -> Studio {
    let parabel = member.organisation(PARABEL).await;
    let brand = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let brand = id_of(&brand);
    let timing = json!({ "kind": "undated" });
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({ "brand_id": brand, "name": "Launch", "goal": "", "timing": timing })),
        )
        .await;
    let campaign = id_of(&campaign);
    let detail = member
        .call(
            "POST",
            &format!("{parabel}/campaigns/{campaign}/groups"),
            Some(json!({ "name": "Streamers", "criteria": "Cosy roguelikes" })),
        )
        .await;
    let group = detail.body["groups"][0]["id"].as_str().unwrap().to_owned();
    Studio {
        member,
        parabel,
        group,
    }
}

async fn studio(db: &PgPool) -> Studio {
    studio_with(Member::of(db, &["Norclin", PARABEL]).await).await
}

fn criteria() -> Value {
    json!({
        "categories": [
            { "id": "1001", "name": "Slime Rancher" },
            { "id": "1000", "name": "Slay the Spire" }
        ],
        "languages": ["SV", "en", "en"],
        "min_average_viewers": 50,
        "max_average_viewers": 500,
        "min_hours_per_week": 6
    })
}

impl Studio {
    async fn put_criteria(&self, input: Value) -> Response {
        self.member
            .call(
                "PUT",
                &format!("{}/groups/{}/discovery", self.parabel, self.group),
                Some(input),
            )
            .await
    }
}

#[sqlx::test]
async fn a_group_without_criteria_has_empty_ones(db: PgPool) {
    let studio = studio(&db).await;

    let response = studio
        .member
        .call(
            "GET",
            &format!("{}/groups/{}/discovery", studio.parabel, studio.group),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(response.body["group_name"], "Streamers");
    assert_eq!(response.body["campaign_name"], "Launch");
    assert_eq!(response.body["categories"], json!([]));
    assert_eq!(response.body["languages"], json!([]));
    assert_eq!(response.body["min_average_viewers"], Value::Null);
}

#[sqlx::test]
async fn criteria_are_kept_with_languages_once_each_and_categories_by_name(db: PgPool) {
    let studio = studio(&db).await;

    let response = studio.put_criteria(criteria()).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(response.body["languages"], json!(["en", "sv"]));
    assert_eq!(
        response.body["categories"],
        json!([
            { "id": "1000", "name": "Slay the Spire" },
            { "id": "1001", "name": "Slime Rancher" }
        ])
    );
    assert_eq!(response.body["min_average_viewers"], 50);
    assert_eq!(response.body["max_average_viewers"], 500);
    assert_eq!(response.body["min_hours_per_week"], 6);
}

#[sqlx::test]
async fn criteria_replace_the_earlier_ones(db: PgPool) {
    let studio = studio(&db).await;
    studio.put_criteria(criteria()).await;
    let fewer = json!({
        "categories": [{ "id": "1000", "name": "Slay the Spire" }],
        "languages": [],
        "min_average_viewers": null,
        "max_average_viewers": null,
        "min_hours_per_week": null
    });

    let response = studio.put_criteria(fewer).await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(response.body["categories"].as_array().unwrap().len(), 1);
    assert_eq!(response.body["languages"], json!([]));
    assert_eq!(response.body["max_average_viewers"], Value::Null);
}

#[sqlx::test]
async fn criteria_that_cannot_be_met_are_refused(db: PgPool) {
    let studio = studio(&db).await;
    let mut inverted = criteria();
    inverted["min_average_viewers"] = json!(600);
    let mut long_week = criteria();
    long_week["min_hours_per_week"] = json!(169);
    let mut not_a_language = criteria();
    not_a_language["languages"] = json!(["english"]);
    let mut not_a_category = criteria();
    not_a_category["categories"] = json!([{ "id": "../x", "name": "Slay" }]);

    for input in [inverted, long_week, not_a_language, not_a_category] {
        let response = studio.put_criteria(input.clone()).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{input}");
    }
}

#[sqlx::test]
async fn a_group_of_another_organisation_is_not_found(db: PgPool) {
    let studio = studio(&db).await;
    let norclin = studio.member.organisation("Norclin").await;

    let response = studio
        .member
        .call(
            "PUT",
            &format!("{norclin}/groups/{}/discovery", studio.group),
            Some(criteria()),
        )
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn categories_are_searched_by_name(db: PgPool) {
    let providers = Providers {
        directory: Arc::new(FakeDirectory),
        ..Providers::default()
    };
    let studio =
        studio_with(Member::with_providers(&db, &["Norclin", PARABEL], providers).await).await;

    let response = studio
        .member
        .call(
            "GET",
            &format!("{}/twitch-categories?query=slay", studio.parabel),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_eq!(
        response.body,
        json!([{ "id": "1000", "name": "Slay the Spire" }])
    );
}

#[sqlx::test]
async fn without_a_twitch_application_searching_says_it_is_unavailable(db: PgPool) {
    let studio = studio(&db).await;

    let response = studio
        .member
        .call(
            "GET",
            &format!("{}/twitch-categories?query=slay", studio.parabel),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::BAD_GATEWAY);
    assert!(
        response.body.to_string().contains("no Twitch application"),
        "{}",
        response.body
    );
}
