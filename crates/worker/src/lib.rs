//! The video worker: claims jobs from a Campaigen server and does them on
//! the machine it runs on.

pub mod films;
pub mod library;
pub mod media;
mod programs;
pub mod server;
pub mod shorts;
pub mod speak;
pub mod stills;
mod subtitles;
pub mod tools;
pub mod transcribe;

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::alignment::corrected;
use campaigen_worker_api::{
    ClaimedJob, MAX_GUIDE_BYTES, MAX_PREVIEW_BYTES, MAX_SHORT_BYTES, Narrated, NewSource, Outcome,
    Part, REPORT_PERIOD, Report, Shows, StillAt, Storyline, Work, clip_path, preview_path,
    short_path, take_path,
};
use uuid::Uuid;

use films::{Film, Scene, Shown};
use library::{Library, LibraryError};
use media::MediaError;
use programs::{ScratchFolder, kept_here};
use server::{Server, ServerError};
use shorts::{Renderer, SpokenOver};
use speak::{Speaker, Spoken};
use stills::StillTaker;
use tools::Tools;
use transcribe::{Heard, Stretch, Transcriber};

/// How long the worker waits before it asks for a job again when there was
/// none, or when the server could not be reached.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10);

/// How many times something done is reported before the job is given up; the
/// server then hands it out again.
const REPORT_ATTEMPTS: u32 = 6;

/// How far apart the still frames of a clip are.
const FRAME_EVERY_MS: u64 = 10_000;

/// A title as the name of a file, on any system.
fn file_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|letter| {
            if letter.is_alphanumeric() || matches!(letter, ' ' | '-') {
                letter
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    format!("Story {}", name.trim())
}

/// How long a narrated video goes on after the last word.
const AFTER_SPEECH_MS: u64 = 700;

#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error("{0:?} is not a name this can remember; rename the file or its folder")]
    UnreadableName(PathBuf),
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error(transparent)]
    Library(#[from] LibraryError),
}

/// Registers the video at `file` with the server, about the brand named
/// `brand`, and remembers where it is. Adding a file that was moved or
/// renamed since finds the same video again.
///
/// # Errors
///
/// When the file is not a video, or the server does not take it.
pub async fn add(
    server: &Server,
    library: &Library,
    ffprobe: &Path,
    file: &Path,
    brand: &str,
) -> Result<Uuid, AddError> {
    let file = std::path::absolute(file).map_err(|error| MediaError::File(file.into(), error))?;
    let path = file
        .to_str()
        .ok_or_else(|| AddError::UnreadableName(file.clone()))?
        .to_owned();
    let media = media::probe(ffprobe, &file).await?;
    let name = file.file_stem().unwrap_or(file.as_os_str());
    let name = name.to_string_lossy().into_owned();
    let source = NewSource {
        brand: brand.to_owned(),
        name,
        content_hash: media::content_hash(&file)?,
        duration_ms: media.duration_ms,
        width: media.width,
        height: media.height,
        frame_rate: media.frame_rate,
        has_sound: media.has_sound,
    };
    // Opened first, so a list that cannot be kept stops the video from being
    // registered as on this computer.
    let list = library.open()?;
    let id = server.register(&source).await?;
    list.remember(id, &path)?;
    Ok(id)
}

/// The worker with everything it works with.
pub struct Worker {
    pub server: Server,
    pub library: Library,
    pub tools: Box<dyn Tools>,
    pub transcriber: Box<dyn Transcriber>,
    pub stills: Box<dyn StillTaker>,
    pub renderer: Box<dyn Renderer>,
    pub speaker: Box<dyn Speaker>,
    pub ffprobe: PathBuf,
    /// Where a short is kept until it is uploaded, and a clip while it is
    /// gone through.
    pub scratch: PathBuf,
    /// Where rendered stories stay, without their captions.
    pub films: PathBuf,
}

/// A video that is listened to, stretch by stretch.
struct Listening<'a> {
    file: PathBuf,
    duration_ms: u64,
    has_sound: bool,
    /// `auto` until some of it was heard.
    language: String,
    brand: &'a str,
    /// Where the next stretch starts.
    from_ms: u64,
}

