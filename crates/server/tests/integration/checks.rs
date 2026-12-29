//! Checking a kept clip against its contract: a language model observes it a
//! window at a time and concludes each term, and a member decides what
//! becomes evidence.

use std::sync::Mutex;

use crate::readings::{JPEG, Kept, frame, said};
use crate::support::Member;
use axum::http::StatusCode;
use campaigen_server::agents::AgentError;
use campaigen_server::clips::checks::{
    Agreement, ClipReviewer, ClipWindow, Conclusion, Observation, ReviewFuture, Verdict,
    work_on_checks,
};
use serde_json::{Value, json};
use sqlx::PgPool;

const MINUTE: i64 = 60_000;

/// Answers what a test sets, in order, and then with nothing.
#[derive(Default)]
pub struct FakeReviewer {
    observations: Mutex<Vec<Result<Vec<Observation>, AgentError>>>,
    conclusions: Mutex<Vec<Result<Vec<Conclusion>, AgentError>>>,
    /// Each window: its ends in minutes, its lines and its frames.
    windows: Mutex<Vec<(i64, i64, usize, usize)>>,
    /// The terms each window was looked at for.
    terms: Mutex<Vec<String>>,
    /// What each conclusion was asked from: how much was observed, and how
    /// much was skipped.
    concluded: Mutex<Vec<(usize, i64)>>,
}

fn next<T>(answers: &Mutex<Vec<Result<Vec<T>, AgentError>>>) -> Result<Vec<T>, AgentError> {
    let mut answers = answers.lock().unwrap();
    if answers.is_empty() {
        Ok(Vec::new())
    } else {
        answers.remove(0)
    }
}

impl ClipReviewer for FakeReviewer {
    fn observe<'a>(
        &'a self,
        agreement: &'a Agreement,
        window: ClipWindow<'a>,
    ) -> ReviewFuture<'a, Observation> {
        assert_eq!(agreement.deliverable, "Two hours of Aeriasong");
        self.terms.lock().unwrap().push(agreement.terms.clone());
        self.windows.lock().unwrap().push((
            window.from_ms / MINUTE,
            window.to_ms / MINUTE,
            window.lines.len(),
            window.frames.len(),
        ));
        let answer = next(&self.observations);
        Box::pin(async move { answer })
    }

    fn conclude<'a>(
        &'a self,
        _: &'a Agreement,
        observations: &'a [Observation],
        skipped_ms: i64,
    ) -> ReviewFuture<'a, Conclusion> {
        self.concluded
            .lock()
            .unwrap()
            .push((observations.len(), skipped_ms));
        let answer = next(&self.conclusions);
        Box::pin(async move { answer })
    }
}

fn observation(at_ms: i64, what: &str) -> Observation {
    Observation {
        at_ms,
        what: what.to_owned(),
    }
}

fn conclusion(verdict: Verdict, observations: &[usize]) -> Conclusion {
    Conclusion {
        term: "Shows the store page".to_owned(),
        verdict,
        why: "It was open.".to_owned(),
        observations: observations.to_vec(),
    }
}

/// A kept clip of 15 minutes a worker went through: a line in each of its
/// windows, and a frame every five minutes.
async fn watched(db: &PgPool) -> Kept {
    let kept = Kept::new(db).await;
    let token = kept.worker().await;
    kept.ask().await;
    let claim = kept.claim(&token).await.body;
    for at_ms in [0, 300_000, 600_000] {
        kept.report(&token, &claim, frame(at_ms, &JPEG)).await;
    }
    kept.report(&token, &claim, said(0, 600_000, "Hello")).await;
    kept.report(&token, &claim, said(600_000, 900_000, "Bye"))
        .await;
    let done = json!({ "kind": "done", "outcome": { "kind": "clip_read" } });
    let ended = kept.report(&token, &claim, done).await;
    assert_eq!(ended, StatusCode::NO_CONTENT);
    kept
}

