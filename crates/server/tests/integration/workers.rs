//! Video workers: added with a token of their own, they claim the
//! organisation's jobs one at a time and report on them.

use std::future::Future;
use std::pin::Pin;

use crate::support::{Member, Response, scratch_dir};
use axum::http::StatusCode;
use campaigen_worker::Worker;
use campaigen_worker::library::Library;
use campaigen_worker::server::Server;
use campaigen_worker::shorts::FfmpegRenderer;
use campaigen_worker::speak::SherpaSpeaker;
use campaigen_worker::stills::FfmpegStills;
use campaigen_worker::tools::Tools;
use campaigen_worker::transcribe::WhisperCli;
use campaigen_worker_api::{CLAIM_PATH, Tool, report_path};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";

/// A studio with one worker, which is asked to check its machine.
struct Studio {
    member: Member,
    parabel: String,
    worker: String,
    token: String,
}

impl Studio {
    async fn new(db: &PgPool) -> Self {
        let member = Member::of(db, &[PARABEL]).await;
        let parabel = member.organisation(PARABEL).await;
        let mut studio = Self {
            member,
            parabel,
            worker: String::new(),
            token: String::new(),
        };
        let added = studio.add("Editing machine").await;
        added["token"]
            .as_str()
            .unwrap()
            .clone_into(&mut studio.token);
        added["workers"][0]["id"]
            .as_str()
            .unwrap()
            .clone_into(&mut studio.worker);
        studio
    }

    async fn add(&self, name: &str) -> Value {
        let added = self
            .member
            .call(
                "POST",
                &format!("{}/workers", self.parabel),
                Some(json!({ "name": name })),
            )
            .await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
        added.body
    }

    async fn workers(&self) -> Value {
        self.member
            .call("GET", &format!("{}/workers", self.parabel), None)
            .await
            .body
    }

    async fn as_worker(&self, token: &str, path: &str, body: Option<Value>) -> Response {
        self.member.call_with_token(token, path, body).await
    }

    async fn claim(&self, token: &str) -> Response {
        self.as_worker(token, CLAIM_PATH, None).await
    }

    /// Claims the job there is and returns the claim's id.
    async fn claimed(&self, token: &str) -> Uuid {
        let claimed = self.claim(token).await;
        assert_eq!(claimed.status, StatusCode::OK, "{}", claimed.body);
        claimed.body["claim_id"].as_str().unwrap().parse().unwrap()
    }

    async fn report(&self, token: &str, claim: Uuid, report: Value) -> StatusCode {
        self.as_worker(token, &report_path(claim), Some(report))
            .await
            .status
    }
}

/// Makes the claimed job's worker silent for longer than it may be.
async fn fall_silent(db: &PgPool) {
    sqlx::query(
        "update worker_jobs set heard_at = now() - interval '1 hour' where status = 'claimed'",
    )
    .execute(db)
    .await
    .unwrap();
}

/// Lets any of the organisation's workers do the jobs there are.
async fn for_any_worker(db: &PgPool) {
    sqlx::query("update worker_jobs set for_worker_id = null")
        .execute(db)
        .await
        .unwrap();
}

#[sqlx::test]
async fn a_worker_signs_in_with_a_token_the_server_keeps_only_the_hash_of(db: PgPool) {
    let studio = Studio::new(&db).await;

    let accepted = studio.claim(&studio.token).await;
    let unknown = studio.claim("not-a-token").await;
    let session_only = studio.member.call("POST", CLAIM_PATH, None).await;

    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(session_only.status, StatusCode::UNAUTHORIZED);
    let listed = studio.workers().await;
    assert_eq!(listed[0]["name"], "Editing machine");
    assert!(listed[0]["last_seen_at"].is_string());
    assert!(!listed.to_string().contains(&studio.token));
    let kept: Vec<u8> = sqlx::query_scalar("select token_hash from workers")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(kept, studio.token.as_bytes());
}

#[sqlx::test]
async fn a_worker_is_asked_to_check_its_machine_and_its_answer_is_shown(db: PgPool) {
    let studio = Studio::new(&db).await;
    let before = studio.workers().await[0]["check"].clone();

    let claim = studio.claimed(&studio.token).await;
    let working = studio
        .report(&studio.token, claim, json!({ "kind": "working" }))
        .await;
    let tools = json!([
        { "name": "ffmpeg", "version": "ffmpeg version 7.1", "optional": false },
        { "name": "whisper.cpp", "version": null, "optional": false }
    ]);
    let outcome = json!({ "kind": "tools", "tools": tools });
    let done = json!({ "kind": "done", "outcome": outcome });
    let ended = studio.report(&studio.token, claim, done.clone()).await;
    let twice = studio.report(&studio.token, claim, done).await;
    let nothing_left = studio.claim(&studio.token).await;

    assert_eq!(before, json!({ "status": "waiting" }));
    assert_eq!(
        (working, ended),
        (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT)
    );
    assert_eq!(twice, StatusCode::CONFLICT);
    assert_eq!(nothing_left.status, StatusCode::NO_CONTENT);
    assert_eq!(
        studio.workers().await[0]["check"],
        json!({ "status": "done", "tools": tools })
    );
}

#[sqlx::test]
async fn a_check_is_asked_for_again_once_the_last_one_has_ended(db: PgPool) {
    let studio = Studio::new(&db).await;
    let check = format!("{}/workers/{}/check", studio.parabel, studio.worker);
    studio.member.call("POST", &check, None).await;
    let claim = studio.claimed(&studio.token).await;
    let failed = json!({ "kind": "failed", "reason": "no disk" });
    studio.report(&studio.token, claim, failed).await;
    let after_failure = studio.workers().await[0]["check"].clone();
    let only_one = studio.claim(&studio.token).await;

    studio.member.call("POST", &check, None).await;

    assert_eq!(
        after_failure,
        json!({ "status": "failed", "reason": "no disk" })
    );
    assert_eq!(only_one.status, StatusCode::NO_CONTENT);
    assert_eq!(
        studio.workers().await[0]["check"],
        json!({ "status": "waiting" })
    );
}

