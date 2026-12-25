//! What happens in a story's footage. A language model reads what is said
//! and looks at the frames of each video, a window at a time, and notes the
//! moments that show the story. A member strikes out what is not to be
//! used. Its answers are checked here, not trusted.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use super::stories::{self, StoriesError};
use crate::agents::AgentError;
use crate::clips::checks::{HeardLine, SeenFrame};
use crate::text::Note;

/// How many frames are looked at in one question.
const WINDOW_FRAMES: i64 = 60;

/// How often the server looks for searches that wait.
const CHECK_PERIOD: Duration = Duration::from_secs(5);

/// What a story is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryBrief {
    pub brand: String,
    pub title: String,
    /// What was done and why, in the words of who did it.
    pub account: String,
    pub length_ms: i64,
}

/// A part of one of the story's videos, with moments from its start.
#[derive(Debug, Clone, Copy)]
pub struct FootageWindow<'a> {
    pub video: &'a str,
    pub from_ms: i64,
    pub to_ms: i64,
    pub lines: &'a [HeardLine],
    pub frames: &'a [SeenFrame],
}

/// A stretch of footage that shows something of the story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotedMoment {
    pub from_ms: i64,
    pub to_ms: i64,
    pub what: String,
    /// How telling it is, from 1 to 3.
    pub worth: i32,
}

pub type MomentsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<NotedMoment>, AgentError>> + Send + 'a>>;