impl Listening<'_> {
    fn next_stretch(&self) -> Option<Stretch> {
        transcribe::next_stretch(self.from_ms, self.duration_ms)
    }
}

/// Why a job ended without an outcome.
enum Stopped {
    Failed(String),
    Server(ServerError),
}

impl Stopped {
    /// Why a job stops when sending what came of it ends in `error`.
    fn sending(error: ServerError) -> Self {
        match error {
            ServerError::Rejected(reason) => Self::Failed(reason),
            error => Self::Server(error),
        }
    }
}

/// Sends what must not be lost, more than once if the server is not reached.
async fn surely(send: impl AsyncFn() -> Result<(), ServerError>) -> Result<(), ServerError> {
    let mut attempt = 1;
    loop {
        match send().await {
            Err(error @ ServerError::Unreachable(_)) if attempt < REPORT_ATTEMPTS => {
                tracing::warn!(%error, attempt, "sending what came of the job failed");
                tokio::time::sleep(Duration::from_secs(2_u64.pow(attempt))).await;
                attempt += 1;
            }
            answered => return answered,
        }
    }
}

impl From<String> for Stopped {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl Worker {
    /// Claims a job and does it. Returns whether there was one.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached or refuses the worker. A job that
    /// fails is reported to the server, and is no error here.
    pub async fn work_once(&self) -> Result<bool, ServerError> {
        let Some(job) = self.server.claim().await? else {
            return Ok(false);
        };
        tracing::info!(claim = %job.claim_id, work = ?job.work, "working");
        let stopped = tokio::select! {
            done = self.work_on(&job) => done,
            lost = self.keep_claim(&job) => Err(Stopped::Server(lost)),
        };
        let report = match stopped {
            Ok(outcome) => Report::Done { outcome },
            Err(Stopped::Failed(reason)) => {
                tracing::warn!(claim = %job.claim_id, reason, "the job failed");
                Report::Failed { reason }
            }
            Err(Stopped::Server(ServerError::ClaimLost)) => {
                tracing::warn!(claim = %job.claim_id, "stopped: the job is not ours any more");
                return Ok(true);
            }
            Err(Stopped::Server(error)) => return Err(error),
        };
        match self.report_surely(&job, &report).await {
            // The first try may have arrived, or the job was given away.
            Err(ServerError::ClaimLost) => {
                tracing::warn!(claim = %job.claim_id, "the job had ended or was given away");
            }
            ended => ended?,
        }
        Ok(true)
    }

