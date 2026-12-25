//! A story's edit plan: proposed by a language model from the moments that
//! were noted, and corrected by a member.

use std::sync::Mutex;

use crate::moments::{FakeReader, Told, moment};
use crate::support::{Member, Response};
use axum::http::StatusCode;
use campaigen_server::agents::AgentError;
use campaigen_server::video::moments::work_on_searches;
use campaigen_server::video::plans::{
    PlanFuture, PlanRequest, PlannedPart, StoryEditor, work_on_plans,
};
use campaigen_worker_api::graphics::Graphic;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Answers what a test sets, in order.
#[derive(Default)]
struct FakeEditor {
    answers: Mutex<Vec<Result<Vec<PlannedPart>, AgentError>>>,
    /// The moments, the parts of the last plan and the comment of each
    /// request.
    asked: Mutex<Vec<(usize, usize, String)>>,
}

impl StoryEditor for FakeEditor {
    fn plan<'a>(&'a self, request: PlanRequest<'a>) -> PlanFuture<'a> {
        self.asked.lock().unwrap().push((
            request.moments.len(),
            request.last.len(),
            request.comment.to_owned(),
        ));
        let answer = self.answers.lock().unwrap().remove(0);
        Box::pin(async move { answer })
    }
}

fn editor(answers: Vec<Result<Vec<PlannedPart>, AgentError>>) -> FakeEditor {
    FakeEditor {
        answers: Mutex::new(answers),
        ..FakeEditor::default()
    }
}

/// A stretch of a noted moment, in seconds.
fn stretch(moment: usize, from_s: i64, to_s: i64, speed: u32, line: &str) -> PlannedPart {
    PlannedPart::Moment {
        moment,
        from_ms: from_s * 1000,
        to_ms: to_s * 1000,
        speed,
        line: line.to_owned(),
    }
}

fn title(text: &str) -> PlannedPart {
    PlannedPart::Graphic {
        graphic: Graphic::Title {
            title: text.to_owned(),
            subtitle: String::new(),
        },
        duration_ms: 2_000,
        line: String::new(),
    }
}

/// A story with two moments, from 2 to 5 seconds of the short video and
/// from 10 to 410 seconds of the long one.
pub struct Planned {
    pub told: Told,
}

