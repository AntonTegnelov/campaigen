//! Shorts: approved cuts rendered upright with subtitles by the worker that
//! has the video. The finished file is kept in the object store, and a
//! member accepts it or asks for another.

use std::collections::HashMap;
use std::path::Path;

use campaigen_worker_api::{MAX_SHORT_BYTES, Short, Word, Work};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use tokio::io::AsyncRead;
use ts_rs::TS;
use uuid::Uuid;

use super::jobs;
use super::uploads::{ReceiveError, delete_files, take_in_mp4};
use super::workers::CurrentWorker;
use crate::storage::{Object, ObjectStore, Part, StoreError};

/// How a short is framed.
#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct ShortInput {
    /// Where the part of the picture that is kept lies, in thousandths of
    /// the way from the left or the top; null to show the whole picture over
    /// a blurred copy of itself.
    pub crop_at: Option<u16>,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct ShortAcceptance {
    pub accepted: bool,
}

/// The finished short of a cut, narrated video of a narration or film of a
/// story.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct VideoShort {
    pub id: Uuid,
    pub crop_at: Option<i32>,
    /// Whether it is wide in place of upright.
    pub wide: bool,
    /// Whether the video's own sound is heard beneath a narration.
    pub original_sound: bool,
    #[ts(type = "number")]
    pub size_bytes: i64,
    pub accepted: bool,
}

/// A short that is not finished. Once it is, it takes the place of the one
/// the cut has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ShortRender {
    pub crop_at: Option<i32>,
    pub wide: bool,
    pub original_sound: bool,
    /// Why rendering it failed; null while the worker renders it, or will
    /// when it runs.
    pub failure: Option<String>,
}

/// What a cut, a narration or a story was and is rendered as.
#[derive(Debug, Default)]
pub(super) struct Renders {
    pub finished: Option<VideoShort>,
    pub unfinished: Option<ShortRender>,
}

/// Where a short's file is in the object store.
fn key(id: Uuid) -> String {
    format!("shorts/{id}.mp4")
}

#[derive(Debug, thiserror::Error)]
pub enum ShortsError {
    #[error("not found")]
    NotFound,
    #[error("where to crop is between 0 and 1000")]
    InvalidCrop,
    #[error("the video is being transcribed; its subtitles come from the transcript")]
    NoTranscript,
    #[error("no computer has the video; add it again with campaigen-worker add")]
    NoWorker,
    #[error("record a take first")]
    NoTake,
    /// Only an approved cut is rendered.
    #[error("the cut is not approved")]
    NotApproved,
    #[error("the short is being rendered")]
    AlreadyWorking,
    /// An accepted short is replaced only once that is taken back.
    #[error("the short was accepted")]
    Accepted,
    #[error("a campaign releases the video")]
    Planned,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has the worker that has the video render an approved cut; returns the
/// cut's video. The short the cut has stays until this one is finished. The ends and the words are
/// settled now, so a transcript made anew meanwhile changes nothing.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    cut_id: Uuid,
    input: ShortInput,
) -> Result<Uuid, ShortsError> {
    if input.crop_at.is_some_and(|at| at > 1000) {
        return Err(ShortsError::InvalidCrop);
    }
    let mut tx = db.begin().await?;
    let cut = sqlx::query!(
        r#"select c.source_id, c.from_ms, c.to_ms, c.status, s.worker_id, s.content_hash,
                  exists (select 1 from transcripts t
                          where t.source_id = s.id and t.finished_at is not null)
                      as "transcribed!"
           from video_cuts c join video_sources s on s.id = c.source_id
           where c.organisation_id = $1 and c.id = $2
           for update of c"#,
        organisation_id,
        cut_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    if cut.status != "approved" {
        return Err(ShortsError::NotApproved);
    }
    if !cut.transcribed {
        return Err(ShortsError::NoTranscript);
    }
    let worker_id = cut.worker_id.ok_or(ShortsError::NoWorker)?;
    make_room(&mut tx, Owner::Cut(cut_id)).await?;
    let render_id = sqlx::query_scalar!(
        "insert into short_renders (organisation_id, cut_id, crop_at) values ($1, $2, $3)
         returning id",
        organisation_id,
        cut_id,
        input.crop_at.map(i32::from)
    )
    .fetch_one(&mut *tx)
    .await?;
    let short = Short {
        from_ms: moment(cut.from_ms),
        to_ms: moment(cut.to_ms),
        crop_at: input.crop_at,
        words: said_in(&mut tx, cut.source_id, cut.from_ms, cut.to_ms).await?,
    };
    let work = Work::Render {
        source_id: cut.source_id,
        content_hash: cut.content_hash,
        render_id,
        short,
    };
    jobs::ask_worker(
        &mut tx,
        organisation_id,
        worker_id,
        Some(cut.source_id),
        &work,
    )
    .await?;
    tx.commit().await?;
    Ok(cut.source_id)
}

/// What a render is of.
#[derive(Debug, Clone, Copy)]
pub(super) enum Owner {
    Cut(Uuid),
    Narration(Uuid),
    Story(Uuid),
}

impl Owner {
    /// The cut, the narration or the story.
    fn ids(self) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>) {
        match self {
            Self::Cut(id) => (Some(id), None, None),
            Self::Narration(id) => (None, Some(id), None),
            Self::Story(id) => (None, None, Some(id)),
        }
    }
}