    #[expect(clippy::too_many_lines, reason = "it is one arm for each kind of work")]
    async fn work_on(&self, job: &ClaimedJob) -> Result<Outcome, Stopped> {
        match &job.work {
            Work::CheckTools => Ok(Outcome::Tools {
                tools: self.tools.check().await,
            }),
            Work::Transcribe {
                source_id,
                content_hash,
                duration_ms,
                language,
                brand,
                from_ms,
            } => {
                let listening = Listening {
                    file: self.video(*source_id, content_hash).await?,
                    duration_ms: *duration_ms,
                    has_sound: true,
                    language: language.clone(),
                    brand,
                    from_ms: *from_ms,
                };
                self.hear_all(job, listening).await?;
                Ok(Outcome::Transcribed)
            }
            Work::ReadClip {
                clip_id,
                language,
                brand,
                from_ms,
            } => {
                self.read_clip(job, *clip_id, (language, brand), *from_ms)
                    .await?;
                Ok(Outcome::ClipRead)
            }
            Work::Look {
                source_id,
                content_hash,
                duration_ms,
                every_ms,
                from_ms,
            } => {
                let file = self.video(*source_id, content_hash).await?;
                let rest = Stretch {
                    from_ms: *from_ms,
                    to_ms: *duration_ms,
                };
                self.send_frames(job, &file, rest, *every_ms).await?;
                Ok(Outcome::Looked)
            }
            Work::Stills {
                source_id,
                content_hash,
                stills,
            } => {
                let file = self.video(*source_id, content_hash).await?;
                self.send_stills(job, &file, stills).await?;
                Ok(Outcome::StillsTaken)
            }
            Work::Render {
                source_id,
                content_hash,
                render_id,
                short,
            } => {
                let file = self.video(*source_id, content_hash).await?;
                let folder = self.folder(*render_id)?;
                let rendered = self.renderer.render(&file, short, folder.path()).await?;
                let to = (short_path(job.claim_id), MAX_SHORT_BYTES);
                self.upload(&rendered, to).await?;
                Ok(Outcome::Rendered)
            }
            Work::RenderStory {
                render_id,
                title,
                brand,
                story,
            } => {
                let source_id = self
                    .render_story(job, *render_id, (title, brand), story)
                    .await?;
                Ok(Outcome::StoryRendered { source_id })
            }
            Work::Narrate {
                source_id,
                content_hash,
                render_id,
                narrated,
                ..
            } => {
                let file = self.video(*source_id, content_hash).await?;
                self.narrate(job, *render_id, &file, narrated).await?;
                Ok(Outcome::Rendered)
            }
            Work::Preview {
                source_id,
                content_hash,
                preview_id,
                from_ms,
                to_ms,
            } => {
                let file = self.video(*source_id, content_hash).await?;
                let folder = self.folder(*preview_id)?;
                let part = Stretch {
                    from_ms: *from_ms,
                    to_ms: *to_ms,
                };
                let small = self.renderer.preview(&file, part, folder.path()).await?;
                let to = (preview_path(job.claim_id), MAX_PREVIEW_BYTES);
                self.upload(&small, to).await?;
                Ok(Outcome::Rendered)
            }
            Work::Speak {
                narration_id,
                language,
                brand,
                lines,
            } => {
                let folder = self.folder(*narration_id)?;
                let spoken = self.speaker.speak(lines, language, folder.path()).await?;
                self.send_spoken(job, spoken, language, brand).await?;
                Ok(Outcome::Spoken)
            }
        }
    }

    /// Sends all that is said in what is listened to.
    async fn hear_all(
        &self,
        job: &ClaimedJob,
        mut listening: Listening<'_>,
    ) -> Result<(), Stopped> {
        while let Some(stretch) = listening.next_stretch() {
            self.hear(job, &mut listening, stretch).await?;
        }
        Ok(())
    }

    /// Sends what is said in the next stretch of what is listened to.
    async fn hear(
        &self,
        job: &ClaimedJob,
        listening: &mut Listening<'_>,
        stretch: Stretch,
    ) -> Result<(), Stopped> {
        let heard = if listening.has_sound {
            transcribe::hear_stretch(
                self.transcriber.as_ref(),
                &listening.file,
                stretch,
                listening.duration_ms,
                &listening.language,
                listening.brand,
            )
            .await?
        } else {
            Heard {
                words: Vec::new(),
                language: listening.language.clone(),
            }
        };
        // Settled by the first words, so music or a quote later on does not
        // turn the rest into another language.
        let settled = (!heard.words.is_empty()).then_some(heard.language);
        if listening.language == "auto"
            && let Some(settled) = &settled
        {
            listening.language.clone_from(settled);
        }
        let part = Part::Said {
            from_ms: stretch.from_ms,
            to_ms: stretch.to_ms,
            language: settled,
            words: heard.words,
        };
        self.send_part(job, part).await?;
        listening.from_ms = stretch.to_ms;
        Ok(())
    }

    /// Fetches a clip and sends what is said and shown in it.
    async fn read_clip(
        &self,
        job: &ClaimedJob,
        clip_id: Uuid,
        (language, brand): (&str, &str),
        from_ms: u64,
    ) -> Result<(), Stopped> {
        let folder = self.folder(clip_id)?;
        let file = folder.path().join("clip.mp4");
        let path = clip_path(job.claim_id);
        surely(async || self.server.fetch(&path, &file).await)
            .await
            .map_err(Stopped::sending)?;
        let media = media::probe(&self.ffprobe, &file)
            .await
            .map_err(|error| kept_here("the clip cannot be read", &error))?;
        let mut listening = Listening {
            file,
            duration_ms: media.duration_ms,
            has_sound: media.has_sound,
            language: language.to_owned(),
            brand,
            from_ms,
        };
        while let Some(stretch) = listening.next_stretch() {
            self.send_frames(job, &listening.file, stretch, FRAME_EVERY_MS)
                .await?;
            self.hear(job, &mut listening, stretch).await?;
        }
        Ok(())
    }

