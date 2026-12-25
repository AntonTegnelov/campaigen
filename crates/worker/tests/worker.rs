//! The worker against a stand-in server on localhost.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path as FilePath, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker::Worker;
use campaigen_worker::films::{Film, Rendered};
use campaigen_worker::library::Library;
use campaigen_worker::media::content_hash;
use campaigen_worker::server::{Server, ServerError};
use campaigen_worker::shorts::{
    FilmFuture, RenderFuture, Renderer, SpokenOver, Voice, VoiceFuture,
};
use campaigen_worker::speak::{Speaker, Spoken, SpokenFuture};
use campaigen_worker::stills::{StillFuture, StillTaker};
use campaigen_worker::tools::{InstalledTools, Tools};
use campaigen_worker::transcribe::{Heard, HeardFuture, Stretch, Transcriber, WhisperCli};
use campaigen_worker_api::graphics::Graphic;
use campaigen_worker_api::{
    CLAIM_PATH, ClaimedJob, Framing, Narrated, NewSource, Outcome, Part, RegisteredSource, Report,
    SOURCES_PATH, Short, Shows, SpokenLine, StillAt, StoryPiece, Storyline, Tool, Word, Work,
};
use uuid::Uuid;

/// What the stand-in answers, and what it was told.
#[derive(Default)]
struct Fake {
    /// The job it gives; to check the tools when none is set.
    work: Option<Work>,
    /// The answers to reports, in order; accepted once they run out.
    answers: VecDeque<StatusCode>,
    reports: Vec<Report>,
    /// The clip it gives.
    clip: Vec<u8>,
    /// The shorts uploaded.
    shorts: Vec<Vec<u8>>,
    refuses: bool,
    /// The videos registered.
    registered: Vec<NewSource>,
}

/// The id every registered video gets.
const FILM: Uuid = Uuid::from_u128(7);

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

/// Knows no video but those registered here.
async fn sources(State(fake): State<Shared>) -> Json<Vec<Uuid>> {
    let registered = fake.lock().unwrap().registered.len();
    Json(vec![FILM; registered.min(1)])
}

async fn register(
    State(fake): State<Shared>,
    Json(source): Json<NewSource>,
) -> Json<RegisteredSource> {
    let mut fake = fake.lock().unwrap();
    fake.registered.push(source);
    Json(RegisteredSource { id: FILM })
}

async fn clip(State(fake): State<Shared>, headers: HeaderMap) -> Vec<u8> {
    assert_eq!(headers["authorization"], "Bearer the-token");
    fake.lock().unwrap().clip.clone()
}

async fn upload(
    State(fake): State<Shared>,
    Path(_claim): Path<Uuid>,
    headers: HeaderMap,
    short: Bytes,
) -> StatusCode {
    assert_eq!(headers["authorization"], "Bearer the-token");
    assert_eq!(headers["content-length"], short.len().to_string().as_str());
    let mut fake = fake.lock().unwrap();
    fake.shorts.push(short.to_vec());
    fake.answers.pop_front().unwrap_or(StatusCode::NO_CONTENT)
}

async fn start(fake: Fake, tools: FakeTools) -> (Shared, Worker) {
    let shared = Arc::new(Mutex::new(fake));
    let router = Router::new()
        .route(CLAIM_PATH, post(claim))
        .route("/api/worker/v1/claims/{claim_id}", post(report))
        .route("/api/worker/v1/claims/{claim_id}/short", put(upload))
        .route("/api/worker/v1/claims/{claim_id}/preview", put(upload))
        .route("/api/worker/v1/claims/{claim_id}/clip", get(clip))
        .route("/api/worker/v1/claims/{claim_id}/take", get(clip))
        .route(SOURCES_PATH, get(sources).post(register))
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
        stills: Box::new(Timestamps),
        renderer: Box::new(Naming),
        speaker: Box::new(MinuteALine),
        ffprobe: "ffprobe".into(),
        scratch: folder(),
        films: folder(),
    };
    (shared, worker)
}

