//! Clipped evidence: confirming a deliverable as delivered by its streams
//! leaves a clip of each stretch that counted waiting, and clipping rounds
//! keep them from the past broadcast in the object store.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::support::deal::{Deal, archive_of_b1, yara_now};
use crate::support::directory::FakeDirectory;
use crate::support::{Providers, scratch_dir};
use axum::http::StatusCode;
use campaigen_server::clips::ytdlp::YtDlp;
use campaigen_server::clips::{
    ClipError, ClipFuture, ClipRound, MAX_CLIP_ATTEMPTS, VodClipper, clip_round,
};
use campaigen_server::discovery::sampling::sample_round;
use campaigen_server::storage::local::LocalDirectory;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Writes what it was asked into the clip, or fails while `failing`.
#[derive(Default)]
pub struct FakeClipper {
    asks: Mutex<Vec<(String, u32, u32)>>,
    failing: Mutex<bool>,
}

impl VodClipper for FakeClipper {
    fn clip<'a>(
        &'a self,
        vod_url: &'a str,
        from_seconds: u32,
        to_seconds: u32,
        into: &'a Path,
    ) -> ClipFuture<'a> {
        Box::pin(async move {
            self.asks
                .lock()
                .unwrap()
                .push((vod_url.to_owned(), from_seconds, to_seconds));
            if *self.failing.lock().unwrap() {
                return Err(ClipError("the broadcast could not be read".to_owned()));
            }
            std::fs::write(
                into,
                format!("clip of {vod_url} {from_seconds}-{to_seconds}"),
            )
            .unwrap();
            Ok(())
        })
    }
}

/// A contract with Yara whose deliverable of 120 minutes was confirmed as
/// delivered by stream `b1`, live for an hour.
pub struct Confirmed {
    pub deal: Deal,
    pub twitch: FakeDirectory,
    pub store_dir: PathBuf,
    pub contract: String,
    pub deliverable: String,
}

impl Confirmed {
    /// With the past broadcast of `b1` found while it is live when
    /// `with_archive`.
    pub async fn new(db: &PgPool, with_archive: bool) -> Self {
        let store_dir = scratch_dir();
        let deal = Deal::with_providers(
            db,
            &["1"],
            Providers {
                has_language_model: true,
                store: Arc::new(LocalDirectory::new(store_dir.clone())),
                ..Providers::default()
            },
        )
        .await;
        let (contract, deliverable) = deal
            .contract_due("signed", "pending", json!({ "kind": "unscheduled" }))
            .await;
        let twitch = FakeDirectory::default();
        if with_archive {
            twitch.archives.lock().unwrap().push(archive_of_b1());
        }
        twitch.set_live(vec![yara_now("1")]);
        for _ in 0..8 {
            sample_round(db, &twitch).await.unwrap();
        }
        deal.call(
            "POST",
            &format!("/deliverables/{deliverable}/confirm"),
            None,
        )
        .await;
        Self {
            deal,
            twitch,
            store_dir,
            contract,
            deliverable,
        }
    }

    pub async fn clips(&self) -> Vec<Value> {
        self.deal
            .call("GET", &format!("/contracts/{}/clips", self.contract), None)
            .await
            .as_array()
            .unwrap()
            .clone()
    }

    pub async fn clip_round(&self, db: &PgPool, clipper: &FakeClipper) -> ClipRound {
        clip_round(
            db,
            clipper,
            &LocalDirectory::new(self.store_dir.clone()),
            &scratch_dir(),
        )
        .await
        .unwrap()
    }
}

#[sqlx::test]
async fn confirming_a_deliverable_delivered_by_its_streams_leaves_a_clip_of_each_stretch_waiting(
    db: PgPool,
) {
    let confirmed = Confirmed::new(&db, true).await;

    let clips = confirmed.clips().await;

    assert_eq!(clips.len(), 1, "{clips:?}");
    let clip = &clips[0];
    assert_eq!(clip["deliverable_id"], confirmed.deliverable.as_str());
    assert_eq!(clip["stream_id"], "b1");
    assert_eq!(
        clip["state"],
        json!({ "status": "waiting", "last_failure": null })
    );
    // An hour into the stream, eight rounds in quick succession count from
    // a sampling period before the first of them.
    let from = clip["from_seconds"].as_u64().unwrap();
    let to = clip["to_seconds"].as_u64().unwrap();
    assert!((2700..2800).contains(&from), "{clip}");
    assert!((3600..3700).contains(&to), "{clip}");
}

