//! The worker against a stand-in server on localhost.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path as FilePath, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use campaigen_worker::Worker;
use campaigen_worker::library::Library;
use campaigen_worker::media::content_hash;
use campaigen_worker::server::{Server, ServerError};
use campaigen_worker::tools::{InstalledTools, Tools};
use campaigen_worker::transcribe::{Stretch, Transcriber, WordsFuture};
use campaigen_worker_api::{CLAIM_PATH, ClaimedJob, Outcome, Part, Report, Tool, Word, Work};
use uuid::Uuid;

/// What the stand-in answers, and what it was told.
#[derive(Default)]
struct Fake {
    /// The job it gives; to check the tools when none is set.
    work: Option<Work>,
    /// The answers to reports, in order; accepted once they run out.
    answers: VecDeque<StatusCode>,
    reports: Vec<Report>,
    refuses: bool,
}

type Shared = Arc<Mutex<Fake>>;

async fn claim(State(fake): State<Shared>, headers: HeaderMap) -> Response {
    assert_eq!(headers["authorization"], "Bearer the-token");
    let fake = fake.lock().unwrap();
    if fake.refuses {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(ClaimedJob {
        claim_id: Uuid::new_v4(),
        work: fake.work.clone().unwrap_or(Work::CheckTools),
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

async fn start(fake: Fake, tools: FakeTools) -> (Shared, Worker) {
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
    let worker = Worker {
        server,
        library: Library::new(&folder()),
        tools: Box::new(tools),
        transcriber: Box::new(Counting),
    };
    (shared, worker)
}

/// A folder of its own under the system's temporary one, not made yet.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("campaigen-worker-{}", Uuid::new_v4()))
}

/// Hears the number of each minute at its start, and nothing in a language
/// it does not know.
struct Counting;

impl Transcriber for Counting {
    fn transcribe<'a>(
        &'a self,
        _file: &'a FilePath,
        stretch: Stretch,
        language: &'a str,
    ) -> WordsFuture<'a> {
        Box::pin(async move {
            if language != "en" {
                return Err("it does not know that language".to_owned());
            }
            Ok(
                (stretch.from_ms.div_ceil(60_000)..stretch.to_ms.div_ceil(60_000))
                    .map(|minute| Word {
                        text: minute.to_string(),
                        from_ms: minute * 60_000,
                        to_ms: minute * 60_000 + 500,
                    })
                    .collect(),
            )
        })
    }
}

/// A file the worker has registered, and the work to transcribe it, 25
/// minutes long.
fn registered(worker: &Worker, language: &str, from_ms: u64) -> (PathBuf, Work) {
    let folder = folder();
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("video.mp4");
    std::fs::write(&file, "the content").unwrap();
    let source_id = Uuid::new_v4();
    let list = worker.library.open().unwrap();
    list.remember(source_id, file.to_str().unwrap()).unwrap();
    let work = Work::Transcribe {
        source_id,
        content_hash: content_hash(&file).unwrap(),
        duration_ms: 25 * 60_000,
        language: language.to_owned(),
        from_ms,
    };
    (file, work)
}

/// The stretches reported, in minutes, with the words said in each.
fn stretches(reports: &[Report]) -> Vec<(u64, u64, Vec<String>)> {
    reports
        .iter()
        .filter_map(|report| match report {
            Report::Part {
                part:
                    Part::Said {
                        from_ms,
                        to_ms,
                        words,
                    },
            } => Some((
                from_ms / 60_000,
                to_ms / 60_000,
                words.iter().map(|word| word.text.clone()).collect(),
            )),
            _ => None,
        })
        .collect()
}

fn minutes(from: u64, to: u64) -> (u64, u64, Vec<String>) {
    (
        from,
        to,
        (from..to).map(|minute| minute.to_string()).collect(),
    )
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
    let (fake, worker) = start(
        Fake {
            answers: [StatusCode::BAD_GATEWAY].into(),
            ..Fake::default()
        },
        FakeTools { hangs: false },
    )
    .await;

    let had_job = worker.work_once().await.unwrap();

    assert!(had_job);
    assert_eq!(fake.lock().unwrap().reports, [done(), done()]);
}

#[tokio::test(start_paused = true)]
async fn a_worker_says_it_still_works_until_the_job_is_not_its_own_any_more() {
    let (fake, worker) = start(
        Fake {
            answers: [
                StatusCode::NO_CONTENT,
                StatusCode::BAD_GATEWAY,
                StatusCode::CONFLICT,
            ]
            .into(),
            ..Fake::default()
        },
        FakeTools { hangs: true },
    )
    .await;

    let had_job = worker.work_once().await.unwrap();

    assert!(had_job);
    assert_eq!(
        fake.lock().unwrap().reports,
        [Report::Working, Report::Working, Report::Working]
    );
}

#[tokio::test]
async fn a_worker_whose_token_is_not_accepted_stops() {
    let (_, worker) = start(
        Fake {
            refuses: true,
            ..Fake::default()
        },
        FakeTools { hangs: false },
    )
    .await;

    let refused = worker.work().await;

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
        model: Some("no-such-model-anywhere.bin".into()),
    };

    let found = tools.check().await;

    assert_eq!(found[0].name, "ffmpeg");
    assert_eq!(found[0].version, None);
    assert_eq!(found[2].name, "whisper.cpp");
    assert!(
        found[2].version.as_ref().unwrap().contains("Rust"),
        "{found:?}"
    );
    assert_eq!(found[3].name, "speech model");
    assert_eq!(found[3].version, None);
}

