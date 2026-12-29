//! The parts of a video that become shorts. A language model reads the
//! transcript and proposes them; a member adjusts, approves or declines
//! each. Its answer is checked here, not trusted.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use campaigen_worker_api::Word;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::types::Json;
use ts_rs::TS;
use uuid::Uuid;

use super::shorts::{self, ShortRender, VideoShort};
use super::stills;
use crate::agents::AgentError;
use crate::text::{Name, Note};

/// How long a proposed cut is.
const PROPOSED_MS: std::ops::RangeInclusive<i64> = 15_000..=60_000;

/// How long a member can make one. Shorts are at most three minutes.
const ALLOWED_MS: std::ops::RangeInclusive<i64> = 3_000..=180_000;

/// How much of a video is read at a time.
const WINDOW_MS: i64 = 15 * 60_000;

/// How much of what was read before is read again, so a moment on the seam
/// of two windows is read whole.
const OVERLAP_MS: i64 = 90_000;

/// How often the server looks for searches that wait.
const CHECK_PERIOD: Duration = Duration::from_secs(5);

/// A line of a transcript, as a [`CutFinder`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaidLine {
    pub from_ms: i64,
    pub to_ms: i64,
    pub text: String,
    /// Whether it is in a cut there is, also a declined one.
    pub taken: bool,
}

/// A window of a video's transcript to find cuts in.
#[derive(Debug, Clone, Copy)]
pub struct CutRequest<'a> {
    pub brand: &'a str,
    pub video: &'a str,
    pub lines: &'a [SaidLine],
}

/// A cut from the start of one line to the end of another, by their places
/// in the request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FoundCut {
    pub first_line: usize,
    pub last_line: usize,
    pub title: String,
    pub why: String,
}

pub type CutsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<FoundCut>, AgentError>> + Send + 'a>>;

