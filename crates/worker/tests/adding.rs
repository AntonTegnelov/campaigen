//! Registering videos, with real files that ffmpeg makes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use campaigen_worker::films::{Film, Scene, Shown};
use campaigen_worker::library::Library;
use campaigen_worker::media::{self, MediaError};
use campaigen_worker::server::{Server, ServerError};
use campaigen_worker::shorts::{FfmpegRenderer, Renderer, SpokenOver};
use campaigen_worker::stills::{FfmpegStills, StillTaker};
use campaigen_worker::transcribe::Stretch;
use campaigen_worker::{AddError, add};
use campaigen_worker_api::graphics::Graphic;
use campaigen_worker_api::{
    FrameRate, Framing, NewSource, RegisteredSource, Rejection, SOURCES_PATH, Short, Word,
};
use uuid::Uuid;

/// The videos registered, by content; one about "Unknown" is refused.
type Registered = Arc<Mutex<Vec<(Uuid, NewSource)>>>;

async fn register(State(registered): State<Registered>, Json(source): Json<NewSource>) -> Response {
    if source.brand == "Unknown" {
        let error = "no brand is named that".to_owned();
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(Rejection { error })).into_response();
    }
    let mut registered = registered.lock().unwrap();
    let known = registered
        .iter()
        .find(|(_, other)| other.content_hash == source.content_hash)
        .map(|(id, _)| *id);
    let id = known.unwrap_or_else(Uuid::new_v4);
    registered.push((id, source));
    Json(RegisteredSource { id }).into_response()
}

struct Computer {
    folder: PathBuf,
    library: Library,
    server: Server,
    registered: Registered,
}

impl Computer {
    async fn new() -> Self {
        let registered = Registered::default();
        let router = Router::new()
            .route(SOURCES_PATH, post(register))
            .with_state(Arc::clone(&registered));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let folder = std::env::temp_dir().join(format!("campaigen-worker-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        Self {
            library: Library::new(&folder.join("own")),
            folder,
            server: Server::new(
                reqwest::Client::new(),
                base.parse().unwrap(),
                "token".to_owned(),
            )
            .unwrap(),
            registered,
        }
    }

    async fn add(&self, file: &Path, brand: &str) -> Result<Uuid, AddError> {
        add(
            &self.server,
            &self.library,
            Path::new("ffprobe"),
            file,
            brand,
        )
        .await
    }

    /// Two seconds of moving picture with a tone, in a file named `name`.
    fn video(&self, name: &str, pitch: u32) -> PathBuf {
        let file = self.folder.join(name);
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x180:rate=25",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={pitch}:duration=2"),
            "-shortest",
            file.to_str().unwrap(),
        ]);
        file
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.folder).unwrap();
    }
}

fn ffmpeg(arguments: &[&str]) {
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(arguments)
        .status()
        .expect("the tests need ffmpeg on the path");
    assert!(made.success());
}

#[tokio::test]
async fn a_video_is_registered_by_what_it_is_and_its_place_stays_here() {
    let computer = Computer::new().await;
    let file = computer.video("The whole development.mp4", 440);

    let id = computer.add(&file, "Aeriasong").await.unwrap();

    let (_, source) = computer.registered.lock().unwrap()[0].clone();
    assert_eq!(source.name, "The whole development");
    assert_eq!(source.brand, "Aeriasong");
    assert_eq!((source.width, source.height), (320, 180));
    assert_eq!(
        source.frame_rate,
        FrameRate {
            numerator: 25,
            denominator: 1
        }
    );
    assert!((1_950..=2_100).contains(&source.duration_ms), "{source:?}");
    assert!(source.has_sound);
    let folder = computer.folder.to_str().unwrap();
    assert!(!format!("{source:?}").contains(folder));
    assert_eq!(computer.library.find(id).unwrap(), Some(file));
}

#[tokio::test]
async fn a_moved_video_is_found_again_and_another_one_is_told_apart() {
    let computer = Computer::new().await;
    let file = computer.video("before.mp4", 440);
    let first = computer.add(&file, "Aeriasong").await.unwrap();
    let moved = computer.folder.join("after.mp4");
    std::fs::rename(&file, &moved).unwrap();
    let other = computer.video("before.mp4", 880);

    let again = computer.add(&moved, "Aeriasong").await.unwrap();
    let another = computer.add(&other, "Aeriasong").await.unwrap();

    assert_eq!(again, first);
    assert_ne!(another, first);
    assert_eq!(computer.library.find(first).unwrap(), Some(moved));
    assert_eq!(computer.library.find(another).unwrap(), Some(other));
}