#[sqlx::test]
async fn a_job_of_a_silent_worker_goes_to_another_whose_claim_alone_counts(db: PgPool) {
    let studio = Studio::new(&db).await;
    for_any_worker(&db).await;
    let other = studio.add("Laptop").await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    sqlx::query("delete from worker_jobs where for_worker_id is not null")
        .execute(&db)
        .await
        .unwrap();
    let first = studio.claimed(&studio.token).await;

    let while_heard = studio.claim(&other).await;
    fall_silent(&db).await;
    let second = studio.claimed(&other).await;
    let working = json!({ "kind": "working" });
    let late = studio.report(&studio.token, first, working.clone()).await;
    let not_its_own = studio.report(&studio.token, second, working.clone()).await;
    let holder = studio.report(&other, second, working).await;

    assert_eq!(while_heard.status, StatusCode::NO_CONTENT);
    assert_ne!(first, second);
    assert_eq!(
        (late, not_its_own),
        (StatusCode::CONFLICT, StatusCode::CONFLICT)
    );
    assert_eq!(holder, StatusCode::NO_CONTENT);
}

#[sqlx::test]
async fn a_job_whose_workers_keep_falling_silent_fails_after_three_claims(db: PgPool) {
    let studio = Studio::new(&db).await;

    for _ in 0..3 {
        studio.claimed(&studio.token).await;
        let by_another_copy = studio.claim(&studio.token).await;
        assert_eq!(by_another_copy.status, StatusCode::NO_CONTENT);
        fall_silent(&db).await;
    }
    let fourth = studio.claim(&studio.token).await;

    assert_eq!(fourth.status, StatusCode::NO_CONTENT);
    assert_eq!(studio.workers().await[0]["check"]["status"], "failed");
}

#[sqlx::test]
async fn a_removed_worker_is_refused_and_leaves_its_job_to_the_others(db: PgPool) {
    let studio = Studio::new(&db).await;
    for_any_worker(&db).await;
    let claim = studio.claimed(&studio.token).await;

    let path = format!("{}/workers/{}", studio.parabel, studio.worker);
    let removed = studio.member.call("DELETE", &path, None).await;
    let refused = studio
        .report(&studio.token, claim, json!({ "kind": "working" }))
        .await;
    let other = studio.add("Laptop").await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let taken_over = studio.claim(&other).await;

    assert_eq!(removed.body, json!([]));
    assert_eq!(refused, StatusCode::UNAUTHORIZED);
    assert_eq!(taken_over.status, StatusCode::OK);
}

#[sqlx::test]
async fn a_worker_does_only_its_own_organisations_jobs(db: PgPool) {
    let studio = Studio::new(&db).await;
    for_any_worker(&db).await;
    let stranger = Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;
    let added = stranger
        .call(
            "POST",
            &format!("{norclin}/workers"),
            Some(json!({ "name": "Theirs" })),
        )
        .await;
    let theirs = added.body["token"].as_str().unwrap();
    let own = studio.claimed(theirs).await;
    studio
        .report(theirs, own, json!({ "kind": "failed", "reason": "" }))
        .await;

    let nothing_more = studio.claim(theirs).await;
    let path = format!("{norclin}/workers/{}", studio.worker);
    let not_theirs = stranger.call("DELETE", &path, None).await;

    assert_eq!(nothing_more.status, StatusCode::NO_CONTENT);
    assert_eq!(not_theirs.status, StatusCode::NOT_FOUND);
}

struct OneTool;

impl Tools for OneTool {
    fn check(&self) -> Pin<Box<dyn Future<Output = Vec<Tool>> + Send + '_>> {
        Box::pin(async {
            vec![Tool {
                name: "ffmpeg".to_owned(),
                version: Some("ffmpeg version 7.1".to_owned()),
                optional: false,
            }]
        })
    }
}

#[sqlx::test]
async fn the_worker_program_does_the_servers_job(db: PgPool) {
    let studio = Studio::new(&db).await;
    let address = studio.member.serve().await;
    let folder = scratch_dir();
    let worker = Worker {
        server: Server::new(
            reqwest::Client::new(),
            address.parse().unwrap(),
            studio.token.clone(),
        )
        .unwrap(),
        library: Library::new(&folder),
        tools: Box::new(OneTool),
        stills: Box::new(FfmpegStills {
            ffmpeg: "ffmpeg".into(),
        }),
        transcriber: Box::new(WhisperCli {
            ffmpeg: "ffmpeg".into(),
            whisper: "whisper-cli".into(),
            model: None,
            voice_model: None,
            scratch: folder.clone(),
        }),
        speaker: Box::new(SherpaSpeaker {
            ffmpeg: "ffmpeg".into(),
            sherpa: "sherpa-onnx-offline-tts".into(),
            voice: None,
        }),
        renderer: Box::new(FfmpegRenderer {
            ffmpeg: "ffmpeg".into(),
        }),
        ffprobe: "ffprobe".into(),
        films: folder.join("stories"),
        scratch: folder,
    };

    let had_job = worker.work_once().await.unwrap();
    let nothing_left = worker.work_once().await.unwrap();

    assert!(had_job);
    assert!(!nothing_left);
    assert_eq!(
        studio.workers().await[0]["check"]["tools"][0]["version"],
        "ffmpeg version 7.1"
    );
}