#[sqlx::test]
async fn a_waiting_clip_is_clipped_from_the_past_broadcast_and_served_to_members(db: PgPool) {
    let confirmed = Confirmed::new(&db, true).await;
    let clipper = FakeClipper::default();

    let round = confirmed.clip_round(&db, &clipper).await;
    let again = confirmed.clip_round(&db, &clipper).await;

    assert_eq!(round.kept, 1, "{round:?}");
    assert_eq!(again, ClipRound::default());
    let asks = clipper.asks.lock().unwrap().clone();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].0, "https://www.twitch.tv/videos/77");
    let clip = &confirmed.clips().await[0];
    let expected = format!(
        "clip of https://www.twitch.tv/videos/77 {}-{}",
        clip["from_seconds"], clip["to_seconds"]
    );
    assert_eq!(
        clip["state"],
        json!({ "status": "kept", "size_bytes": expected.len() })
    );
    let video = confirmed
        .deal
        .studio
        .member
        .call(
            "GET",
            &format!(
                "{}/clips/{}",
                confirmed.deal.studio.organisation,
                clip["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(video.status, StatusCode::OK);
    assert_eq!(video.body, Value::String(expected));
}

#[sqlx::test]
async fn another_organisations_clip_is_not_found(db: PgPool) {
    let confirmed = Confirmed::new(&db, true).await;
    confirmed.clip_round(&db, &FakeClipper::default()).await;
    let clip = confirmed.clips().await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let stranger = crate::support::Member::of(&db, &["Other Studio"]).await;
    let other = stranger.organisation("Other Studio").await;

    let video = stranger
        .call("GET", &format!("{other}/clips/{clip}"), None)
        .await;
    let clips = stranger
        .call(
            "GET",
            &format!("{other}/contracts/{}/clips", confirmed.contract),
            None,
        )
        .await;

    assert_eq!(video.status, StatusCode::NOT_FOUND);
    assert_eq!(clips.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_clip_that_keeps_failing_waits_with_why_and_is_lost_after_its_last_attempt(db: PgPool) {
    let confirmed = Confirmed::new(&db, true).await;
    let clipper = FakeClipper::default();
    *clipper.failing.lock().unwrap() = true;

    confirmed.clip_round(&db, &clipper).await;
    let waiting = confirmed.clips().await[0]["state"].clone();
    for _ in 1..MAX_CLIP_ATTEMPTS {
        confirmed.clip_round(&db, &clipper).await;
    }
    let after = confirmed.clip_round(&db, &clipper).await;

    let why = "Clipping failed: the broadcast could not be read";
    assert_eq!(waiting, json!({ "status": "waiting", "last_failure": why }));
    assert_eq!(after, ClipRound::default());
    assert_eq!(
        clipper.asks.lock().unwrap().len(),
        usize::try_from(MAX_CLIP_ATTEMPTS).unwrap()
    );
    assert_eq!(
        confirmed.clips().await[0]["state"],
        json!({ "status": "lost", "reason": why })
    );
}

#[sqlx::test]
async fn a_stream_its_channel_kept_no_past_broadcast_of_loses_its_clip_unasked(db: PgPool) {
    let confirmed = Confirmed::new(&db, false).await;
    confirmed.twitch.set_live(Vec::new());
    sample_round(&db, &confirmed.twitch).await.unwrap();
    let clipper = FakeClipper::default();

    let round = confirmed.clip_round(&db, &clipper).await;

    assert_eq!(round.without_broadcast, 1, "{round:?}");
    assert!(clipper.asks.lock().unwrap().is_empty());
    assert_eq!(
        confirmed.clips().await[0]["state"],
        json!({ "status": "lost", "reason": "Twitch kept no past broadcast of the stream." })
    );
}

#[sqlx::test]
async fn a_clip_waits_while_the_past_broadcast_is_not_found_yet(db: PgPool) {
    let confirmed = Confirmed::new(&db, false).await;

    let round = confirmed.clip_round(&db, &FakeClipper::default()).await;

    assert_eq!(round, ClipRound::default());
    assert_eq!(confirmed.clips().await[0]["state"]["status"], "waiting");
}

#[sqlx::test]
async fn confirming_again_after_setting_it_back_to_pending_replaces_its_clips(db: PgPool) {
    let confirmed = Confirmed::new(&db, true).await;
    let clipper = FakeClipper::default();
    confirmed.clip_round(&db, &clipper).await;
    let first = confirmed.clips().await[0]["id"].clone();
    confirmed
        .deal
        .call(
            "PUT",
            &format!("/deliverables/{}", confirmed.deliverable),
            Some(json!({
                "description": "Two hours of Aeriasong",
                "kind": "stream",
                "duration_minutes": 120,
                "due": { "kind": "unscheduled" },
                "status": "pending",
                "evidence": ""
            })),
        )
        .await;

    confirmed
        .deal
        .call(
            "POST",
            &format!("/deliverables/{}/confirm", confirmed.deliverable),
            None,
        )
        .await;
    let round = confirmed.clip_round(&db, &clipper).await;

    assert_eq!((round.deleted, round.kept), (1, 1), "{round:?}");
    let clips = confirmed.clips().await;
    assert_eq!(clips.len(), 1, "{clips:?}");
    assert_ne!(clips[0]["id"], first);
}

#[sqlx::test]
async fn deleting_a_deliverable_deletes_its_clips_and_their_videos(db: PgPool) {
    let confirmed = Confirmed::new(&db, true).await;
    let clipper = FakeClipper::default();
    confirmed.clip_round(&db, &clipper).await;
    let clip = confirmed.clips().await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let video = confirmed.store_dir.join(format!("clips/{clip}.mp4"));
    assert!(video.exists());

    confirmed
        .deal
        .call(
            "DELETE",
            &format!("/deliverables/{}", confirmed.deliverable),
            None,
        )
        .await;
    let round = confirmed.clip_round(&db, &clipper).await;

    assert_eq!(round.deleted, 1, "{round:?}");
    assert!(!video.exists());
    let left: i64 = sqlx::query_scalar("select count(*) from evidence_clips")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// A stand-in for yt-dlp that writes its arguments into the file after
/// `--output`, or says `failure` on stderr and exits with 1 when given.
fn fake_yt_dlp(failure: Option<&str>) -> PathBuf {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("yt-dlp");
    let body = match failure {
        Some(said) => format!("echo '{said}' >&2\nexit 1\n"),
        None => "out=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = '--output' ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nprintf '%s\\n' \"$@\" > \"$out\"\n".to_owned(),
    };
    std::fs::write(&program, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

#[tokio::test]
async fn yt_dlp_is_asked_for_only_the_stretch_into_the_clips_file() {
    let into = scratch_dir();
    std::fs::create_dir_all(&into).unwrap();
    let into = into.join("clip.mp4");

    YtDlp::new(fake_yt_dlp(None), Duration::from_secs(60))
        .clip("https://www.twitch.tv/videos/77", 2700, 3600, &into)
        .await
        .unwrap();

    let args: Vec<String> = std::fs::read_to_string(&into)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let after = |flag: &str| {
        let at = args.iter().position(|arg| arg == flag).unwrap();
        args[at + 1].clone()
    };
    assert_eq!(after("--download-sections"), "*2700-3600");
    assert_eq!(after("--output"), into.to_str().unwrap());
    assert_eq!(after("--"), "https://www.twitch.tv/videos/77");
}

#[tokio::test]
async fn what_yt_dlp_says_when_it_fails_is_why_clipping_failed() {
    let into = scratch_dir().join("clip.mp4");

    let failure = YtDlp::new(
        fake_yt_dlp(Some("ERROR: Video unavailable")),
        Duration::from_secs(60),
    )
    .clip("https://www.twitch.tv/videos/77", 0, 60, &into)
    .await
    .unwrap_err();

    assert_eq!(
        failure.to_string(),
        "yt-dlp exit status: 1: ERROR: Video unavailable"
    );
}

#[tokio::test]
async fn a_clip_that_takes_too_long_stops_yt_dlp_and_what_it_started() {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("yt-dlp");
    let started = dir.join("started");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nsleep 300 &\necho $! > '{}'\nwait\n",
            started.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    let failure = YtDlp::new(program, Duration::from_secs(2))
        .clip(
            "https://www.twitch.tv/videos/77",
            0,
            60,
            &dir.join("clip.mp4"),
        )
        .await
        .unwrap_err();

    assert!(
        failure.to_string().starts_with("yt-dlp took longer than"),
        "{failure}"
    );
    let child = std::fs::read_to_string(&started).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Once killed it is gone, or a zombie until it is reaped.
    let state = std::fs::read_to_string(format!("/proc/{}/stat", child.trim()))
        .map(|stat| stat.rsplit(") ").next().unwrap().chars().next().unwrap());
    assert!(
        state.is_err() || state.as_ref().is_ok_and(|state| *state == 'Z'),
        "the download yt-dlp started still runs: {state:?}"
    );
}