/// Drops what failed to render before, for another to be rendered. Not
/// while one is, or when one was accepted.
pub(super) async fn make_room(db: &mut PgConnection, owner: Owner) -> Result<(), ShortsError> {
    let (cut_id, narration_id, story_id) = owner.ids();
    let others = sqlx::query!(
        r#"select r.accepted_at is not null as "accepted!",
                  exists (select 1 from worker_jobs j
                          where j.work->>'kind' in ('render', 'narrate', 'render_story') and j.work->>'render_id' = r.id::text
                            and j.status in ('waiting', 'claimed')) as "working!"
           from short_renders r where r.cut_id = $1 or r.narration_id = $2 or r.story_id = $3
           for update"#,
        cut_id,
        narration_id,
        story_id
    )
    .fetch_all(&mut *db)
    .await?;
    if others.iter().any(|other| other.accepted) {
        return Err(ShortsError::Accepted);
    }
    if others.iter().any(|other| other.working) {
        return Err(ShortsError::AlreadyWorking);
    }
    drop_unfinished(db, owner).await?;
    Ok(())
}

/// A stored moment as the worker takes it.
pub(super) fn moment(ms: i64) -> u64 {
    u64::try_from(ms).expect("a check keeps moments from being negative")
}

/// The words said between two moments of a video, in order. A word belongs
/// where its middle is, since a corrected one may reach over a cut's end.
async fn said_in(
    db: &mut PgConnection,
    source_id: Uuid,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<Word>, sqlx::Error> {
    let words = sqlx::query_scalar!(
        r#"select w as "word!: Json<Word>"
           from transcript_lines l, jsonb_array_elements(l.words) with ordinality as said (w, i)
           where l.source_id = $1 and l.from_ms < $3 and l.to_ms > $2
             and ((w->>'from_ms')::bigint + (w->>'to_ms')::bigint) / 2 between $2 and $3
           order by (w->>'from_ms')::bigint, i"#,
        source_id,
        from_ms,
        to_ms
    )
    .fetch_all(db)
    .await?;
    Ok(words.into_iter().map(|word| word.0).collect())
}

/// What a video's cuts and narrations are rendered as, by cut and narration.
pub(super) async fn of_source(
    db: &PgPool,
    source_id: Uuid,
) -> Result<HashMap<Uuid, Renders>, sqlx::Error> {
    renders(db, Some(source_id), None).await
}

/// What a story is rendered as.
pub(super) async fn of_story(db: &PgPool, story_id: Uuid) -> Result<Renders, sqlx::Error> {
    let mut renders = renders(db, None, Some(story_id)).await?;
    Ok(renders.remove(&story_id).unwrap_or_default())
}

async fn renders(
    db: &PgPool,
    source_id: Option<Uuid>,
    story_id: Option<Uuid>,
) -> Result<HashMap<Uuid, Renders>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select coalesce(r.cut_id, r.narration_id, r.story_id) as "owner_id!", r.id, r.crop_at,
                  r.wide, r.original_sound, r.size_bytes,
                  r.accepted_at is not null as "accepted!", j.id as "job?",
                  j.failure as "failure?"
           from short_renders r
           left join video_cuts c on c.id = r.cut_id
           left join narrations n on n.id = r.narration_id
           left join worker_jobs j
             on j.work->>'kind' in ('render', 'narrate', 'render_story')
            and j.work->>'render_id' = r.id::text
           where c.source_id = $1 or n.source_id = $1 or r.story_id = $2"#,
        source_id,
        story_id
    )
    .fetch_all(db)
    .await?;
    let mut shorts: HashMap<Uuid, Renders> = HashMap::new();
    for row in rows {
        let of_cut = shorts.entry(row.owner_id).or_default();
        if let Some(size_bytes) = row.size_bytes {
            of_cut.finished = Some(VideoShort {
                id: row.id,
                crop_at: row.crop_at,
                wide: row.wide,
                original_sound: row.original_sound,
                size_bytes,
                accepted: row.accepted,
            });
        } else {
            of_cut.unfinished = Some(ShortRender {
                crop_at: row.crop_at,
                wide: row.wide,
                original_sound: row.original_sound,
                failure: match row.job {
                    Some(_) => row.failure,
                    // A worker's jobs go with it.
                    None => Some("The worker that was to render it was removed.".to_owned()),
                },
            });
        }
    }
    Ok(shorts)
}