#[tokio::test]
async fn what_is_no_video_or_not_there_is_not_registered() {
    let computer = Computer::new().await;
    let text = computer.folder.join("notes.mp4");
    std::fs::write(&text, "not a video").unwrap();
    let sound = computer.folder.join("song.wav");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=duration=1",
        sound.to_str().unwrap(),
    ]);

    let missing = computer.add(&computer.folder.join("gone.mp4"), "A").await;
    let text = computer.add(&text, "A").await;
    let sound = computer.add(&sound, "A").await;

    for refused in [missing, text] {
        assert!(
            matches!(refused, Err(AddError::Media(MediaError::NotRead(_)))),
            "{refused:?}"
        );
    }
    assert!(
        matches!(sound, Err(AddError::Media(MediaError::NotAVideo(_)))),
        "{sound:?}"
    );
    assert_eq!(computer.registered.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_video_the_server_refuses_says_why_and_is_not_remembered() {
    let computer = Computer::new().await;
    let file = computer.video("video.mp4", 440);

    let refused = computer.add(&file, "Unknown").await.unwrap_err();

    assert!(
        matches!(&refused, AddError::Server(ServerError::Rejected(why)) if why == "no brand is named that"),
        "{refused:?}"
    );
    assert!(!computer.folder.join("own").join("videos.json").exists());
}

#[tokio::test]
async fn a_video_whose_place_cannot_be_kept_is_not_registered() {
    let computer = Computer::new().await;
    let file = computer.video("video.mp4", 440);
    let own = computer.folder.join("own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("videos.json"), "damaged").unwrap();

    let refused = computer.add(&file, "Aeriasong").await;

    assert!(matches!(refused, Err(AddError::Library(_))), "{refused:?}");
    assert_eq!(computer.registered.lock().unwrap().len(), 0);
}

#[test]
fn videos_added_at_the_same_time_are_all_remembered() {
    let folder = std::env::temp_dir().join(format!("campaigen-worker-{}", Uuid::new_v4()));
    let ids: Vec<Uuid> = (0..20).map(|_| Uuid::new_v4()).collect();

    std::thread::scope(|scope| {
        for id in &ids {
            scope.spawn(|| {
                let library = Library::new(&folder);
                library.open().unwrap().remember(*id, "video.mp4").unwrap();
            });
        }
    });

    let library = Library::new(&folder);
    for id in ids {
        assert!(library.find(id).unwrap().is_some());
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The width and height a JPEG says it has.
fn size_of(jpeg: &[u8], folder: &Path) -> String {
    let file = folder.join("still.jpg");
    std::fs::write(&file, jpeg).unwrap();
    let probed = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=width,height"])
        .args(["-of", "csv=p=0"])
        .arg(&file)
        .output()
        .unwrap();
    String::from_utf8(probed.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn a_still_is_a_small_jpeg_as_the_video_is_shown() {
    let computer = Computer::new().await;
    let small = computer.video("small.mp4", 440);
    // Stored 1440 wide, and shown 1920 wide.
    let wide = computer.folder.join("wide.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=2:size=1440x1080:rate=5",
        "-vf",
        "setsar=4/3",
        wide.to_str().unwrap(),
    ]);
    let stills = FfmpegStills {
        ffmpeg: "ffmpeg".into(),
    };

    let of_small = stills.take(&small, 1_000).await.unwrap();
    let of_wide = stills.take(&wide, 1_000).await.unwrap();
    let past_the_end = stills.take(&small, 60_000).await;

    assert!(of_wide.len() < 300_000);
    assert_eq!(size_of(&of_small, &computer.folder), "320,180");
    assert_eq!(size_of(&of_wide, &computer.folder), "480,270");
    assert!(past_the_end.is_err());
}

#[test]
fn a_video_is_looked_up_once_the_process_that_adds_it_is_done() {
    let folder = std::env::temp_dir().join(format!("campaigen-{}", Uuid::new_v4()));
    let library = Library::new(&folder);
    let id = Uuid::new_v4();
    let adding = library.open().unwrap();

    let looking = {
        let library = library.clone();
        std::thread::spawn(move || library.find(id).unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    adding.remember(id, "video.mp4").unwrap();

    assert_eq!(looking.join().unwrap().unwrap(), Path::new("video.mp4"));
}

/// What a frame of `video` shows in a box of it, as shades of grey.
fn shades(video: &Path, at: &str, area: &str) -> Vec<u8> {
    let read = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", at, "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", &format!("crop={area}")])
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
        .output()
        .unwrap();
    assert!(read.status.success() && !read.stdout.is_empty());
    read.stdout
}

#[tokio::test]
async fn a_short_is_upright_framed_as_asked_and_subtitled_while_words_are_said() {
    let computer = Computer::new().await;
    let video = computer.folder.join("halves.mp4");
    // Dark on the left and light, but not white, on the right.
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x202020:size=640x360:rate=10:duration=8,drawbox=x=320:w=320:color=0xa0a0a0:t=fill",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=8",
        video.to_str().unwrap(),
    ]);
    let renderer = FfmpegRenderer {
        ffmpeg: "ffmpeg".into(),
    };
    let mut short = Short {
        from_ms: 2_000,
        to_ms: 6_000,
        crop_at: Some(0),
        words: vec![Word {
            text: "Hello".to_owned(),
            from_ms: 2_500,
            to_ms: 3_500,
        }],
    };
    let lightest =
        |video: &Path, at: &str, area: &str| *shades(video, at, area).iter().max().unwrap();
    // Where the subtitles are, and a strip at the top.
    let (said, top) = ("1080:200:0:1300", "1080:20:0:100");

    let left = renderer
        .render(&video, &short, &computer.folder)
        .await
        .unwrap();
    let probed = media::probe(Path::new("ffprobe"), &left).await.unwrap();
    assert_eq!((probed.width, probed.height), (1080, 1920));
    assert!(probed.duration_ms.abs_diff(4_000) < 150, "{probed:?}");
    assert!(probed.has_sound);
    assert!(lightest(&left, "1", said) > 230);
    assert!(lightest(&left, "3", said) < 60);
    assert!(lightest(&left, "1", top) < 60);

    short.crop_at = Some(1_000);
    let right = renderer
        .render(&video, &short, &computer.folder)
        .await
        .unwrap();
    assert!(shades(&right, "1", top).iter().all(|shade| *shade > 130));

    short.crop_at = None;
    let whole = renderer
        .render(&video, &short, &computer.folder)
        .await
        .unwrap();
    let across = shades(&whole, "3", "1080:20:0:950");
    assert!(across[10] < 60 && across[1070] > 130);
}

#[tokio::test]
async fn a_narrated_video_is_wide_or_upright_and_holds_its_last_picture_for_the_voice() {
    let computer = Computer::new().await;
    let video = computer.folder.join("grey.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x606060:size=640x360:rate=10:duration=4",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=4",
        video.to_str().unwrap(),
    ]);
    // As a browser records: half a second before the part, then the voice.
    let take = computer.folder.join("take.webm");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:duration=3.5",
        "-c:a",
        "libopus",
        take.to_str().unwrap(),
    ]);
    let renderer = FfmpegRenderer {
        ffmpeg: "ffmpeg".into(),
    };

    let voice = renderer.voice(&take, 500, &computer.folder).await.unwrap();
    let mut spoken = SpokenOver {
        part: Stretch {
            from_ms: 1_000,
            to_ms: 3_000,
        },
        framing: Framing::Wide,
        original_sound: true,
        voice: voice.sound,
        words: vec![Word {
            text: "Hello".to_owned(),
            from_ms: 500,
            to_ms: 3_000,
        }],
        duration_ms: 3_700,
    };
    let wide = renderer
        .narrate(&video, &spoken, &computer.folder)
        .await
        .unwrap();
    let probed = media::probe(Path::new("ffprobe"), &wide).await.unwrap();
    // After the part's two seconds, with the subtitle and without.
    let lightest = |at: &str| *shades(&wide, at, "1920:120:0:880").iter().max().unwrap();

    assert!(voice.duration_ms.abs_diff(3_000) < 100);
    assert_eq!((probed.width, probed.height), (1920, 1080));
    assert!(probed.duration_ms.abs_diff(3_700) < 150, "{probed:?}");
    assert!(probed.has_sound);
    assert!(lightest("2.5") > 230);
    assert!((80..120).contains(&lightest("3.5")));

    spoken.framing = Framing::Whole;
    spoken.original_sound = false;
    let upright = renderer
        .narrate(&video, &spoken, &computer.folder)
        .await
        .unwrap();
    let probed = media::probe(Path::new("ffprobe"), &upright).await.unwrap();
    assert_eq!((probed.width, probed.height), (1080, 1920));
}

/// How loud a channel of a video is at most in half a second from `at`.
fn loudest(video: &Path, at: &str, channel: &str) -> u16 {
    let read = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", at, "-t", "0.5", "-i"])
        .arg(video)
        .args(["-af", &format!("pan=mono|c0={channel}")])
        .args(["-f", "s16le", "pipe:1"])
        .output()
        .unwrap();
    assert!(read.status.success() && !read.stdout.is_empty());
    read.stdout
        .as_chunks()
        .0
        .iter()
        .map(|sample| i16::from_le_bytes(*sample).unsigned_abs())
        .max()
        .unwrap()
}

#[tokio::test]
async fn the_original_sound_keeps_its_place_and_its_sides_beneath_the_voice() {
    let computer = Computer::new().await;
    let video = computer.folder.join("late.mp4");
    // On the left only, from the second second on.
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x606060:size=640x360:rate=10:duration=4",
        "-itsoffset",
        "2",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=2,pan=stereo|c0=4*c0|c1=0*c0",
        video.to_str().unwrap(),
    ]);
    let voice = computer.folder.join("silent.wav");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "anullsrc=sample_rate=48000:channel_layout=mono:duration=4",
        voice.to_str().unwrap(),
    ]);
    let renderer = FfmpegRenderer {
        ffmpeg: "ffmpeg".into(),
    };
    let spoken = SpokenOver {
        part: Stretch {
            from_ms: 0,
            to_ms: 4_000,
        },
        framing: Framing::Wide,
        original_sound: true,
        voice,
        words: Vec::new(),
        duration_ms: 4_000,
    };

    let narrated = renderer
        .narrate(&video, &spoken, &computer.folder)
        .await
        .unwrap();

    assert!(loudest(&narrated, "1", "c0") < 100);
    assert!(loudest(&narrated, "3", "c0") > 500);
    assert!(loudest(&narrated, "3", "c1") < 100);
}

