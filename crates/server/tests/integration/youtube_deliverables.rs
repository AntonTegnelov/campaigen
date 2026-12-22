//! Deliverables checked by YouTube: the channels of creators under contract
//! refreshed by the daily scan, and their uploads that name one of the
//! group's search terms proposed as delivering a video deliverable.

use crate::support::directory::{Studio, studio_with_groups};
use crate::support::videos::{FakeVideos, channel, video};
use campaigen_server::attention;
use campaigen_server::discovery::scanning::scan;
use campaigen_server::discovery::videos::Video;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

/// A channel id as YouTube writes them.
const YARA_CHANNEL: &str = "UCyara000000000000000000";

fn criteria(terms: &[&str]) -> Value {
    json!({
        "categories": [],
        "languages": [],
        "min_average_viewers": null,
        "max_average_viewers": null,
        "min_hours_per_week": null,
        "youtube_terms": terms,
        "min_average_views": null,
        "max_average_views": null
    })
}

/// A studio whose group searches YouTube for "Aeriasong", and Yara, reached
/// on YouTube as `youtube`.
struct Deal {
    studio: Studio,
    yara: String,
}

impl Deal {
    async fn new(db: &PgPool, youtube: &str) -> Self {
        let studio = studio_with_groups(db, &[criteria(&["Aeriasong"])]).await;
        Self::with_studio(studio, youtube).await
    }