/// Takes the shorts away from a cut that is no longer approved, and the job
/// from a worker that renders one. Returns false, having changed something
/// that must not be kept, when its short was accepted.
pub(super) async fn drop_for_cut(db: &mut PgConnection, cut_id: Uuid) -> Result<bool, sqlx::Error> {
    drop_unfinished(db, Owner::Cut(cut_id)).await?;
    sqlx::query!(
        "update short_renders set cut_id = null where cut_id = $1 and accepted_at is null",
        cut_id
    )
    .execute(&mut *db)
    .await?;
    let accepted = sqlx::query_scalar!(
        r#"select exists (select 1 from short_renders where cut_id = $1) as "accepted!""#,
        cut_id
    )
    .fetch_one(db)
    .await?;
    Ok(!accepted)
}

/// Takes the render that is not finished away from what it is of, and its
/// job from the worker. The job goes first: a worker that uploads locks it
/// first too.
async fn drop_unfinished(db: &mut PgConnection, owner: Owner) -> Result<(), sqlx::Error> {
    let (cut_id, narration_id, story_id) = owner.ids();
    sqlx::query!(
        "delete from worker_jobs
         where work->>'kind' in ('render', 'narrate', 'render_story')
           and work->>'render_id' in (select id::text from short_renders
                                      where (cut_id = $1 or narration_id = $2 or story_id = $3)
                                        and size_bytes is null)",
        cut_id,
        narration_id,
        story_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "update short_renders set cut_id = null, narration_id = null, story_id = null
         where (cut_id = $1 or narration_id = $2 or story_id = $3) and size_bytes is null",
        cut_id,
        narration_id,
        story_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes in the file a worker uploads for the short it renders, which then
/// takes the place of the one its cut has. The file waits in `scratch` until
/// all of it has arrived. A short that has its file already keeps that one,
/// since a member may have accepted it.
pub async fn receive(
    db: &PgPool,
    store: &dyn ObjectStore,
    scratch: &Path,
    worker: CurrentWorker,
    claim_id: Uuid,
    upload: impl AsyncRead + Unpin,
) -> Result<(), ReceiveError> {
    // Asked first, so nothing is taken in from a worker without a claim.
    jobs::rendering(&mut *db.acquire().await?, worker, claim_id).await?;
    let upload = take_in_mp4(scratch, upload, MAX_SHORT_BYTES).await?;
    let mut tx = db.begin().await?;
    // The job stays locked until the file has its place in the database, so
    // a short that is dropped meanwhile is dropped with its file.
    let render_id = jobs::rendering(&mut tx, worker, claim_id).await?;
    if is_finished(&mut tx, render_id).await? {
        return Ok(());
    }
    store.put(&key(render_id), upload.path()).await?;
    sqlx::query!(
        "update short_renders old set cut_id = null, narration_id = null, story_id = null
         from short_renders new
         where new.id = $1 and old.size_bytes is not null
           and (old.cut_id = new.cut_id or old.narration_id = new.narration_id
                or old.story_id = new.story_id)",
        render_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "update short_renders set size_bytes = $2 where id = $1",
        render_id,
        upload.size_bytes
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Whether the file of a render was uploaded.
pub(super) async fn is_finished(
    db: &mut PgConnection,
    render_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select exists (select 1 from short_renders where id = $1 and size_bytes is not null)
               as "finished!""#,
        render_id
    )
    .fetch_one(db)
    .await
}

/// What a render that was accepted is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepted {
    /// A cut or a narration of this video.
    OfVideo(Uuid),
    OfStory(Uuid),
}

/// Accepts a finished short, or takes that back; returns what it is of. Another
/// that is being rendered for its cut is dropped when it is accepted. One a
/// campaign releases stays accepted.
pub async fn accept(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
    acceptance: ShortAcceptance,
) -> Result<Accepted, ShortsError> {
    let mut tx = db.begin().await?;
    let render = sqlx::query!(
        "select cut_id, narration_id, story_id from short_renders
         where organisation_id = $1 and id = $2 and size_bytes is not null",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ShortsError::NotFound)?;
    let owner = render
        .cut_id
        .map(Owner::Cut)
        .or(render.narration_id.map(Owner::Narration))
        .or(render.story_id.map(Owner::Story))
        .ok_or(ShortsError::NotFound)?;
    if acceptance.accepted {
        drop_unfinished(&mut tx, owner).await?;
    }
    // Locked only now, after the job of the other one, as a worker that
    // uploads does. That one may have taken this one's place meanwhile.
    let changed = sqlx::query!(
        "update short_renders
         set accepted_by = $2, accepted_at = case when $2::uuid is null then null else now() end
         where id = $1 and num_nonnulls(cut_id, narration_id, story_id) = 1",
        id,
        acceptance.accepted.then_some(user_id)
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(ShortsError::NotFound);
    }
    if !acceptance.accepted {
        let is_planned = sqlx::query_scalar!(
            r#"select exists (select 1 from releases where video_id = $1) as "is_planned!""#,
            id
        )
        .fetch_one(&mut *tx)
        .await?;
        if is_planned {
            return Err(ShortsError::Planned);
        }
    }
    let source_id = sqlx::query_scalar!(
        r#"select coalesce(c.source_id, n.source_id)
           from short_renders r
           left join video_cuts c on c.id = r.cut_id
           left join narrations n on n.id = r.narration_id
           where r.id = $1"#,
        id
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    source_id
        .map(Accepted::OfVideo)
        .or(render.story_id.map(Accepted::OfStory))
        .ok_or(ShortsError::NotFound)
}

/// The file of a rendered short.
pub async fn open(
    db: &PgPool,
    store: &dyn ObjectStore,
    organisation_id: Uuid,
    id: Uuid,
    part: Part,
) -> Result<Object, ShortsError> {
    let id = sqlx::query_scalar!(
        "select id from short_renders
         where organisation_id = $1 and id = $2 and num_nonnulls(cut_id, narration_id, story_id) = 1
           and size_bytes is not null",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ShortsError::NotFound)?;
    Ok(store.get(&key(id), part).await?)
}

/// Deletes the shorts that belong to no cut any more, and their files;
/// returns how many.
pub async fn delete_dropped(db: &PgPool, store: &dyn ObjectStore) -> Result<usize, sqlx::Error> {
    // Also those without a size: an upload may have been cut short.
    let dropped = sqlx::query_scalar!(
        "select id from short_renders where num_nonnulls(cut_id, narration_id, story_id) = 0"
    )
    .fetch_all(db)
    .await?;
    let gone = delete_files(store, dropped.into_iter().map(|id| (id, key(id)))).await;
    sqlx::query!("delete from short_renders where id = any($1)", &gone)
        .execute(db)
        .await?;
    Ok(gone.len())
}