impl Planned {
    pub async fn new(db: &PgPool) -> Self {
        let told = Told::new(db).await;
        told.ask().await;
        let reader = FakeReader::answering(vec![
            Ok(vec![moment(2, 5, "It kills everyone.")]),
            Ok(vec![moment(10, 410, "It is drawn again.")]),
        ]);
        work_on_searches(db, &reader).await.unwrap();
        Self { told }
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Response {
        self.told.footage.studio.call(method, path, body).await
    }

    async fn ask(&self, comment: &str) -> Response {
        let path = format!("/stories/{}/plan", self.told.story);
        self.call("POST", &path, Some(json!({ "comment": comment })))
            .await
    }

    pub async fn board(&self) -> Value {
        let path = format!("/stories/{}/plan", self.told.story);
        self.call("GET", &path, None).await.body
    }

    pub fn footage(&self, from_ms: i64, to_ms: i64, speed: i64) -> Value {
        json!({
            "content": {
                "kind": "footage", "video_id": self.told.footage.short, "from_ms": from_ms,
                "to_ms": to_ms, "speed": speed
            },
            "line": "It was far too strong."
        })
    }
}

fn lines(board: &Value) -> Vec<&str> {
    board["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["line"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn a_plan_is_made_from_the_moments_and_says_how_long_it_is(db: PgPool) {
    let planned = Planned::new(&db).await;
    let editor = editor(vec![Ok(vec![
        stretch(0, 0, 9, 1, "It killed everyone."),
        title("Two days later"),
        stretch(1, 10, 410, 100, "So we drew it again."),
    ])]);

    let before = planned.board().await;
    let asked = planned.ask("").await;
    let twice = planned.ask("").await;
    let made = work_on_plans(&db, &editor).await.unwrap();

    assert_eq!(before["state"], json!({ "kind": "unplanned" }));
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    assert_eq!(asked.body["state"], json!({ "kind": "working" }));
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(made, 1);
    let board = planned.board().await;
    assert_eq!(board["state"], json!({ "kind": "finished" }));
    let parts = board["parts"].as_array().unwrap();
    // Cut to its moment.
    assert_eq!(
        (&parts[0]["content"]["from_ms"], &parts[0]["shown_ms"]),
        (&json!(2_000), &json!(3_000))
    );
    assert_eq!(parts[0]["frame_at_ms"], 4_000);
    assert_eq!(parts[1]["content"]["graphic"]["title"], "Two days later");
    assert_eq!(parts[2]["shown_ms"], 4_000);
    assert_eq!(
        (&board["shown_ms"], &board["length_ms"]),
        (&json!(9_000), &json!(60_000))
    );
}

#[sqlx::test]
async fn a_member_changes_moves_adds_and_removes_parts(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.ask("").await;
    let editor = editor(vec![Ok(vec![
        stretch(0, 2, 5, 1, "One"),
        stretch(1, 10, 20, 2, "Two"),
    ])]);
    work_on_plans(&db, &editor).await.unwrap();
    let story = &planned.told.story;

    let added = planned
        .call(
            "POST",
            &format!("/stories/{story}/parts"),
            Some(planned.footage(0, 3_000, 1)),
        )
        .await;
    let ids: Vec<&str> = added.body["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["id"].as_str().unwrap())
        .collect();
    let turned = json!({ "part_ids": [ids[2], ids[0], ids[1]] });
    let order = format!("/stories/{story}/plan/order");
    let moved = planned.call("PUT", &order, Some(turned)).await;
    let missing = json!({ "part_ids": [ids[2], ids[0]] });
    let missing = planned.call("PUT", &order, Some(missing)).await;
    let mut changed = planned.footage(1_000, 5_000, 2);
    changed["line"] = json!("Changed\nby me ");
    let part = format!("/story-parts/{}", ids[0]);
    let changed = planned.call("PUT", &part, Some(changed)).await;
    let part = format!("/story-parts/{}", ids[1]);
    let removed = planned.call("DELETE", &part, None).await;

    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
    assert_eq!(lines(&moved.body), ["It was far too strong.", "One", "Two"]);
    assert_eq!(missing.status, StatusCode::CONFLICT);
    assert_eq!(changed.body["parts"][1]["shown_ms"], 2_000);
    assert_eq!(changed.body["parts"][1]["edited"], true);
    assert_eq!(
        lines(&removed.body),
        ["It was far too strong.", "Changed by me"]
    );
}

#[sqlx::test]
async fn another_plan_keeps_what_a_member_changed_and_hears_their_comment(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.ask("").await;
    let editor = editor(vec![
        Ok(vec![
            stretch(0, 2, 5, 1, "One"),
            stretch(1, 10, 20, 2, "Two"),
        ]),
        Ok(vec![
            title("New"),
            PlannedPart::Last(1),
            PlannedPart::Last(0),
        ]),
        Ok(vec![title("It left out what was changed")]),
    ]);
    work_on_plans(&db, &editor).await.unwrap();
    let first = planned.board().await["parts"][0]["id"].clone();
    let path = format!("/story-parts/{}", first.as_str().unwrap());
    planned
        .call("PUT", &path, Some(planned.footage(2_000, 4_000, 1)))
        .await;

    planned.ask("Shorter").await;
    work_on_plans(&db, &editor).await.unwrap();
    let second = planned.board().await;
    planned.ask("").await;
    work_on_plans(&db, &editor).await.unwrap();
    let third = planned.board().await;

    let asked = editor.asked.lock().unwrap().clone();
    assert_eq!(asked[1], (2, 2, "Shorter".to_owned()));
    // One nobody changed can stay too.
    assert_eq!(second["parts"][2]["id"], first);
    assert_eq!(lines(&second), ["", "Two", "It was far too strong."]);
    assert_eq!(third["state"]["kind"], "stopped");
    assert_eq!(third["parts"], second["parts"]);
}

/// Strikes every moment of the long video out while the first plan is made.
struct Interrupted {
    db: PgPool,
    asked: Mutex<Vec<usize>>,
}

impl StoryEditor for Interrupted {
    fn plan<'a>(&'a self, request: PlanRequest<'a>) -> PlanFuture<'a> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(request.moments.len());
            sqlx::query("update story_moments set struck = true where from_ms = 10000")
                .execute(&self.db)
                .await
                .unwrap();
            Ok(vec![stretch(request.moments.len() - 1, 2, 20, 1, "One")])
        })
    }
}

#[sqlx::test]
async fn a_plan_is_made_again_when_a_moment_is_struck_out_meanwhile(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.ask("").await;
    let editor = Interrupted {
        db: db.clone(),
        asked: Mutex::default(),
    };

    let made = work_on_plans(&db, &editor).await.unwrap();

    assert_eq!(made, 1);
    assert_eq!(*editor.asked.lock().unwrap(), [2, 1]);
    let part = planned.board().await["parts"][0].clone();
    assert_eq!(part["content"]["to_ms"], 5_000);
}