#[tokio::test]
async fn a_story_shows_its_scenes_for_their_time_with_captions_and_sound() {
    let computer = Computer::new().await;
    let video = computer.folder.join("grey.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x606060:size=640x360:rate=25:duration=8",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=8,volume=8",
        video.to_str().unwrap(),
    ]);
    let renderer = FfmpegRenderer {
        ffmpeg: "ffmpeg".into(),
    };
    let footage = |from_ms, to_ms, speed| Shown::Footage {
        file: video.clone(),
        stretch: Stretch { from_ms, to_ms },
        speed,
        with_sound: true,
    };
    let title = Shown::Graphic(Graphic::Title {
        title: "Two days".to_owned(),
        subtitle: String::new(),
    });
    let scene = |shows, shown_ms, line: &str| Scene {
        shows,
        shown_ms,
        line: line.to_owned(),
    };
    let film = Film {
        wide: true,
        scenes: vec![
            scene(footage(1_000, 2_010, 1), 1_010, "Hello"),
            scene(title, 2_010, ""),
            // Past the end of the video, where its last picture stands still.
            scene(footage(0, 10_100, 10), 1_010, ""),
        ],
    };

    let finished = renderer.story(&film, &computer.folder).await.unwrap();

    for file in [&finished.plain, &finished.captioned] {
        let probed = media::probe(Path::new("ffprobe"), file).await.unwrap();
        assert_eq!((probed.width, probed.height), (1920, 1080));
        assert!(probed.duration_ms.abs_diff(4_030) < 60, "{probed:?}");
        assert!(probed.has_sound);
    }
    let captions = "1920:120:0:880";
    let lightest = |file: &Path, at: &str| *shades(file, at, captions).iter().max().unwrap();
    assert!(lightest(&finished.captioned, "0.5") > 230);
    assert!(lightest(&finished.plain, "0.5") < 120);
    // The graphic is on its own dark ground, and the footage is not.
    let corner = |at: &str| shades(&finished.captioned, at, "16:16:0:0")[0];
    assert!((80..120).contains(&corner("0.5")));
    assert!(corner("2") < 40);
    assert!((80..120).contains(&corner("3.7")));
    // Its own sound is heard only where footage runs as it was filmed.
    assert!(loudest(&finished.captioned, "0.3", "c0") > 500);
    assert!(loudest(&finished.captioned, "1.5", "c0") < 100);
    assert!(loudest(&finished.captioned, "3.3", "c0") < 100);
}

#[tokio::test]
async fn a_part_without_a_picture_fails_the_story_and_is_named() {
    let computer = Computer::new().await;
    let video = computer.folder.join("sound.mp4");
    // The sound goes on for three seconds after the picture.
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x606060:size=64x64:rate=10:duration=2",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=5",
        video.to_str().unwrap(),
    ]);
    let renderer = FfmpegRenderer {
        ffmpeg: "ffmpeg".into(),
    };
    let scene = |from_ms| Scene {
        shows: Shown::Footage {
            file: video.clone(),
            stretch: Stretch {
                from_ms,
                to_ms: from_ms + 1_000,
            },
            speed: 1,
            with_sound: true,
        },
        shown_ms: 1_000,
        line: String::new(),
    };
    let film = Film {
        wide: true,
        scenes: vec![scene(0), scene(3_500)],
    };

    let failure = renderer.story(&film, &computer.folder).await.unwrap_err();

    assert!(failure.starts_with("Part 2 "), "{failure}");
}