    /// Fetches a take, lays it over its part of a video and uploads that.
    async fn narrate(
        &self,
        job: &ClaimedJob,
        render_id: Uuid,
        file: &Path,
        narrated: &Narrated,
    ) -> Result<(), Stopped> {
        let folder = self.folder(render_id)?;
        let folder = folder.path();
        let take = folder.join("take");
        let path = take_path(job.claim_id);
        surely(async || self.server.fetch(&path, &take).await)
            .await
            .map_err(Stopped::sending)?;
        let voice = self
            .renderer
            .voice(&take, narrated.offset_ms, folder)
            .await?;
        let all = Stretch {
            from_ms: 0,
            to_ms: voice.duration_ms,
        };
        let heard = transcribe::hear_stretch(
            self.transcriber.as_ref(),
            &voice.sound,
            all,
            voice.duration_ms,
            &narrated.language,
            &narrated.brand,
        )
        .await?;
        let Some(last) = heard.words.last() else {
            return Err(Stopped::Failed(
                "Nobody is heard in the take. Listen to it, and record another.".to_owned(),
            ));
        };
        let spoken_until = last.to_ms + AFTER_SPEECH_MS;
        let script: Vec<&str> = narrated.script.split_whitespace().collect();
        let part = Stretch {
            from_ms: narrated.from_ms,
            to_ms: narrated.to_ms,
        };
        let spoken = SpokenOver {
            part,
            framing: narrated.framing,
            original_sound: narrated.original_sound,
            voice: voice.sound,
            words: corrected(&heard.words, &script),
            duration_ms: spoken_until.max(part.to_ms - part.from_ms),
        };
        let rendered = self.renderer.narrate(file, &spoken, folder).await?;
        let to = (short_path(job.claim_id), MAX_SHORT_BYTES);
        self.upload(&rendered, to).await
    }

    /// Renders a story, uploads it, and registers it without its captions as
    /// a video of its own, which stays on this computer. Returns its id.
    async fn render_story(
        &self,
        job: &ClaimedJob,
        render_id: Uuid,
        (title, brand): (&str, &str),
        story: &Storyline,
    ) -> Result<Uuid, Stopped> {
        let mut scenes = Vec::new();
        for piece in &story.pieces {
            let shows = match &piece.shows {
                Shows::Footage {
                    source_id,
                    content_hash,
                    has_sound,
                    from_ms,
                    to_ms,
                    speed,
                } => Shown::Footage {
                    file: self.video(*source_id, content_hash).await?,
                    stretch: Stretch {
                        from_ms: *from_ms,
                        to_ms: *to_ms,
                    },
                    speed: *speed,
                    with_sound: *has_sound,
                },
                Shows::Graphic { graphic } => Shown::Graphic(graphic.clone()),
            };
            scenes.push(Scene {
                shows,
                shown_ms: piece.shown_ms,
                line: piece.line.clone(),
            });
        }
        let film = Film {
            wide: story.wide,
            scenes,
        };
        self.delete_old_films().await?;
        let folder = self.folder(render_id)?;
        let rendered = self.renderer.story(&film, folder.path()).await?;
        // Kept and registered first: once it is uploaded it counts as
        // finished.
        let source_id = self
            .keep_film(&rendered.plain, render_id, (title, brand))
            .await?;
        let to = (short_path(job.claim_id), MAX_SHORT_BYTES);
        self.upload(&rendered.captioned, to).await?;
        Ok(source_id)
    }

