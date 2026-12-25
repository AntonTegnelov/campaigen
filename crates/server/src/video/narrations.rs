//! What people say over a part of a video. The script is written first, so
//! it is known to fit before anybody records it.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::types::Json;
use ts_rs::TS;
use uuid::Uuid;

use super::guides::{self, GuideLine, NarrationGuide};
use super::previews::{self, NarrationPreview};
use super::shorts::{self, ShortRender, VideoShort};
use super::takes::{self, NarrationTake};
use crate::text::{Body, Name};

/// How long the part a narration is spoken over can be.
const PART_MS: std::ops::RangeInclusive<i64> = 3_000..=240_000;

/// How long a character of a script takes to say, spaces included: about
/// 150 words a minute.
const CHARACTER_MS: i64 = 67;

/// The breath between two lines.
const PAUSE_MS: i64 = 400;

/// A thought of a script, said in one breath or a few.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ScriptLine {
    pub text: String,
    /// About how long it takes to say at an ordinary pace.
    #[ts(type = "number")]
    pub spoken_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Narration {
    pub id: Uuid,
    pub title: String,
    /// The part of the video it is spoken over.
    #[ts(type = "number")]
    pub from_ms: i64,
    #[ts(type = "number")]
    pub to_ms: i64,
    pub lines: Vec<ScriptLine>,
    /// About how long the script takes to say, with a breath between lines.
    #[ts(type = "number")]
    pub spoken_ms: i64,
    /// How much of the part is left over then; negative when the script is
    /// too long for it.
    #[ts(type = "number")]
    pub spare_ms: i64,
    /// The script read aloud; null when nobody asked since it changed.
    pub guide: Option<NarrationGuide>,
    /// The part as a small silent video; null when nobody asked since the
    /// part changed.
    pub preview: Option<NarrationPreview>,
    /// Latest first.
    pub takes: Vec<NarrationTake>,
    /// The finished video with the take that was used over it.
    pub video: Option<VideoShort>,
    /// The one it is being made into, or could not be.
    pub rendering: Option<ShortRender>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NarrationInput {
    #[ts(as = "String")]
    pub title: Name,
    #[ts(type = "number")]
    pub from_ms: i64,
    #[ts(type = "number")]
    pub to_ms: i64,
    /// One line per thought; blank lines are left out.
    #[ts(as = "String")]
    pub script: Body,
}

#[derive(Debug, thiserror::Error)]
pub enum NarrationsError {
    #[error("not found")]
    NotFound,
    #[error("a narration is spoken over 3 seconds to 4 minutes of the video, within its length")]
    InvalidPart,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The lines of a script, without the blank ones.
pub(super) fn lines(script: &str) -> impl Iterator<Item = &str> {
    script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

fn script_line(text: &str) -> ScriptLine {
    let characters = i64::try_from(text.chars().count()).expect("a script is short");
    ScriptLine {
        text: text.to_owned(),
        spoken_ms: characters * CHARACTER_MS,
    }
}

/// About how long the lines take to say one after the other.
fn spoken_ms(lines: &[ScriptLine]) -> i64 {
    let pauses = i64::try_from(lines.len().saturating_sub(1)).expect("a script is short");
    lines.iter().map(|line| line.spoken_ms).sum::<i64>() + pauses * PAUSE_MS
}

/// The lines of a script, and about how long they take to say.
pub(super) fn estimate(script: &str) -> (Vec<ScriptLine>, i64) {
    let lines: Vec<ScriptLine> = lines(script).map(script_line).collect();
    let spoken_ms = spoken_ms(&lines);
    (lines, spoken_ms)
}

/// The narrations of a video, in the order they were added.
pub async fn of_source(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<Vec<Narration>, NarrationsError> {
    source_length(db, organisation_id, source_id).await?;
    let rows = sqlx::query!(
        r#"select n.id, n.title, n.from_ms, n.to_ms, n.script, g.language as "language?",
                  g.lines as "guide_lines?: Json<Vec<GuideLine>>", j.status as "job?",
                  j.failure as "failure?"
           from narrations n
           left join narration_guides g on g.narration_id = n.id
           left join lateral (select status, failure from worker_jobs
                              where narration_id = n.id and work->>'kind' = 'speak'
                              order by created_at desc limit 1) j on true
           where n.source_id = $1 order by n.created_at, n.id"#,
        source_id
    )
    .fetch_all(db)
    .await?;
    let mut renders = shorts::of_source(db, source_id).await?;
    let mut narrations = Vec::new();
    for row in rows {
        let (lines, spoken_ms) = estimate(&row.script);
        let part_ms = row.to_ms - row.from_ms;
        let guide = row.language.zip(row.guide_lines.map(|Json(lines)| lines));
        let renders = renders.remove(&row.id).unwrap_or_default();
        narrations.push(Narration {
            video: renders.finished,
            rendering: renders.unfinished,
            guide: guides::state(row.job.as_deref(), row.failure, guide, part_ms),
            preview: previews::of_narration(&mut *db.acquire().await?, row.id).await?,
            takes: takes::of_narration(db, row.id, &row.script).await?,
            id: row.id,
            title: row.title,
            from_ms: row.from_ms,
            to_ms: row.to_ms,
            lines,
            spoken_ms,
            spare_ms: part_ms - spoken_ms,
        });
    }
    Ok(narrations)
}

/// How long the organisation's video is.
async fn source_length(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<i64, NarrationsError> {
    sqlx::query_scalar!(
        "select duration_ms from video_sources where organisation_id = $1 and id = $2",
        organisation_id,
        source_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(NarrationsError::NotFound)
}

/// Whether a narration can be spoken over this part of a video that long.
fn is_part(input: &NarrationInput, duration_ms: i64) -> bool {
    input.from_ms >= 0
        && input.to_ms <= duration_ms
        && PART_MS.contains(&input.to_ms.saturating_sub(input.from_ms))
}

pub async fn add(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
    input: &NarrationInput,
) -> Result<(), NarrationsError> {
    if !is_part(input, source_length(db, organisation_id, source_id).await?) {
        return Err(NarrationsError::InvalidPart);
    }
    sqlx::query!(
        "insert into narrations (organisation_id, source_id, title, from_ms, to_ms, script)
         values ($1, $2, $3, $4, $5, $6)",
        organisation_id,
        source_id,
        input.title.as_str(),
        input.from_ms,
        input.to_ms,
        input.script.as_str()
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Changes a narration; returns its video. A script that changed has to be
/// read aloud again, and one over another part needs another preview.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &NarrationInput,
) -> Result<Uuid, NarrationsError> {
    let mut tx = db.begin().await?;
    let narration = sqlx::query!(
        "select n.source_id, n.script, n.from_ms, n.to_ms, s.duration_ms
         from narrations n join video_sources s on s.id = n.source_id
         where n.organisation_id = $1 and n.id = $2
         for no key update of n",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(NarrationsError::NotFound)?;
    if !is_part(input, narration.duration_ms) {
        return Err(NarrationsError::InvalidPart);
    }
    if !lines(&narration.script).eq(lines(input.script.as_str())) {
        guides::forget(&mut tx, id).await?;
    }
    if (input.from_ms, input.to_ms) != (narration.from_ms, narration.to_ms) {
        previews::forget(&mut tx, id).await?;
    }
    sqlx::query!(
        "update narrations
         set title = $2, from_ms = $3, to_ms = $4, script = $5,
             from_story = from_story and script = $5
         where id = $1",
        id,
        input.title.as_str(),
        input.from_ms,
        input.to_ms,
        input.script.as_str()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(narration.source_id)
}

/// Deletes a narration; returns its video.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, NarrationsError> {
    sqlx::query_scalar!(
        "delete from narrations where organisation_id = $1 and id = $2 returning source_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(NarrationsError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_takes_its_letters_and_a_breath_between_lines_to_say() {
        let script = "One two three four.\n\n  Five six seven.  \n";

        let (lines, spoken_ms) = estimate(script);

        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["One two three four.", "Five six seven."]
        );
        assert_eq!(spoken_ms, (19 + 15) * CHARACTER_MS + PAUSE_MS);
    }
}