const READY: FakeTools = FakeTools { hangs: false };

#[tokio::test]
async fn a_video_is_transcribed_in_stretches_from_where_it_was_left() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "en", 10 * 60_000);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    assert_eq!(stretches(&reports), [minutes(10, 20), minutes(20, 25)]);
    assert_eq!(
        reports.last(),
        Some(&Report::Done {
            outcome: Outcome::Transcribed
        })
    );
}

#[tokio::test]
async fn a_stretch_is_sent_again_when_the_server_fails_and_none_after_the_job_is_lost() {
    let answers = [
        StatusCode::BAD_GATEWAY,
        StatusCode::NO_CONTENT,
        StatusCode::CONFLICT,
    ];
    let (fake, worker) = start(
        Fake {
            answers: answers.into(),
            ..Fake::default()
        },
        READY,
    )
    .await;
    let (_, work) = registered(&worker, "en", 0);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    assert_eq!(
        stretches(&reports),
        [minutes(0, 10), minutes(0, 10), minutes(10, 20)]
    );
    assert_eq!(reports.len(), 3);
}

/// The reason the only report gives for the job's failure.
fn failure(fake: &Shared) -> String {
    match fake.lock().unwrap().reports.as_slice() {
        [Report::Failed { reason }] => reason.clone(),
        other => panic!("not one failure: {other:?}"),
    }
}

#[tokio::test]
async fn a_job_about_a_video_that_changed_is_gone_or_is_unknown_says_what_to_do() {
    for (change, expected) in [
        ("changed", "has changed since it was added"),
        ("gone", "is not where it was"),
        ("unknown", "does not know where the video is"),
    ] {
        let (fake, mut worker) = start(Fake::default(), READY).await;
        let (file, work) = registered(&worker, "en", 0);
        fake.lock().unwrap().work = Some(work);
        match change {
            "changed" => std::fs::write(&file, "other content").unwrap(),
            "gone" => std::fs::remove_file(&file).unwrap(),
            _ => worker.library = Library::new(&folder()),
        }

        worker.work_once().await.unwrap();

        let reason = failure(&fake);
        assert!(
            reason.contains(expected) && reason.contains("campaigen-worker add"),
            "{reason}"
        );
    }
}

#[tokio::test]
async fn a_transcriber_that_fails_fails_the_job_with_its_reason() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "xx", 0);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    assert_eq!(failure(&fake), "it does not know that language");
}