    async fn with_studio(studio: Studio, youtube: &str) -> Self {
        let mut deal = Self {
            studio,
            yara: String::new(),
        };
        let party = deal
            .call(
                "POST",
                "/parties",
                Some(json!({
                    "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
                    "identities": [{ "channel": "youtube", "handle": youtube }]
                })),
            )
            .await;
        party["id"].as_str().unwrap().clone_into(&mut deal.yara);
        deal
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

    /// Makes a signed contract with Yara with a deliverable of `kind` (120
    /// minutes long for a stream) for each of `due`, described as
    /// "Video <index>", and returns the deliverables' ids.
    async fn contract(&self, kind: &str, due: &[Value]) -> Vec<String> {
        let board = self
            .call(
                "POST",
                "/contracts",
                Some(json!({
                    "party_id": self.yara,
                    "group_id": self.studio.groups[0],
                    "fee": { "amount_minor": 50_000, "currency": "EUR" },
                    "terms": "A video about Aeriasong",
                    "status": "signed"
                })),
            )
            .await;
        let id = board["contracts"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut board = Value::Null;
        for (index, due) in due.iter().enumerate() {
            board = self
                .call(
                    "POST",
                    &format!("/contracts/{id}/deliverables"),
                    Some(json!({
                        "description": format!("Video {index}"),
                        "kind": kind,
                        "duration_minutes": (kind == "stream").then_some(120),
                        "due": due,
                        "status": "pending",
                        "evidence": ""
                    })),
                )
                .await;
        }
        let contract = board["contracts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|contract| contract["id"] == id.as_str())
            .unwrap();
        contract["deliverables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|deliverable| deliverable["id"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn proposals(&self, db: &PgPool) -> Vec<Value> {
        let organisation: Uuid = self
            .studio
            .organisation
            .rsplit('/')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let attention = attention::of_organisation(db, organisation, today())
            .await
            .unwrap();
        serde_json::to_value(attention.proposals)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

fn on(date: Date) -> Value {
    json!({ "kind": "date", "on": date.to_string() })
}

fn unscheduled() -> Value {
    json!({ "kind": "unscheduled" })
}

/// Yara's upload `id`, published `hours` from now, titled `title`.
fn upload(id: &str, hours: i64, title: &str, description: &str) -> Video {
    Video {
        title: title.to_owned(),
        description: description.to_owned(),
        published_at: OffsetDateTime::now_utc() + Duration::hours(hours),
        ..video(id, YARA_CHANNEL, 100)
    }
}

/// A YouTube with Yara's channel, `@YaraPlays`, and `uploads`, newest
/// first.
fn youtube(uploads: Vec<Video>) -> FakeVideos {
    let mut yara = channel(YARA_CHANNEL, Some(900));
    yara.handle = Some("@YaraPlays".to_owned());
    let youtube = FakeVideos {
        channels: vec![yara],
        ..FakeVideos::default()
    };
    youtube.set_videos(uploads);
    youtube
}

#[sqlx::test]
async fn a_contracted_creators_channel_is_found_by_handle_and_its_uploads_kept(db: PgPool) {
    let deal = Deal::new(&db, "yaraplays").await;
    deal.contract("video", &[unscheduled()]).await;
    let youtube = youtube(vec![upload("v1", 1, "A run", "Thanks to Aeriasong")]);

    scan(&db, &youtube).await.unwrap();
    scan(&db, &youtube).await.unwrap();

    let handle_asks = youtube
        .asks()
        .into_iter()
        .filter(|ask| ask.starts_with("handle"))
        .collect::<Vec<_>>();
    assert_eq!(handle_asks, ["handle @yaraplays"]);
    let kept: Vec<(String, String, String)> =
        sqlx::query_as("select video_id, channel_id, description from youtube_uploads")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        kept,
        [(
            "v1".to_owned(),
            YARA_CHANNEL.to_owned(),
            "Thanks to Aeriasong".to_owned()
        )]
    );
}

#[sqlx::test]
async fn a_contracted_creator_given_by_channel_id_is_asked_about_by_it(db: PgPool) {
    let deal = Deal::new(&db, YARA_CHANNEL).await;
    deal.contract("video", &[unscheduled()]).await;
    let youtube = youtube(vec![upload("v1", 1, "Aeriasong!", "")]);

    scan(&db, &youtube).await.unwrap();

    assert!(
        youtube.asks().contains(&format!("channels {YARA_CHANNEL}")),
        "{:?}",
        youtube.asks()
    );
    assert_eq!(deal.proposals(&db).await.len(), 1);
}

#[sqlx::test]
async fn a_creator_without_a_pending_video_deliverable_is_not_looked_up(db: PgPool) {
    let deal = Deal::new(&db, "@YaraPlays").await;
    deal.contract("stream", &[unscheduled()]).await;
    let youtube = youtube(vec![upload("v1", 1, "Aeriasong", "")]);

    scan(&db, &youtube).await.unwrap();

    assert!(
        !youtube.asks().iter().any(|ask| ask.starts_with("handle")),
        "{:?}",
        youtube.asks()
    );
    assert_eq!(deal.proposals(&db).await, Vec::<Value>::new());
}

#[sqlx::test]
async fn an_upload_naming_a_search_term_proposes_a_video_deliverable_delivered(db: PgPool) {
    let deal = Deal::new(&db, "@YaraPlays").await;
    let deliverables = deal.contract("video", &[unscheduled()]).await;
    let youtube = youtube(vec![
        upload("v3", 2, "Cooking", "Nothing to see"),
        upload("v2", 1, "A cosy run", "Played AERIASONG all evening"),
        upload("v1", -1, "Aeriasong before signing", ""),
    ]);

    scan(&db, &youtube).await.unwrap();
    let proposals = deal.proposals(&db).await;

    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["deliverable_id"], deliverables[0].as_str());
    assert_eq!(proposals[0]["proposed"], "verified");
    assert_eq!(
        proposals[0]["measure"],
        json!({
            "kind": "upload",
            "title": "A cosy run",
            "url": "https://www.youtube.com/watch?v=v2",
            "term": "aeriasong"
        })
    );
    let evidence = proposals[0]["evidence"].as_str().unwrap();
    assert!(
        evidence.contains("naming \"aeriasong\": A cosy run, https://www.youtube.com/watch?v=v2"),
        "{evidence}"
    );
}

#[sqlx::test]
async fn a_contracts_video_deliverables_each_take_their_own_upload_in_due_order(db: PgPool) {
    let deal = Deal::new(&db, "@YaraPlays").await;
    deal.contract(
        "video",
        &[
            unscheduled(),
            on(today() + Duration::days(5)),
            on(today() + Duration::days(1)),
        ],
    )
    .await;
    let youtube = youtube(vec![
        upload("late", 72, "Aeriasong again", ""),
        upload("early", 1, "Aeriasong", ""),
    ]);

    scan(&db, &youtube).await.unwrap();
    let proposals = deal.proposals(&db).await;

    let mut proposed: Vec<(&str, &str)> = proposals
        .iter()
        .map(|proposal| {
            (
                proposal["description"].as_str().unwrap(),
                proposal["measure"]["url"].as_str().unwrap(),
            )
        })
        .collect();
    proposed.sort_unstable();
    assert_eq!(
        proposed,
        [
            ("Video 1", "https://www.youtube.com/watch?v=late"),
            ("Video 2", "https://www.youtube.com/watch?v=early")
        ]
    );
}

#[sqlx::test]
async fn a_deliverable_that_is_not_a_video_takes_no_upload(db: PgPool) {
    let deal = Deal::new(&db, "@YaraPlays").await;
    deal.contract("other", &[on(today() + Duration::days(1))])
        .await;
    deal.contract("video", &[unscheduled()]).await;
    let youtube = youtube(vec![upload("v1", 1, "Aeriasong", "")]);

    scan(&db, &youtube).await.unwrap();
    let proposals = deal.proposals(&db).await;

    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["description"], "Video 0");
    assert_eq!(
        proposals[0]["measure"]["url"],
        "https://www.youtube.com/watch?v=v1"
    );
}

#[sqlx::test]
async fn a_search_term_is_named_only_as_whole_words(db: PgPool) {
    let studio = studio_with_groups(&db, &[criteria(&["Cosy Roguelike"])]).await;
    let deal = Deal::with_studio(studio, "@YaraPlays").await;
    deal.contract("video", &[unscheduled()]).await;
    let youtube = youtube(vec![
        upload("v3", 3, "Tonight", "A cosy roguelike, at last."),
        upload("v2", 2, "Cosy roguelikes ranked", ""),
        upload("v1", 1, "A cosy run", "Roguelike tips"),
    ]);

    scan(&db, &youtube).await.unwrap();
    let proposals = deal.proposals(&db).await;

    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(
        proposals[0]["measure"],
        json!({
            "kind": "upload",
            "title": "Tonight",
            "url": "https://www.youtube.com/watch?v=v3",
            "term": "cosy roguelike"
        })
    );
}
