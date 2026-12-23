//! The worker against a stand-in server on localhost.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use campaigen_worker::server::{Server, ServerError};
use campaigen_worker::tools::{InstalledTools, Tools};
use campaigen_worker::work_once;
use campaigen_worker_api::{CLAIM_PATH, ClaimedJob, Outcome, Report, Tool, Work};
use uuid::Uuid;

/// What the stand-in answers, and what it was told.
#[derive(Default)]
struct Fake {
    /// The answers to reports, in order; accepted once they run out.
    answers: VecDeque<StatusCode>,
    reports: Vec<Report>,
    refuses: bool,
}

type Shared = Arc<Mutex<Fake>>;

async fn claim(State(fake): State<Shared>, headers: HeaderMap) -> Response {
    assert_eq!(headers["authorization"], "Bearer the-token");
    if fake.lock().unwrap().refuses {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(ClaimedJob {
        claim_id: Uuid::new_v4(),
        work: Work::CheckTools,
    })
    .into_response()
}

async fn report(
    State(fake): State<Shared>,
    Path(_claim): Path<Uuid>,
    Json(report): Json<Report>,
) -> StatusCode {
    let mut fake = fake.lock().unwrap();
    fake.reports.push(report);
    fake.answers.pop_front().unwrap_or(StatusCode::NO_CONTENT)
}

async fn start(fake: Fake) -> (Shared, Server) {
    let shared = Arc::new(Mutex::new(fake));
    let router = Router::new()
        .route(CLAIM_PATH, post(claim))
        .route("/api/worker/v1/claims/{claim_id}", post(report))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let server = Server::new(
        reqwest::Client::new(),
        base.parse().unwrap(),
        "the-token".to_owned(),
    )
    .unwrap();
    (shared, server)
}

/// Finds one program at once, or never finishes.
struct FakeTools {
    hangs: bool,
}

impl Tools for FakeTools {
    fn check(&self) -> Pin<Box<dyn Future<Output = Vec<Tool>> + Send + '_>> {
        Box::pin(async {
            if self.hangs {
                std::future::pending::<()>().await;
            }
            vec![Tool {
                name: "ffmpeg".to_owned(),
                version: None,
            }]
        })
    }
}

fn done() -> Report {
    Report::Done {
        outcome: Outcome::Tools {
            tools: vec![Tool {
                name: "ffmpeg".to_owned(),
                version: None,
            }],
        },
    }
}

#[tokio::test]
async fn the_end_of_a_job_is_reported_again_when_the_server_fails() {
    let (fake, server) = start(Fake {
        answers: [StatusCode::BAD_GATEWAY].into(),
        ..Fake::default()
    })
    .await;

    let worked = work_once(&server, &FakeTools { hangs: false })
        .await
        .unwrap();

    assert!(worked);
    assert_eq!(fake.lock().unwrap().reports, [done(), done()]);
}

#[tokio::test(start_paused = true)]
async fn a_worker_says_it_still_works_until_the_job_is_not_its_own_any_more() {
    let (fake, server) = start(Fake {
        answers: [
            StatusCode::NO_CONTENT,
            StatusCode::BAD_GATEWAY,
            StatusCode::CONFLICT,
        ]
        .into(),
        ..Fake::default()
    })
    .await;

    let worked = work_once(&server, &FakeTools { hangs: true })
        .await
        .unwrap();

    assert!(worked);
    assert_eq!(
        fake.lock().unwrap().reports,
        [Report::Working, Report::Working, Report::Working]
    );
}

#[tokio::test]
async fn a_worker_whose_token_is_not_accepted_stops() {
    let (_, server) = start(Fake {
        refuses: true,
        ..Fake::default()
    })
    .await;

    let refused = campaigen_worker::work(&server, &FakeTools { hangs: false }).await;

    assert!(matches!(refused, ServerError::Refused), "{refused}");
}

#[test]
fn a_token_is_never_sent_over_a_network_in_the_clear() {
    let server = |address: &str| {
        Server::new(
            reqwest::Client::new(),
            address.parse().unwrap(),
            "the-token".to_owned(),
        )
        .is_ok()
    };

    assert!(server("https://campaigen.example"));
    assert!(server("http://localhost:8080"));
    assert!(server("http://127.0.0.1:8080"));
    assert!(!server("http://campaigen.example"));
    assert!(!server("http://192.168.1.4:8080"));
}

#[tokio::test]
async fn programs_are_found_by_what_they_say_and_missing_ones_are_named() {
    // Cargo runs everywhere the tests do, and answers both options.
    let cargo = env!("CARGO");
    let tools = InstalledTools {
        ffmpeg: "no-such-program-anywhere".into(),
        ffprobe: "no-such-program-anywhere".into(),
        whisper: cargo.into(),
    };

    let found = tools.check().await;

    assert_eq!(found[0].name, "ffmpeg");
    assert_eq!(found[0].version, None);
    assert_eq!(found[2].name, "whisper.cpp");
    assert!(
        found[2].version.as_ref().unwrap().contains("Rust"),
        "{found:?}"
    );
}