#[sqlx::test]
async fn a_plan_with_a_part_that_cannot_be_is_not_kept_in_part(db: PgPool) {
    let planned = Planned::new(&db).await;
    let good = || stretch(0, 2, 5, 1, "One");
    let wrong = [
        stretch(7, 2, 5, 1, "No such moment"),
        stretch(1, 10, 410, 1, "Far too long"),
        stretch(1, 10, 11, 100, "Far too short"),
        stretch(1, 10, 20, 0, "Standing still"),
        stretch(0, 20, 30, 1, "Outside its moment"),
        stretch(0, 2, 5, 1, &"a".repeat(301)),
        title(" "),
    ];
    let count = wrong.len();
    let editor = editor(wrong.map(|part| Ok(vec![good(), part])).into());

    for _ in 0..count {
        planned.ask("").await;
        work_on_plans(&db, &editor).await.unwrap();

        let board = planned.board().await;
        assert_eq!(board["state"]["kind"], "stopped");
        assert_eq!(board["parts"], json!([]));
    }
}

#[sqlx::test]
async fn a_part_a_member_makes_has_to_be_one_that_can_be_shown(db: PgPool) {
    let planned = Planned::new(&db).await;
    let path = format!("/stories/{}/parts", planned.told.story);
    let mut elsewhere = planned.footage(0, 3_000, 1);
    elsewhere["content"]["video_id"] = json!(uuid::Uuid::new_v4());
    let mut long = planned.footage(0, 3_000, 1);
    long["line"] = json!("a".repeat(301));
    let alone = json!({ "content": { "kind": "graphic", "duration_ms": 2_000, "graphic": {
        "kind": "comparison", "title": "Damage", "unit": "hp",
        "values": [{ "label": "Before", "value": 900 }]
    }}, "line": "" });

    let mut refused = Vec::new();
    for part in [
        elsewhere,
        long,
        alone,
        planned.footage(0, 9_001, 1),
        planned.footage(3_000, 0, 1),
        planned.footage(-1, 3_000, 1),
        planned.footage(0, 3_000, 0),
        planned.footage(0, 400, 1),
    ] {
        refused.push(planned.call("POST", &path, Some(part)).await.status);
    }

    assert_eq!(refused, [StatusCode::UNPROCESSABLE_ENTITY; 8]);
}

#[sqlx::test]
async fn parts_go_with_the_video_they_show(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.ask("").await;
    let editor = editor(vec![Ok(vec![
        stretch(0, 2, 5, 1, "One"),
        title("Two"),
        stretch(1, 10, 20, 2, "Three"),
    ])]);
    work_on_plans(&db, &editor).await.unwrap();

    let mut story = planned.told.footage.story();
    story["video_ids"] = json!([planned.told.footage.short]);
    let path = format!("/stories/{}", planned.told.story);
    planned.call("PUT", &path, Some(story)).await;

    assert_eq!(lines(&planned.board().await), ["One", ""]);
}

#[sqlx::test]
async fn a_plan_needs_moments_and_is_the_organisations_own(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.ask("").await;
    let editor = editor(vec![Ok(vec![stretch(0, 2, 5, 1, "One")])]);
    work_on_plans(&db, &editor).await.unwrap();
    let part = planned.board().await["parts"][0]["id"].clone();
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let story = &planned.told.story;
    let part = part.as_str().unwrap();

    let mut answers = Vec::new();
    for (method, path, body) in [
        ("GET", format!("/stories/{story}/plan"), None),
        (
            "POST",
            format!("/stories/{story}/parts"),
            Some(planned.footage(0, 3_000, 1)),
        ),
        (
            "PUT",
            format!("/story-parts/{part}"),
            Some(planned.footage(0, 3_000, 1)),
        ),
        ("DELETE", format!("/story-parts/{part}"), None),
    ] {
        let path = format!("{norclin}{path}");
        answers.push(stranger.call(method, &path, body).await.status);
    }
    sqlx::query("update story_moments set struck = true")
        .execute(&db)
        .await
        .unwrap();
    let nothing = planned.ask("").await;

    assert_eq!(answers, [StatusCode::NOT_FOUND; 4]);
    assert_eq!(nothing.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_graphic_is_shown_as_it_will_look_if_it_can_be_drawn(db: PgPool) {
    let planned = Planned::new(&db).await;
    let path = |graphic: Value| {
        let of: String =
            url::form_urlencoded::byte_serialize(graphic.to_string().as_bytes()).collect();
        format!("/graphic?of={of}")
    };
    let steps = |steps: Value| json!({ "kind": "steps", "title": "Why & how", "steps": steps });

    let shown = planned
        .call("GET", &path(steps(json!(["One", "Two <b>"]))), None)
        .await;
    let alone = planned
        .call("GET", &path(steps(json!(["One"]))), None)
        .await;
    let nothing = planned.call("GET", "/graphic?of=nothing", None).await;

    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(alone.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(nothing.status, StatusCode::UNPROCESSABLE_ENTITY);
}