/// A clip with one finding that the store page was shown, after 5 minutes.
async fn found(db: &PgPool) -> Kept {
    let kept = watched(db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() =
        vec![Ok(vec![observation(302_000, "The store page.")])];
    *reviewer.conclusions.lock().unwrap() = vec![Ok(vec![conclusion(Verdict::Met, &[0])])];
    work_on_checks(db, &reviewer).await.unwrap();
    kept
}

async fn decide(kept: &Kept, status: &str) -> crate::support::Response {
    let check = kept.check().await;
    let id = check["findings"][0]["id"].as_str().unwrap();
    let path = format!("/clip-findings/{id}/decision");
    kept.call("PUT", &path, Some(json!({ "status": status })))
        .await
}

async fn evidence(db: &PgPool) -> String {
    sqlx::query_scalar("select evidence from deliverables")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test]
async fn a_clip_is_looked_at_in_windows_and_each_term_concluded_once(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() = vec![
        Ok(vec![
            observation(302_000, "The store page."),
            observation(700_000, "Past the window."),
        ]),
        Ok(vec![observation(610_000, "The store page again.")]),
    ];
    *reviewer.conclusions.lock().unwrap() = vec![Ok(vec![conclusion(Verdict::Met, &[0, 1])])];

    let made = work_on_checks(&db, &reviewer).await.unwrap();

    assert_eq!(made, 1);
    assert_eq!(
        *reviewer.windows.lock().unwrap(),
        [(0, 10, 1, 2), (10, 15, 1, 1)]
    );
    assert_eq!(*reviewer.concluded.lock().unwrap(), [(2, 0)]);
    let check = kept.check().await;
    assert_eq!(check["state"], json!({ "kind": "finished" }));
    let finding = &check["findings"][0];
    assert_eq!(
        (&finding["verdict"], &finding["status"]),
        (&json!("met"), &json!("proposed"))
    );
    assert_eq!(
        finding["moments"],
        json!([
            { "at_ms": 302_000, "what": "The store page.", "frame_at_ms": 300_000 },
            { "at_ms": 610_000, "what": "The store page again.", "frame_at_ms": 600_000 },
        ])
    );
}

#[sqlx::test]
async fn only_the_frames_a_finding_points_at_are_kept_and_only_members_see_them(db: PgPool) {
    let kept = found(&db).await;
    let path = |at: i64| format!("/clips/{}/frame?at={at}", kept.clip);

    let shown = kept.call("GET", &path(300_000), None).await;
    let dropped = kept.call("GET", &path(0), None).await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let strange = stranger
        .call("GET", &format!("{norclin}{}", path(300_000)), None)
        .await;

    assert_eq!(shown.status, StatusCode::OK);
    assert_eq!(dropped.status, StatusCode::NOT_FOUND);
    assert_eq!(strange.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_confirmed_finding_becomes_evidence_once(db: PgPool) {
    let kept = found(&db).await;
    let before = evidence(&db).await;

    let confirmed = decide(&kept, "confirmed").await;
    let again = decide(&kept, "confirmed").await;

    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.body);
    assert_eq!(
        confirmed.body[0]["check"]["findings"][0]["status"],
        "confirmed"
    );
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(
        evidence(&db).await,
        format!(
            "{before}\nShows the store page: met. It was open. (Kept clip of stream b1 at 0:05:02)"
        )
    );
}

#[sqlx::test]
async fn a_dismissed_finding_is_no_evidence_until_it_is_confirmed_after_all(db: PgPool) {
    let kept = found(&db).await;
    let before = evidence(&db).await;

    let dismissed = decide(&kept, "dismissed").await;
    let unchanged = evidence(&db).await;
    let confirmed = decide(&kept, "confirmed").await;

    assert_eq!(
        dismissed.body[0]["check"]["findings"][0]["status"],
        "dismissed"
    );
    assert_eq!(unchanged, before);
    assert_eq!(confirmed.status, StatusCode::OK);
    assert_ne!(evidence(&db).await, before);
}

#[sqlx::test]
async fn evidence_that_would_grow_too_long_to_edit_is_left_as_it_is(db: PgPool) {
    let kept = found(&db).await;
    sqlx::query("update deliverables set evidence = repeat('a', 1990)")
        .execute(&db)
        .await
        .unwrap();

    let refused = decide(&kept, "confirmed").await;

    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(evidence(&db).await.len(), 1990);
    assert_eq!(kept.check().await["findings"][0]["status"], "proposed");
}

#[sqlx::test]
async fn another_organisation_decides_no_finding(db: PgPool) {
    let kept = found(&db).await;
    let check = kept.check().await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let id = check["findings"][0]["id"].as_str().unwrap();

    let strange = stranger
        .call(
            "PUT",
            &format!("{norclin}/clip-findings/{id}/decision"),
            Some(json!({ "status": "confirmed" })),
        )
        .await;

    assert_eq!(strange.status, StatusCode::NOT_FOUND);
    assert_eq!(kept.check().await["findings"][0]["status"], "proposed");
}

#[sqlx::test]
async fn a_check_that_stopped_goes_on_where_it_was_without_a_worker(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() = vec![
        Ok(vec![observation(1_000, "The store page.")]),
        Err(AgentError::Unavailable("overloaded".to_owned())),
    ];
    work_on_checks(&db, &reviewer).await.unwrap();
    let stopped = kept.check().await["state"].clone();

    let asked = kept.ask().await;
    work_on_checks(&db, &reviewer).await.unwrap();

    assert_eq!(
        stopped,
        json!({
            "kind": "stopped",
            "reason": "the language model could not be reached: overloaded"
        })
    );
    assert_eq!(
        asked.body[0]["check"]["state"],
        json!({ "kind": "comparing" })
    );
    let windows: Vec<i64> = reviewer
        .windows
        .lock()
        .unwrap()
        .iter()
        .map(|window| window.0)
        .collect();
    assert_eq!(windows, [0, 10, 10]);
    assert_eq!(*reviewer.concluded.lock().unwrap(), [(1, 0)]);
}

async fn change_terms(db: &PgPool, terms: &str) {
    sqlx::query("update contracts set terms = $1")
        .bind(terms)
        .execute(db)
        .await
        .unwrap();
}

#[sqlx::test]
async fn every_window_is_looked_at_for_the_terms_the_check_began_with(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() = vec![
        Ok(Vec::new()),
        Err(AgentError::Unavailable("overloaded".to_owned())),
    ];
    change_terms(&db, "Shows the store page.").await;
    work_on_checks(&db, &reviewer).await.unwrap();

    change_terms(&db, "Says the release date.").await;
    kept.ask().await;
    work_on_checks(&db, &reviewer).await.unwrap();

    assert_eq!(
        *reviewer.terms.lock().unwrap(),
        ["Shows the store page."; 3]
    );
}

#[sqlx::test]
async fn a_check_the_model_would_not_conclude_starts_over(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() = vec![Ok(vec![observation(1_000, "The store page.")])];
    *reviewer.conclusions.lock().unwrap() = vec![Err(AgentError::Refused)];
    work_on_checks(&db, &reviewer).await.unwrap();
    let stopped = kept.check().await["state"]["kind"].clone();
    change_terms(&db, "Says the release date.").await;

    kept.ask().await;
    work_on_checks(&db, &reviewer).await.unwrap();

    assert_eq!(stopped, "stopped");
    assert_eq!(reviewer.windows.lock().unwrap().len(), 4);
    assert_eq!(reviewer.terms.lock().unwrap()[2], "Says the release date.");
    assert_eq!(*reviewer.concluded.lock().unwrap(), [(1, 0), (0, 0)]);
}

#[sqlx::test]
async fn a_window_the_model_declines_is_skipped_and_the_conclusion_is_told(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    *reviewer.observations.lock().unwrap() = vec![Err(AgentError::Refused)];

    work_on_checks(&db, &reviewer).await.unwrap();

    assert_eq!(*reviewer.concluded.lock().unwrap(), [(0, 600_000)]);
    let check = kept.check().await;
    assert_eq!(check["state"], json!({ "kind": "finished" }));
    assert_eq!(check["skipped_ms"], 600_000);
    assert_eq!(check["findings"], Value::Array(Vec::new()));
}

#[sqlx::test]
async fn an_answer_with_a_term_that_cannot_be_kept_is_not_kept_in_part(db: PgPool) {
    let kept = watched(&db).await;
    let reviewer = FakeReviewer::default();
    let nameless = Conclusion {
        term: " ".to_owned(),
        ..conclusion(Verdict::NotSeen, &[])
    };
    *reviewer.conclusions.lock().unwrap() =
        vec![Ok(vec![conclusion(Verdict::Unclear, &[]), nameless])];

    work_on_checks(&db, &reviewer).await.unwrap();

    let check = kept.check().await;
    assert_eq!(check["state"]["kind"], "stopped");
    assert_eq!(check["findings"], Value::Array(Vec::new()));
}