    /// Keeps a film in the worker's own folder and registers it as a video.
    async fn keep_film(
        &self,
        film: &Path,
        render_id: Uuid,
        (title, brand): (&str, &str),
    ) -> Result<Uuid, Stopped> {
        let folder = self.films.join(render_id.to_string());
        std::fs::create_dir_all(&folder)
            .map_err(|error| kept_here("the worker's folder cannot be written to", &error))?;
        let kept = folder.join(format!("{}.mp4", file_name(title)));
        std::fs::copy(film, &kept)
            .map_err(|error| kept_here("the story could not be kept", &error))?;
        let registered = add(&self.server, &self.library, &self.ffprobe, &kept, brand).await;
        registered.map_err(|error| match error {
            AddError::Server(error) => Stopped::sending(error),
            error => Stopped::Failed(kept_here("the story could not be registered", &error)),
        })
    }

    /// Deletes the films in the worker's own folder that the server forgot,
    /// so those that were replaced do not fill the disk.
    async fn delete_old_films(&self) -> Result<(), Stopped> {
        let known = self.server.sources().await.map_err(Stopped::sending)?;
        let films = std::path::absolute(&self.films)
            .map_err(|error| kept_here("the worker's folder cannot be found", &error))?;
        let gone = self
            .library
            .open()
            .and_then(|list| list.forget_others(&films, &known))
            .map_err(|error| kept_here("the worker's list of videos cannot be read", &error))?;
        for film in gone {
            // Each is alone in its folder. One that is left is in nobody's
            // way but the disk's.
            let folder = film.parent().expect("a film is in a folder");
            if let Err(error) = std::fs::remove_dir_all(folder) {
                tracing::warn!(film = %film.display(), %error, "an old film was left");
            }
        }
        Ok(())
    }

    async fn send_stills(
        &self,
        job: &ClaimedJob,
        file: &Path,
        stills: &[StillAt],
    ) -> Result<(), Stopped> {
        // One moment without a picture keeps no other from having one.
        let mut failure = None;
        for still in stills {
            let jpeg = match self.stills.take(file, still.at_ms).await {
                Ok(jpeg) => jpeg,
                Err(reason) => {
                    failure.get_or_insert(reason);
                    continue;
                }
            };
            let part = Part::Still {
                still: *still,
                jpeg_base64: STANDARD.encode(jpeg),
            };
            self.send_part(job, part).await?;
        }
        match failure {
            None => Ok(()),
            Some(reason) => Err(Stopped::Failed(reason)),
        }
    }

    /// Sends a still frame of every so many milliseconds of a stretch. A
    /// moment that gives none is passed over as long as the file can still
    /// be read, since the sound may go on longer than the picture.
    async fn send_frames(
        &self,
        job: &ClaimedJob,
        file: &Path,
        stretch: Stretch,
        every_ms: u64,
    ) -> Result<(), Stopped> {
        let mut at_ms = stretch.from_ms;
        while at_ms < stretch.to_ms {
            match self.stills.take(file, at_ms).await {
                Ok(jpeg) => {
                    let jpeg_base64 = STANDARD.encode(jpeg);
                    self.send_part(job, Part::Frame { at_ms, jpeg_base64 })
                        .await?;
                }
                Err(reason) if self.stills.take(file, 0).await.is_err() => {
                    return Err(Stopped::Failed(reason));
                }
                Err(_) => {}
            }
            at_ms += every_ms;
        }
        Ok(())
    }

    /// Sends a script that was read aloud, with the words heard in it.
    async fn send_spoken(
        &self,
        job: &ClaimedJob,
        spoken: Spoken,
        language: &str,
        brand: &str,
    ) -> Result<(), Stopped> {
        let sound = tokio::fs::read(&spoken.sound)
            .await
            .map_err(|error| kept_here("the guide voice cannot be read", &error))?;
        if sound.len() > MAX_GUIDE_BYTES {
            return Err(Stopped::Failed(
                "The script takes too long to say. Shorten it.".to_owned(),
            ));
        }
        let to_ms = spoken.lines.last().map_or(0, |line| line.to_ms);
        let heard = transcribe::hear_stretch(
            self.transcriber.as_ref(),
            &spoken.sound,
            Stretch { from_ms: 0, to_ms },
            to_ms,
            language,
            brand,
        )
        .await?;
        let part = Part::Spoken {
            sound_base64: STANDARD.encode(sound),
            lines: spoken.lines,
            words: heard.words,
        };
        self.send_part(job, part).await
    }