/// A folder of its own under the system's temporary one, not made yet.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("campaigen-worker-{}", Uuid::new_v4()))
}

/// Renders shorts that hold only when they are from.
struct Naming;

impl Renderer for Naming {
    fn render<'a>(
        &'a self,
        _file: &'a FilePath,
        short: &'a Short,
        folder: &'a FilePath,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let rendered = folder.join("rendered.mp4");
            std::fs::write(&rendered, format!("{} to {}", short.from_ms, short.to_ms)).unwrap();
            Ok(rendered)
        })
    }

    fn voice<'a>(
        &'a self,
        take: &'a FilePath,
        offset_ms: u64,
        folder: &'a FilePath,
    ) -> VoiceFuture<'a> {
        Box::pin(async move {
            let sound = folder.join("voice.wav");
            let recorded = std::fs::read_to_string(take).unwrap();
            std::fs::write(&sound, format!("{recorded} from {offset_ms}")).unwrap();
            Ok(Voice {
                sound,
                duration_ms: if recorded == "silence" { 0 } else { 150_000 },
            })
        })
    }

    fn narrate<'a>(
        &'a self,
        _file: &'a FilePath,
        spoken: &'a SpokenOver,
        folder: &'a FilePath,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let rendered = folder.join("rendered.mp4");
            let voice = std::fs::read_to_string(&spoken.voice).unwrap();
            let words: Vec<String> = spoken
                .words
                .iter()
                .map(|word| format!("{}@{}", word.text, word.from_ms))
                .collect();
            let told = format!("{voice}: {} for {}", words.join(" "), spoken.duration_ms);
            std::fs::write(&rendered, told).unwrap();
            Ok(rendered)
        })
    }

    fn story<'a>(&'a self, film: &'a Film, folder: &'a FilePath) -> FilmFuture<'a> {
        Box::pin(async move {
            let (plain, captioned) = (folder.join("plain.mp4"), folder.join("captioned.mp4"));
            let status = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=size=64x64:rate=10:duration=1")
                .arg(&plain)
                .status()
                .unwrap();
            assert!(status.success());
            let lines: Vec<&str> = film
                .scenes
                .iter()
                .map(|scene| scene.line.as_str())
                .collect();
            std::fs::write(&captioned, lines.join("|")).unwrap();
            Ok(Rendered { plain, captioned })
        })
    }

    fn preview<'a>(
        &'a self,
        _file: &'a FilePath,
        part: Stretch,
        folder: &'a FilePath,
    ) -> RenderFuture<'a> {
        Box::pin(async move {
            let small = folder.join("preview.mp4");
            std::fs::write(&small, format!("small {} to {}", part.from_ms, part.to_ms)).unwrap();
            Ok(small)
        })
    }
}

/// Reads every line in a minute, and names the language in the sound.
struct MinuteALine;

impl Speaker for MinuteALine {
    fn speak<'a>(
        &'a self,
        lines: &'a [String],
        language: &'a str,
        folder: &'a FilePath,
    ) -> SpokenFuture<'a> {
        Box::pin(async move {
            let sound = folder.join("guide.m4a");
            std::fs::write(&sound, format!("sound in {language}")).unwrap();
            let lines = (0..lines.len() as u64)
                .map(|minute| SpokenLine {
                    from_ms: minute * 60_000,
                    to_ms: minute * 60_000 + 59_000,
                })
                .collect();
            Ok(Spoken { sound, lines })
        })
    }
}

/// Takes stills that hold only when they are from, and none after an hour.
struct Timestamps;

impl StillTaker for Timestamps {
    fn take<'a>(&'a self, _file: &'a FilePath, at_ms: u64) -> StillFuture<'a> {
        Box::pin(async move {
            if at_ms > 3_600_000 {
                return Err("there is no picture".to_owned());
            }
            Ok(at_ms.to_string().into_bytes())
        })
    }
}