pub trait FootageReader: Send + Sync {
    /// The moments of the window that show something of the story, in order;
    /// none when none do.
    fn note<'a>(&'a self, brief: &'a StoryBrief, window: FootageWindow<'a>) -> MomentsFuture<'a>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct StoryMoment {
    pub id: Uuid,
    pub video_id: Uuid,
    #[ts(type = "number")]
    pub from_ms: i64,
    #[ts(type = "number")]
    pub to_ms: i64,
    pub what: String,
    pub worth: i32,
    /// Whether a member said it is not to be used.
    pub struck: bool,
    /// When the frame that shows it best is from.
    #[ts(type = "number | null")]
    pub frame_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum MomentSearchState {
    /// Nobody asked, or videos were added since.
    Unread,
    Working,
    Finished,
    Stopped {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct MomentBoard {
    pub state: MomentSearchState,
    /// How much of all the footage was gone through.
    #[ts(type = "number")]
    pub read_ms: i64,
    #[ts(type = "number")]
    pub footage_ms: i64,
    /// How much of it the language model declined to look at.
    #[ts(type = "number")]
    pub skipped_ms: i64,
    /// In the order of the videos and of time.
    pub moments: Vec<StoryMoment>,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[ts(export)]
pub struct MomentDecision {
    pub struck: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum MomentsError {
    #[error("not found")]
    NotFound,
    #[error("this server has no language model to look through footage with")]
    NoReader,
    #[error("the story's videos have to be looked at and transcribed first")]
    NotReady,
    #[error("the footage is being gone through")]
    AlreadyWorking,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl From<StoriesError> for MomentsError {
    fn from(error: StoriesError) -> Self {
        match error {
            StoriesError::Database(error) => Self::Database(error),
            StoriesError::NotFound | StoriesError::InvalidLength | StoriesError::InvalidVideos => {
                Self::NotFound
            }
        }
    }
}

/// Has the story's footage gone through: on from where that stopped or what
/// was added since, or all of it anew, without the moments noted before,
/// when all of it was.
pub async fn search(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
) -> Result<(), MomentsError> {
    if !stories::find(db, organisation_id, story_id).await?.ready {
        return Err(MomentsError::NotReady);
    }
    let mut tx = db.begin().await?;
    let asked = sqlx::query!(
        "insert into story_searches (story_id) values ($1)
         on conflict (story_id) do update
         set status = 'waiting', failure = null, asked_at = now()
         where story_searches.status <> 'waiting'",
        story_id
    )
    .execute(&mut *tx)
    .await?;
    if asked.rows_affected() == 0 {
        return Err(MomentsError::AlreadyWorking);
    }
    let unread = sqlx::query_scalar!(
        r#"select exists (select 1 from story_videos v
                          join video_sources s on s.id = v.source_id
                          where v.story_id = $1 and v.read_ms < s.duration_ms) as "unread!""#,
        story_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !unread {
        sqlx::query!("delete from story_moments where story_id = $1", story_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            "update story_videos set read_ms = 0, skipped_ms = 0 where story_id = $1",
            story_id
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The moments noted in a story's footage, and how far that has come.
pub async fn board(
    db: &PgPool,
    organisation_id: Uuid,
    story_id: Uuid,
) -> Result<MomentBoard, MomentsError> {
    let search = sqlx::query!(
        r#"select q.status as "status?", q.failure as "failure?",
                  coalesce(sum(least(v.read_ms, s.duration_ms)), 0)::bigint as "read_ms!",
                  coalesce(sum(v.skipped_ms), 0)::bigint as "skipped_ms!",
                  coalesce(sum(s.duration_ms), 0)::bigint as "footage_ms!"
           from stories y
           left join story_searches q on q.story_id = y.id
           left join story_videos v on v.story_id = y.id
           left join video_sources s on s.id = v.source_id
           where y.organisation_id = $1 and y.id = $2
           group by q.status, q.failure"#,
        organisation_id,
        story_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(MomentsError::NotFound)?;
    let moments = sqlx::query_as!(
        StoryMoment,
        r#"select m.id, m.source_id as video_id, m.from_ms, m.to_ms, m.what, m.worth, m.struck,
                  f.at_ms as "frame_at_ms?"
           from story_moments m
           join story_videos v on v.story_id = m.story_id and v.source_id = m.source_id
           left join lateral (select at_ms from source_frames
                              where source_id = m.source_id
                              order by abs(at_ms - (m.from_ms + m.to_ms) / 2), at_ms
                              limit 1) f on true
           where m.story_id = $1
           order by v.position, m.from_ms, m.id"#,
        story_id
    )
    .fetch_all(db)
    .await?;
    let state = match (search.status.as_deref(), search.failure) {
        (Some("waiting"), _) => MomentSearchState::Working,
        // Also where the video it stopped in was taken out since.
        (Some(_), _) if search.read_ms == search.footage_ms => MomentSearchState::Finished,
        (_, Some(reason)) => MomentSearchState::Stopped { reason },
        _ => MomentSearchState::Unread,
    };
    Ok(MomentBoard {
        state,
        read_ms: search.read_ms,
        footage_ms: search.footage_ms,
        skipped_ms: search.skipped_ms,
        moments,
    })
}

/// Strikes a moment out, or takes that back; returns its story.
pub async fn decide(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    decision: MomentDecision,
) -> Result<Uuid, MomentsError> {
    sqlx::query_scalar!(
        "update story_moments m set struck = $3 from stories y
         where y.id = m.story_id and y.organisation_id = $1 and m.id = $2
         returning m.story_id",
        organisation_id,
        id,
        decision.struck
    )
    .fetch_optional(db)
    .await?
    .ok_or(MomentsError::NotFound)
}

/// A frame of one of the organisation's videos, as a JPEG.
pub async fn frame(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
    at_ms: i64,
) -> Result<Vec<u8>, MomentsError> {
    sqlx::query_scalar!(
        "select f.jpeg from source_frames f join video_sources s on s.id = f.source_id
         where s.organisation_id = $1 and s.id = $2 and f.at_ms = $3",
        organisation_id,
        source_id,
        at_ms
    )
    .fetch_optional(db)
    .await?
    .ok_or(MomentsError::NotFound)
}

/// The next window of a search that waits.
struct Waiting {
    story_id: Uuid,
    brief: StoryBrief,
    /// The first video that was not gone through to its end.
    video: Option<Unread>,
}

struct Unread {
    source_id: Uuid,
    name: String,
    read_ms: i64,
    until_ms: i64,
}

/// Goes through the footage of every search that waits, window by window.
/// One the reader fails at is stopped with the reason, until a member asks
/// again; a window it declines to look at is skipped. Returns how many
/// moments were noted.
///
/// # Errors
///
/// Fails when the database does; the searches then go on the next time.
pub async fn work_on_searches(
    db: &PgPool,
    reader: &dyn FootageReader,
) -> Result<usize, sqlx::Error> {
    let mut noted = 0;
    while let Some(waiting) = next_waiting(db).await? {
        if let Some(video) = &waiting.video {
            noted += read_window(db, reader, &waiting, video).await?;
        } else {
            sqlx::query!(
                "update story_searches set status = 'finished'
                 where story_id = $1 and status = 'waiting'",
                waiting.story_id
            )
            .execute(db)
            .await?;
        }
    }
    Ok(noted)
}

async fn next_waiting(db: &PgPool) -> Result<Option<Waiting>, sqlx::Error> {
    // A video that was added since and is not looked at or transcribed yet is
    // left for the next time a member asks.
    let row = sqlx::query!(
        r#"select y.id, y.title, y.account, y.length_ms,
                  coalesce((select b.name from story_videos v
                            join video_sources s on s.id = v.source_id
                            join brands b on b.id = s.brand_id
                            where v.story_id = y.id limit 1), '') as "brand!",
                  n.source_id as "source_id?", n.name as "name?", n.read_ms as "read_ms?",
                  n.until_ms as "until_ms?"
           from story_searches q
           join stories y on y.id = q.story_id
           left join lateral (select v.source_id, s.name, v.read_ms,
                                     least(v.read_ms + l.every_ms * $1, s.duration_ms) as until_ms
                              from story_videos v
                              join video_sources s on s.id = v.source_id
                              join source_looks l
                                on l.source_id = s.id and l.finished_at is not null
                              left join transcripts t on t.source_id = s.id
                              where v.story_id = y.id and v.read_ms < s.duration_ms
                                and (not s.has_sound or t.finished_at is not null)
                              order by v.position limit 1) n on true
           where q.status = 'waiting'
           order by q.asked_at limit 1"#,
        WINDOW_FRAMES
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| Waiting {
        story_id: row.id,
        video: row
            .source_id
            .zip(row.name)
            .zip(row.read_ms.zip(row.until_ms))
            .map(|((source_id, name), (read_ms, until_ms))| Unread {
                source_id,
                name,
                read_ms,
                until_ms,
            }),
        brief: StoryBrief {
            brand: row.brand,
            title: row.title,
            account: row.account,
            length_ms: row.length_ms,
        },
    }))
}

/// Has the reader look at a window and keeps what it noted, in one
/// transaction with how far the video was gone through.
async fn read_window(
    db: &PgPool,
    reader: &dyn FootageReader,
    waiting: &Waiting,
    video: &Unread,
) -> Result<usize, sqlx::Error> {
    let lines = sqlx::query_as!(
        HeardLine,
        "select from_ms, text from transcript_lines
         where source_id = $1 and from_ms >= $2 and from_ms < $3 order by from_ms, position",
        video.source_id,
        video.read_ms,
        video.until_ms
    )
    .fetch_all(db)
    .await?;
    let frames = sqlx::query_as!(
        SeenFrame,
        "select at_ms, jpeg from source_frames
         where source_id = $1 and at_ms >= $2 and at_ms < $3 order by at_ms",
        video.source_id,
        video.read_ms,
        video.until_ms
    )
    .fetch_all(db)
    .await?;
    let window = FootageWindow {
        video: &video.name,
        from_ms: video.read_ms,
        to_ms: video.until_ms,
        lines: &lines,
        frames: &frames,
    };
    let mut skipped_ms = 0;
    let noted = if lines.is_empty() && frames.is_empty() {
        Vec::new()
    } else {
        match reader.note(&waiting.brief, window).await {
            Ok(noted) => noted,
            Err(AgentError::Refused) => {
                tracing::warn!(story = %waiting.story_id, from = video.read_ms, "a window was declined");
                skipped_ms = video.until_ms - video.read_ms;
                Vec::new()
            }
            Err(error) => {
                tracing::warn!(story = %waiting.story_id, %error, "going through footage failed");
                sqlx::query!(
                    "update story_searches set status = 'stopped', failure = $2
                     where story_id = $1 and status = 'waiting'",
                    waiting.story_id,
                    error.to_string()
                )
                .execute(db)
                .await?;
                return Ok(0);
            }
        }
    };
    let mut tx = db.begin().await?;
    // Only while it stands where it was read, so a window looked at twice at
    // once counts once.
    let moved = sqlx::query!(
        "update story_videos set read_ms = $4, skipped_ms = skipped_ms + $5
         where story_id = $1 and source_id = $2 and read_ms = $3",
        waiting.story_id,
        video.source_id,
        video.read_ms,
        video.until_ms,
        skipped_ms
    )
    .execute(&mut *tx)
    .await?;
    if moved.rows_affected() == 0 {
        return Ok(0);
    }
    let mut kept = 0;
    for moment in noted {
        let Some(what) = usable(&moment, window) else {
            tracing::info!(story = %waiting.story_id, ?moment, "a moment that cannot be was dropped");
            continue;
        };
        sqlx::query!(
            "insert into story_moments (story_id, source_id, from_ms, to_ms, what, worth)
             values ($1, $2, $3, $4, $5, $6)",
            waiting.story_id,
            video.source_id,
            moment.from_ms,
            moment.to_ms.min(video.until_ms),
            what.as_str(),
            moment.worth
        )
        .execute(&mut *tx)
        .await?;
        kept += 1;
    }
    tx.commit().await?;
    Ok(kept)
}

/// What a moment shows, if it starts within the window, ends after that and
/// is worth something. One that goes on past the window ends with it.
fn usable(moment: &NotedMoment, window: FootageWindow<'_>) -> Option<Note> {
    let within = (window.from_ms..window.to_ms).contains(&moment.from_ms)
        && moment.to_ms > moment.from_ms
        && (1..=3).contains(&moment.worth);
    Note::parse(&moment.what)
        .ok()
        .filter(|what| within && !what.as_str().is_empty())
}

/// Works on the searches that wait, for as long as the server runs.
pub async fn keep_searching(db: PgPool, reader: Arc<dyn FootageReader>) {
    let mut ticks = tokio::time::interval(CHECK_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match work_on_searches(&db, reader.as_ref()).await {
            Ok(0) => {}
            Ok(moments) => tracing::info!(moments, "moments of stories were noted"),
            Err(error) => tracing::error!(%error, "going through footage failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_lies_in_its_window_and_says_what_it_shows() {
        let window = FootageWindow {
            video: "Spell",
            from_ms: 10_000,
            to_ms: 20_000,
            lines: &[],
            frames: &[],
        };
        let moment = |from_ms, to_ms, what: &str, worth| NotedMoment {
            from_ms,
            to_ms,
            what: what.to_owned(),
            worth,
        };

        assert!(
            usable(
                &moment(10_000, 25_000, "The spell kills everyone.", 3),
                window
            )
            .is_some()
        );
        for wrong in [
            moment(9_000, 12_000, "Before it.", 2),
            moment(20_000, 21_000, "After it.", 2),
            moment(12_000, 12_000, "No time at all.", 2),
            moment(12_000, 13_000, " ", 2),
            moment(12_000, 13_000, "Worth too much.", 4),
        ] {
            assert!(usable(&wrong, window).is_none(), "{wrong:?}");
        }
    }
}