    /// Sends a part of the job that is done. One the server does not accept
    /// fails the job.
    async fn send_part(&self, job: &ClaimedJob, part: Part) -> Result<(), Stopped> {
        self.report_surely(job, &Report::Part { part })
            .await
            .map_err(Stopped::sending)
    }

    /// Uploads the video a job rendered to a path that takes so many bytes.
    /// One the server does not accept fails the job.
    async fn upload(&self, video: &Path, (path, limit): (String, u64)) -> Result<(), Stopped> {
        let unreadable =
            |error: std::io::Error| kept_here("the rendered video cannot be read", &error);
        let size = tokio::fs::metadata(video).await.map_err(unreadable)?.len();
        if size > limit {
            return Err(Stopped::Failed(format!(
                "The rendered video is too large, at {} MB.",
                size / 1_000_000
            )));
        }
        surely(async || {
            let video = tokio::fs::File::open(video)
                .await
                .map_err(|error| ServerError::Rejected(unreadable(error)))?;
            self.server.upload(&path, video, size).await
        })
        .await
        .map_err(Stopped::sending)
    }

    /// A folder for what is made for the clip, narration or render `id`.
    fn folder(&self, id: Uuid) -> Result<ScratchFolder, String> {
        ScratchFolder::make(&self.scratch, &format!("{}-{id}", std::process::id()))
    }

    /// Where the video is, once it is certain to be the one registered.
    async fn video(&self, source_id: Uuid, content_hash: &str) -> Result<PathBuf, String> {
        const ADD_AGAIN: &str = "Add it again with campaigen-worker add.";
        let library = self.library.clone();
        let file = tokio::task::spawn_blocking(move || library.find(source_id))
            .await
            .expect("reading the list does not panic")
            .map_err(|error| {
                tracing::warn!(%error, "the list of videos cannot be read");
                "The worker's list of videos cannot be read. Its log says why.".to_owned()
            })?
            .ok_or_else(|| {
                format!("This computer does not know where the video is. {ADD_AGAIN}")
            })?;
        let path = file.clone();
        let hash = tokio::task::spawn_blocking(move || media::content_hash(&path))
            .await
            .expect("hashing a file does not panic")
            .map_err(|error| {
                tracing::warn!(%error, "a video cannot be read");
                format!("The video is not where it was on this computer. {ADD_AGAIN}")
            })?;
        if hash != content_hash {
            return Err(format!(
                "The video's file has changed since it was added. {ADD_AGAIN}"
            ));
        }
        Ok(file)
    }

    /// Says that the job is worked on until the server says it is not this
    /// worker's any more. A server that cannot be reached for a while is
    /// not that: the claim lasts until the server gives it away.
    async fn keep_claim(&self, job: &ClaimedJob) -> ServerError {
        loop {
            tokio::time::sleep(REPORT_PERIOD).await;
            match self.server.report(job.claim_id, &Report::Working).await {
                Ok(()) => {}
                Err(error @ (ServerError::ClaimLost | ServerError::Refused)) => return error,
                Err(error) => tracing::warn!(%error, "the server was not reached"),
            }
        }
    }

    /// Reports what must not be lost, more than once if the server is not
    /// reached.
    async fn report_surely(&self, job: &ClaimedJob, report: &Report) -> Result<(), ServerError> {
        surely(async || self.server.report(job.claim_id, report).await).await
    }

    /// Does jobs until the server refuses the worker.
    pub async fn work(&self) -> ServerError {
        loop {
            match self.work_once().await {
                Ok(true) => {}
                Ok(false) => tokio::time::sleep(ASK_AGAIN_AFTER).await,
                Err(ServerError::Refused) => return ServerError::Refused,
                Err(error) => {
                    tracing::warn!(%error, "working for the server failed");
                    tokio::time::sleep(ASK_AGAIN_AFTER).await;
                }
            }
        }
    }
}