pub trait CutFinder: Send + Sync {
    /// The parts of the window that work as shorts by themselves, best
    /// first; none when there are none.
    fn find<'a>(&'a self, request: CutRequest<'a>) -> CutsFuture<'a>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CutStatus {
    Proposed,
    Approved,
    Declined,
}

impl CutStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Approved => "approved",
            Self::Declined => "declined",
        }
    }

    fn stored(raw: &str) -> Self {
        match raw {
            "proposed" => Self::Proposed,
            "approved" => Self::Approved,
            "declined" => Self::Declined,
            other => unreachable!("the table allows no cut status {other}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct VideoCut {
    pub id: Uuid,
    #[ts(type = "number")]
    pub from_ms: i64,
    #[ts(type = "number")]
    pub to_ms: i64,
    pub title: String,
    pub why: String,
    pub status: CutStatus,
    /// What is said in it.
    pub text: String,
    /// Where its still frame is from; null until a worker has taken one of
    /// the cut as it is now.
    #[ts(type = "number | null")]
    pub still_at_ms: Option<i64>,
    /// The finished short it was rendered as.
    pub short: Option<VideoShort>,
    /// The short it is being rendered as, or could not be.
    pub rendering: Option<ShortRender>,
}

/// How far the search for a video's cuts has come.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CutSearch {
    /// How much of the video was read.
    #[ts(type = "number")]
    pub done_ms: i64,
    /// How much of it the language model declined to read.
    #[ts(type = "number")]
    pub skipped_ms: i64,
    pub state: CutSearchState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum CutSearchState {
    Working,
    Finished,
    Stopped { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CutBoard {
    /// Null when nobody asked for cuts.
    pub search: Option<CutSearch>,
    /// In the order they are in the video.
    pub cuts: Vec<VideoCut>,
    /// Why the stills that lack could not be taken, when that failed last.
    pub stills_failure: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CutInput {
    #[ts(as = "String")]
    pub title: Name,
    /// Moved to where the nearest word starts.
    #[ts(type = "number")]
    pub from_ms: i64,
    /// Moved to where the nearest word ends.
    #[ts(type = "number")]
    pub to_ms: i64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CutDecision {
    pub status: CutStatus,
}

#[derive(Debug, thiserror::Error)]
pub enum CutsError {
    #[error("not found")]
    NotFound,
    #[error("the video has to be transcribed first")]
    NoTranscript,
    #[error("this server has no language model to find cuts with")]
    NoFinder,
    #[error("a short is between 3 seconds and 3 minutes long, and ends after it starts")]
    InvalidLength,
    #[error("the cuts are being looked for")]
    AlreadyWorking,
    /// Only a cut nobody has decided on can be changed.
    #[error("the cut was approved or declined")]
    Decided,
    /// The short of an approved cut goes with the approval.
    #[error("the cut's short was accepted")]
    ShortAccepted,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has the video's transcript searched for cuts: on from where a search
/// stopped, or from the start again. Cuts there are stay.
pub async fn search(db: &PgPool, organisation_id: Uuid, source_id: Uuid) -> Result<(), CutsError> {
    let source = sqlx::query!(
        r#"select t.finished_at is not null as "transcribed!"
           from video_sources s left join transcripts t on t.source_id = s.id
           where s.organisation_id = $1 and s.id = $2"#,
        organisation_id,
        source_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(CutsError::NotFound)?;
    if !source.transcribed {
        return Err(CutsError::NoTranscript);
    }
    let asked = sqlx::query!(
        "insert into cut_searches (source_id) values ($1)
         on conflict (source_id) do update
         set done_ms = case when cut_searches.status = 'stopped' then cut_searches.done_ms
                            else 0 end,
             skipped_ms = case when cut_searches.status = 'stopped'
                               then cut_searches.skipped_ms else 0 end,
             status = 'waiting', failure = null, asked_at = now()
         where cut_searches.status <> 'waiting'",
        source_id
    )
    .execute(db)
    .await?;
    if asked.rows_affected() == 0 {
        return Err(CutsError::AlreadyWorking);
    }
    Ok(())
}

/// The video's cuts and the search for them.
pub async fn board(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<CutBoard, CutsError> {
    let search = sqlx::query!(
        r#"select c.done_ms as "done_ms?", c.skipped_ms as "skipped_ms?", c.status as "status?", c.failure as "failure?"
           from video_sources s left join cut_searches c on c.source_id = s.id
           where s.organisation_id = $1 and s.id = $2"#,
        organisation_id,
        source_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(CutsError::NotFound)?;
    let cuts = sqlx::query!(
        r#"select c.id, c.from_ms, c.to_ms, c.title, c.why, c.status, s.at_ms as "still_at_ms?",
                  coalesce((select string_agg(w->>'text', ' ' order by (w->>'from_ms')::bigint, i)
                            from transcript_lines l,
                                 jsonb_array_elements(l.words) with ordinality as said (w, i)
                            where l.source_id = c.source_id
                              and l.from_ms < c.to_ms and l.to_ms > c.from_ms
                              and ((w->>'from_ms')::bigint + (w->>'to_ms')::bigint) / 2
                                  between c.from_ms and c.to_ms), '') as "text!"
           from video_cuts c
           left join cut_stills s
             on s.cut_id = c.id and s.at_ms = (c.from_ms + c.to_ms) / 2
           where c.source_id = $1
           order by c.from_ms, c.id"#,
        source_id
    )
    .fetch_all(db)
    .await?;
    let stills_failure = sqlx::query_scalar!(
        "select failure from worker_jobs
         where source_id = $1 and work->>'kind' = 'stills'
         order by created_at desc limit 1",
        source_id
    )
    .fetch_optional(db)
    .await?
    .flatten();
    let mut shorts = shorts::of_source(db, source_id).await?;
    let lacks_stills = cuts
        .iter()
        .any(|cut| cut.still_at_ms.is_none() && cut.status != "declined");
    Ok(CutBoard {
        stills_failure: stills_failure.filter(|_| lacks_stills),
        search: search.status.zip(search.done_ms).map(|(status, done_ms)| {
            let state = match (status.as_str(), search.failure) {
                ("waiting", _) => CutSearchState::Working,
                ("finished", _) => CutSearchState::Finished,
                (_, Some(reason)) => CutSearchState::Stopped { reason },
                (other, None) => unreachable!("a search {other} without a reason"),
            };
            CutSearch {
                done_ms,
                skipped_ms: search.skipped_ms.unwrap_or_default(),
                state,
            }
        }),
        cuts: cuts
            .into_iter()
            .map(|row| {
                let shorts = shorts.remove(&row.id).unwrap_or_default();
                VideoCut {
                    short: shorts.finished,
                    rendering: shorts.unfinished,
                    id: row.id,
                    from_ms: row.from_ms,
                    to_ms: row.to_ms,
                    title: row.title,
                    why: row.why,
                    status: CutStatus::stored(&row.status),
                    text: row.text,
                    still_at_ms: row.still_at_ms,
                }
            })
            .collect(),
    })
}

/// Changes the title and ends of a cut nobody has decided on; the ends move
/// to the nearest words. Returns its video.
///
/// # Panics
///
/// Never: words are said within their video.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &CutInput,
) -> Result<Uuid, CutsError> {
    let cut = sqlx::query!(
        r#"select c.source_id, t.finished_at is not null as "transcribed!"
           from video_cuts c left join transcripts t on t.source_id = c.source_id
           where c.organisation_id = $1 and c.id = $2"#,
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(CutsError::NotFound)?;
    if !cut.transcribed {
        return Err(CutsError::NoTranscript);
    }
    let source_id = cut.source_id;
    let words: Vec<Word> = sqlx::query_scalar!(
        r#"select words as "words: Json<Vec<Word>>" from transcript_lines
           where source_id = $1 order by from_ms, position"#,
        source_id
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .flat_map(|Json(words)| words)
    .collect();
    let nearest = |wanted: i64, end: fn(&Word) -> u64| {
        words
            .iter()
            .map(|word| i64::try_from(end(word)).expect("it is within the video"))
            .min_by_key(|moment| moment.abs_diff(wanted))
            .ok_or(CutsError::NoTranscript)
    };
    let from_ms = nearest(input.from_ms, |word| word.from_ms)?;
    let to_ms = nearest(input.to_ms, |word| word.to_ms)?;
    if !ALLOWED_MS.contains(&(to_ms - from_ms)) {
        return Err(CutsError::InvalidLength);
    }
    let mut tx = db.begin().await?;
    let changed = sqlx::query!(
        "update video_cuts set title = $2, from_ms = $3, to_ms = $4
         where id = $1 and status = 'proposed'",
        id,
        input.title.as_str(),
        from_ms,
        to_ms
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(CutsError::Decided);
    }
    stills::ask(&mut tx, organisation_id, source_id).await?;
    tx.commit().await?;
    Ok(source_id)
}

/// Approves or declines a cut on behalf of `user_id`, or takes either back;
/// returns its video.
pub async fn decide(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
    status: CutStatus,
) -> Result<Uuid, CutsError> {
    let decided_by = (status != CutStatus::Proposed).then_some(user_id);
    let mut tx = db.begin().await?;
    let source_id = sqlx::query_scalar!(
        "update video_cuts
         set status = $3, decided_by = $4,
             decided_at = case when $4::uuid is null then null else now() end
         where organisation_id = $1 and id = $2
         returning source_id",
        organisation_id,
        id,
        status.as_str(),
        decided_by
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(CutsError::NotFound)?;
    if status != CutStatus::Approved && !shorts::drop_for_cut(&mut tx, id).await? {
        return Err(CutsError::ShortAccepted);
    }
    // One that was declined when stills were taken has none.
    stills::ask(&mut tx, organisation_id, source_id).await?;
    tx.commit().await?;
    Ok(source_id)
}

/// A search that waits, with what its finder is told.
struct WaitingSearch {
    source_id: Uuid,
    organisation_id: Uuid,
    brand: String,
    video: String,
    duration_ms: i64,
    done_ms: i64,
}

/// Goes through every search that waits, window by window. One the finder
/// fails at is stopped with the reason, until a member asks again; a window
/// it declines to read is skipped, since it would decline it again. Returns
/// how many cuts were proposed.
///
/// # Errors
///
/// Fails when the database does; the searches then go on the next time.
pub async fn work_on_searches(db: &PgPool, finder: &dyn CutFinder) -> Result<usize, sqlx::Error> {
    let mut proposed = 0;
    while let Some(search) = sqlx::query_as!(
        WaitingSearch,
        "select c.source_id, s.organisation_id, b.name as brand, s.name as video, s.duration_ms,
                c.done_ms
         from cut_searches c
         join video_sources s on s.id = c.source_id
         join brands b on b.id = s.brand_id
         join transcripts t on t.source_id = s.id
         where c.status = 'waiting' and t.finished_at is not null
         order by c.asked_at limit 1"
    )
    .fetch_optional(db)
    .await?
    {
        proposed += read_window(db, finder, &search).await?;
    }
    Ok(proposed)
}

/// Reads the next window of the search and keeps the cuts found in it, in
/// one transaction with how far the search has come.
async fn read_window(
    db: &PgPool,
    finder: &dyn CutFinder,
    search: &WaitingSearch,
) -> Result<usize, sqlx::Error> {
    let until = search.done_ms + WINDOW_MS;
    let lines = sqlx::query_as!(
        SaidLine,
        r#"select l.from_ms, l.to_ms, l.text,
                  exists (select 1 from video_cuts c
                          where c.source_id = l.source_id and c.from_ms < l.to_ms
                            and c.to_ms > l.from_ms) as "taken!"
           from transcript_lines l
           where l.source_id = $1 and l.from_ms >= $2 and l.from_ms < $3
           order by l.from_ms, l.position"#,
        search.source_id,
        search.done_ms - OVERLAP_MS,
        until
    )
    .fetch_all(db)
    .await?;
    let mut skipped_ms = 0;
    let found = if lines.is_empty() {
        Vec::new()
    } else {
        let request = CutRequest {
            brand: &search.brand,
            video: &search.video,
            lines: &lines,
        };
        match finder.find(request).await {
            Ok(found) => found,
            Err(AgentError::Refused) => {
                tracing::warn!(source = %search.source_id, from = search.done_ms, "a window was declined");
                skipped_ms = until.min(search.duration_ms) - search.done_ms;
                Vec::new()
            }
            Err(error) => {
                tracing::warn!(source = %search.source_id, %error, "finding cuts failed");
                sqlx::query!(
                    "update cut_searches set status = 'stopped', failure = $2
                     where source_id = $1 and status = 'waiting'",
                    search.source_id,
                    error.to_string()
                )
                .execute(db)
                .await?;
                return Ok(0);
            }
        }
    };
    let mut tx = db.begin().await?;
    // Only while the search stands where it was read, so a window read
    // twice at once counts once.
    let moved = sqlx::query!(
        "update cut_searches
         set done_ms = $3, status = $4, skipped_ms = skipped_ms + $5
         where source_id = $1 and status = 'waiting' and done_ms = $2",
        search.source_id,
        search.done_ms,
        until.min(search.duration_ms),
        if until < search.duration_ms {
            "waiting"
        } else {
            "finished"
        },
        skipped_ms
    )
    .execute(&mut *tx)
    .await?;
    if moved.rows_affected() == 0 {
        return Ok(0);
    }
    let mut kept = 0;
    for cut in found {
        // What goes on past the window is read whole in the next one.
        if until < search.duration_ms && cut.last_line + 1 >= lines.len() {
            continue;
        }
        let Some((from_ms, to_ms, title, why)) = usable(&cut, &lines) else {
            tracing::info!(source = %search.source_id, ?cut, "a cut that cannot be was dropped");
            continue;
        };
        let inserted = sqlx::query!(
            "insert into video_cuts (organisation_id, source_id, from_ms, to_ms, title, why)
             select $1, $2, $3, $4, $5, $6
             where not exists (select 1 from video_cuts
                               where source_id = $2 and from_ms < $4 and to_ms > $3)",
            search.organisation_id,
            search.source_id,
            from_ms,
            to_ms,
            title.as_str(),
            why.as_str()
        )
        .execute(&mut *tx)
        .await?;
        kept += usize::try_from(inserted.rows_affected()).expect("at most one row");
    }
    stills::ask(&mut tx, search.organisation_id, search.source_id).await?;
    tx.commit().await?;
    Ok(kept)
}

/// The found cut's ends, title and reason, if its lines are among `lines`
/// and it is as long as a short is.
fn usable(cut: &FoundCut, lines: &[SaidLine]) -> Option<(i64, i64, Name, Note)> {
    let said = lines.get(cut.first_line..=cut.last_line)?;
    let from_ms = said.first()?.from_ms;
    let to_ms = said.last()?.to_ms;
    if !PROPOSED_MS.contains(&(to_ms - from_ms)) {
        return None;
    }
    Some((
        from_ms,
        to_ms,
        Name::parse(&cut.title).ok()?,
        Note::parse(&cut.why).ok()?,
    ))
}

/// Works on the searches that wait, for as long as the server runs.
pub async fn keep_searching(db: PgPool, finder: Arc<dyn CutFinder>) {
    let mut ticks = tokio::time::interval(CHECK_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match work_on_searches(&db, finder.as_ref()).await {
            Ok(0) => {}
            Ok(proposed) => tracing::info!(proposed, "cuts were proposed"),
            Err(error) => tracing::error!(%error, "looking for cuts failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<SaidLine> {
        // Ten lines of ten seconds each.
        (0..10)
            .map(|index| SaidLine {
                from_ms: index * 10_000,
                to_ms: (index + 1) * 10_000,
                text: format!("Line {index}."),
                taken: false,
            })
            .collect()
    }

    fn found(first_line: usize, last_line: usize, title: &str) -> FoundCut {
        FoundCut {
            first_line,
            last_line,
            title: title.to_owned(),
            why: "It tells a whole story.".to_owned(),
        }
    }

    #[test]
    fn a_cut_runs_from_its_first_line_to_the_end_of_its_last() {
        let (from_ms, to_ms, title, _) = usable(&found(2, 4, " A spell "), &lines()).unwrap();

        assert_eq!(
            (from_ms, to_ms, title.as_str()),
            (20_000, 50_000, "A spell")
        );
    }

    #[test]
    fn a_cut_that_cannot_be_is_not_usable() {
        for (first, last, title) in [
            (4, 2, "Backwards"),
            (8, 10, "Past the end"),
            (100, usize::MAX - 1, "Far past the end"),
            (3, 3, "Ten seconds"),
            (0, 6, "Seventy seconds"),
            (0, 2, " "),
        ] {
            assert!(
                usable(&found(first, last, title), &lines()).is_none(),
                "{title}"
            );
        }
    }
}