/// Hears the number of each minute at its start, in English, and nothing in
/// a language it does not know. Left to find out, it takes everything after
/// the first ten minutes for Welsh.
struct Counting;

impl Transcriber for Counting {
    fn transcribe<'a>(
        &'a self,
        _file: &'a FilePath,
        stretch: Stretch,
        language: &'a str,
        _brand: &'a str,
    ) -> HeardFuture<'a> {
        Box::pin(async move {
            let language = match language {
                "auto" if stretch.from_ms > 0 => "cy",
                "auto" | "en" => "en",
                _ => return Err("it does not know that language".to_owned()),
            };
            let words = (stretch.from_ms.div_ceil(60_000)..stretch.to_ms.div_ceil(60_000))
                .map(|minute| Word {
                    text: minute.to_string(),
                    from_ms: minute * 60_000,
                    to_ms: minute * 60_000 + 500,
                })
                .collect();
            Ok(Heard {
                words,
                language: language.to_owned(),
            })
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
        brand: "Aeriasong".to_owned(),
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
                        ..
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
                optional: false,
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
                optional: false,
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
async fn programs_are_found_and_missing_ones_are_named_without_saying_where() {
    // Cargo runs everywhere the tests do, but is no whisper.cpp.
    let cargo = env!("CARGO");
    let tools = InstalledTools {
        ffmpeg: "no-such-program-anywhere".into(),
        ffprobe: "no-such-program-anywhere".into(),
        whisper: cargo.into(),
        model: Some("no-such-model-anywhere.bin".into()),
        voice_model: None,
        sherpa: "no-such-program-anywhere".into(),
        guide_voice: Some(folder()),
    };

    let found = tools.check().await;

    assert_eq!(found[0].name, "ffmpeg");
    assert_eq!(found[0].version, None);
    assert_eq!(found[2].name, "whisper.cpp");
    assert_eq!(
        found[2].version.as_deref(),
        Some("runs, but does not say which version it is")
    );
    let models: Vec<_> = found[3..].iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(
        models,
        ["speech model", "voice model", "sherpa-onnx", "guide voice"]
    );
    assert!(
        found
            .iter()
            .map(|tool| tool.optional)
            .eq([false, false, false, false, false, true, true])
    );
    assert!(found[3..].iter().all(|tool| tool.version.is_none()));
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

#[tokio::test]
async fn the_language_is_settled_by_the_first_words() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "auto", 0);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    let languages: Vec<&str> = reports
        .iter()
        .filter_map(|report| match report {
            Report::Part {
                part: Part::Said { language, .. },
            } => language.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(languages, ["en", "en", "en"]);
}

#[tokio::test]
async fn a_failing_program_does_not_tell_the_server_where_the_video_is() {
    let folder = folder();
    let secret = folder.join("My secret folder").join("video.mp4");
    let missing = |program: &str| WhisperCli {
        ffmpeg: program.into(),
        whisper: "no-such-program-anywhere".into(),
        model: Some("model.bin".into()),
        voice_model: Some("voice.bin".into()),
        scratch: folder.clone(),
    };
    let stretch = Stretch {
        from_ms: 0,
        to_ms: 1_000,
    };

    for transcriber in [missing("ffmpeg"), missing("no-such-program-anywhere")] {
        let reason = transcriber
            .transcribe(&secret, stretch, "en", "Aeriasong")
            .await
            .unwrap_err();

        assert!(reason.contains("ffmpeg"), "{reason}");
        assert!(!reason.contains("secret"), "{reason}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The work to take stills of a video that is registered.
fn stills_at(worker: &Worker, moments: &[u64]) -> Work {
    let (_, work) = registered(worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("the work is to transcribe")
    };
    Work::Stills {
        source_id,
        content_hash,
        stills: moments
            .iter()
            .map(|at_ms| StillAt {
                cut_id: Uuid::new_v4(),
                at_ms: *at_ms,
            })
            .collect(),
    }
}

#[tokio::test]
async fn a_still_that_fails_keeps_no_other_from_being_sent() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let all = stills_at(&worker, &[1_000, 2_000]);
    let failing = stills_at(&worker, &[1_000, 4_000_000, 2_000]);

    for (work, sent, ended) in [
        (all, vec!["1000", "2000"], "StillsTaken"),
        (failing, vec!["1000", "2000"], "there is no picture"),
    ] {
        fake.lock().unwrap().work = Some(work);
        fake.lock().unwrap().reports.clear();
        worker.work_once().await.unwrap();

        let reports = fake.lock().unwrap().reports.clone();
        let pictures: Vec<String> = reports
            .iter()
            .filter_map(|report| match report {
                Report::Part {
                    part: Part::Still { still, jpeg_base64 },
                } => {
                    let picture = String::from_utf8(STANDARD.decode(jpeg_base64).unwrap()).unwrap();
                    assert_eq!(picture, still.at_ms.to_string());
                    Some(picture)
                }
                _ => None,
            })
            .collect();
        assert_eq!(pictures, sent);
        let last = format!("{:?}", reports.last().unwrap());
        assert!(last.contains(ended), "{last}");
    }
}

/// The work to render a short of a video that is registered.
fn render(worker: &Worker) -> Work {
    let (_, work) = registered(worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("the work is to transcribe")
    };
    Work::Render {
        source_id,
        content_hash,
        render_id: Uuid::new_v4(),
        short: Short {
            from_ms: 1_000,
            to_ms: 9_000,
            crop_at: None,
            words: Vec::new(),
        },
    }
}

#[tokio::test]
async fn a_short_is_uploaded_before_the_job_is_done_and_leaves_no_file() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let work = render(&worker);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    assert_eq!(fake.shorts, [b"1000 to 9000"]);
    let done = Report::Done {
        outcome: Outcome::Rendered,
    };
    assert_eq!(fake.reports, [done]);
    assert_eq!(std::fs::read_dir(&worker.scratch).unwrap().count(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_upload_that_fails_is_tried_again() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let work = render(&worker);
    fake.lock().unwrap().work = Some(work);
    fake.lock().unwrap().answers = VecDeque::from([StatusCode::INTERNAL_SERVER_ERROR]);

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    assert_eq!(fake.shorts, [b"1000 to 9000", b"1000 to 9000"]);
}

/// A video of 25 seconds, with sound or without.
fn clip_of_25_seconds(with_sound: bool) -> Vec<u8> {
    let folder = folder();
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("clip.mp4");
    let mut ffmpeg = std::process::Command::new("ffmpeg");
    ffmpeg
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=25:size=320x180:rate=5");
    if with_sound {
        ffmpeg.args(["-f", "lavfi", "-i", "sine=duration=25"]);
    }
    assert!(ffmpeg.arg(&file).status().unwrap().success());
    let clip = std::fs::read(&file).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    clip
}

#[tokio::test]
async fn a_clip_is_fetched_and_told_in_frames_and_words_also_without_sound() {
    for (with_sound, spoken) in [(true, vec!["0"]), (false, vec![])] {
        let (fake, worker) = start(Fake::default(), READY).await;
        fake.lock().unwrap().clip = clip_of_25_seconds(with_sound);
        fake.lock().unwrap().work = Some(Work::ReadClip {
            clip_id: Uuid::new_v4(),
            language: "auto".to_owned(),
            brand: "Aeriasong".to_owned(),
            from_ms: 0,
        });

        worker.work_once().await.unwrap();

        let reports = fake.lock().unwrap().reports.clone();
        let (mut frames, mut stretches, mut words) = (Vec::new(), Vec::new(), Vec::new());
        for report in &reports {
            match report {
                Report::Part {
                    part: Part::Frame { at_ms, .. },
                } => frames.push(*at_ms),
                Report::Part {
                    part:
                        Part::Said {
                            from_ms,
                            to_ms,
                            words: said,
                            ..
                        },
                } => {
                    stretches.push((*from_ms, to_ms.div_ceil(1000)));
                    words.extend(said.iter().map(|word| word.text.clone()));
                }
                _ => {}
            }
        }
        assert_eq!(frames, [0, 10_000, 20_000]);
        assert_eq!(stretches, [(0, 25)]);
        assert_eq!(words, spoken);
        let done = Report::Done {
            outcome: Outcome::ClipRead,
        };
        assert_eq!(reports.last(), Some(&done));
        assert_eq!(std::fs::read_dir(&worker.scratch).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn a_script_is_read_aloud_and_sent_with_what_was_heard_of_it() {
    let (fake, worker) = start(Fake::default(), READY).await;
    fake.lock().unwrap().work = Some(Work::Speak {
        narration_id: Uuid::new_v4(),
        language: "en".to_owned(),
        brand: "Aeriasong".to_owned(),
        lines: vec!["One.".to_owned(), "Two.".to_owned()],
    });

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    let [
        Report::Part {
            part:
                Part::Spoken {
                    sound_base64,
                    lines,
                    words,
                },
        },
        Report::Done { outcome },
    ] = reports.as_slice()
    else {
        panic!("{reports:?}");
    };
    assert_eq!(STANDARD.decode(sound_base64).unwrap(), b"sound in en");
    assert_eq!(lines.len(), 2);
    let heard: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(heard, ["0", "1"]);
    assert_eq!(*outcome, Outcome::Spoken);
    assert!(std::fs::read_dir(&worker.scratch).unwrap().next().is_none());
}

#[tokio::test]
async fn a_preview_is_made_of_its_part_and_uploaded() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("it is work to transcribe");
    };
    fake.lock().unwrap().work = Some(Work::Preview {
        source_id,
        content_hash,
        preview_id: Uuid::new_v4(),
        from_ms: 1_000,
        to_ms: 5_000,
    });

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    assert_eq!(fake.shorts, [b"small 1000 to 5000"]);
    assert_eq!(
        fake.reports,
        [Report::Done {
            outcome: Outcome::Rendered
        }]
    );
}

/// Work to lay a take over the first minute of a registered video.
fn narrate_work(worker: &Worker) -> Work {
    let (_, work) = registered(worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("it is work to transcribe");
    };
    Work::Narrate {
        source_id,
        content_hash,
        render_id: Uuid::new_v4(),
        take_id: Uuid::new_v4(),
        narrated: Narrated {
            from_ms: 0,
            to_ms: 60_000,
            framing: Framing::Wide,
            original_sound: false,
            offset_ms: 120,
            script: "Zero 1\nTwo".to_owned(),
            language: "en".to_owned(),
            brand: "Aeriasong".to_owned(),
        },
    }
}

#[tokio::test]
async fn a_take_is_laid_over_its_part_and_lasts_until_the_last_word() {
    let fake = Fake {
        clip: b"the take".to_vec(),
        ..Fake::default()
    };
    let (fake, worker) = start(fake, READY).await;
    let work = narrate_work(&worker);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    let told = String::from_utf8(fake.shorts[0].clone()).unwrap();
    // Heard are "0", "1" and "2", a minute apart.
    assert_eq!(
        told,
        "the take from 120: Zero@0 1@60000 Two@120000 for 121200"
    );
    assert_eq!(
        fake.reports,
        [Report::Done {
            outcome: Outcome::Rendered
        }]
    );
}

#[tokio::test]
async fn a_take_nobody_is_heard_in_makes_no_video() {
    let fake = Fake {
        clip: b"silence".to_vec(),
        ..Fake::default()
    };
    let (fake, worker) = start(fake, READY).await;
    let work = narrate_work(&worker);
    fake.lock().unwrap().work = Some(work);

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    assert_eq!(fake.shorts, [] as [Vec<u8>; 0]);
    assert!(
        matches!(&fake.reports[..], [Report::Failed { reason }] if reason.starts_with("Nobody")),
        "{:?}",
        fake.reports
    );
}

#[tokio::test]
async fn a_video_is_looked_at_every_so_often_from_where_it_was_left() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("it is work to transcribe");
    };
    fake.lock().unwrap().work = Some(Work::Look {
        source_id,
        content_hash,
        duration_ms: 10_500,
        every_ms: 4_000,
        from_ms: 4_000,
    });

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    let frames: Vec<u64> = reports
        .iter()
        .filter_map(|report| match report {
            Report::Part {
                part: Part::Frame { at_ms, .. },
            } => Some(*at_ms),
            _ => None,
        })
        .collect();
    assert_eq!(frames, [4_000, 8_000]);
    assert_eq!(
        reports.last(),
        Some(&Report::Done {
            outcome: Outcome::Looked
        })
    );
}

#[tokio::test]
async fn looking_ends_well_where_the_picture_ends_before_the_sound() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("it is work to transcribe");
    };
    // The fake gives no picture after an hour.
    fake.lock().unwrap().work = Some(Work::Look {
        source_id,
        content_hash,
        duration_ms: 3_610_000,
        every_ms: 4_000,
        from_ms: 3_604_000,
    });

    worker.work_once().await.unwrap();

    let reports = fake.lock().unwrap().reports.clone();
    assert_eq!(
        reports,
        [Report::Done {
            outcome: Outcome::Looked
        }]
    );
}

#[tokio::test]
async fn a_story_is_uploaded_and_stays_without_captions_as_a_video_of_its_own() {
    let (fake, worker) = start(Fake::default(), READY).await;
    let (_, work) = registered(&worker, "en", 0);
    let Work::Transcribe {
        source_id,
        content_hash,
        ..
    } = work
    else {
        unreachable!("it is work to transcribe");
    };
    let piece = |shows, line: &str| StoryPiece {
        shows,
        shown_ms: 2_000,
        line: line.to_owned(),
    };
    let footage = Shows::Footage {
        source_id,
        content_hash,
        has_sound: true,
        from_ms: 0,
        to_ms: 2_000,
        speed: 1,
    };
    let graphic = Graphic::Title {
        title: "Two days".to_owned(),
        subtitle: String::new(),
    };
    let old = worker.films.join("old/Story.mp4");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "a film that was replaced").unwrap();
    let list = worker.library.open().unwrap();
    list.remember(Uuid::new_v4(), old.to_str().unwrap())
        .unwrap();
    fake.lock().unwrap().work = Some(Work::RenderStory {
        render_id: Uuid::new_v4(),
        title: "Too strong? A/B".to_owned(),
        brand: "Aeriasong".to_owned(),
        story: Storyline {
            wide: true,
            pieces: vec![
                piece(footage, "Look."),
                piece(Shows::Graphic { graphic }, "Later"),
            ],
        },
    });

    worker.work_once().await.unwrap();

    let fake = fake.lock().unwrap();
    assert_eq!(fake.shorts, [b"Look.|Later"]);
    assert_eq!(
        fake.reports,
        [Report::Done {
            outcome: Outcome::StoryRendered { source_id: FILM }
        }]
    );
    assert_eq!(fake.registered[0].name, "Story Too strong_ A_B");
    assert_eq!(fake.registered[0].brand, "Aeriasong");
    let kept = worker.library.find(FILM).unwrap().unwrap();
    assert!(kept.starts_with(&worker.films) && kept.is_file());
    assert!(!old.exists());
    // Only films of its own are deleted.
    assert!(worker.library.find(source_id).unwrap().unwrap().is_file());
}
