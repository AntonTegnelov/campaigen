//! Correcting what a transcriber misheard. A member writes a line of the
//! transcript as it should be; words that stay keep their times, and the
//! others share the time of those they replace.

use campaigen_worker_api::alignment::corrected;
use campaigen_worker_api::{MAX_WORD_CHARS, Word};
use serde::Deserialize;
use sqlx::PgPool;
use sqlx::types::Json;
use ts_rs::TS;
use uuid::Uuid;

use super::transcripts::TranscriptLine;

/// How many words a line may be corrected to.
const MAX_WORDS: usize = 60;

/// A line of a transcript as it should be.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct LineCorrection {
    /// Names the line, with `position`.
    #[ts(type = "number")]
    pub from_ms: i64,
    pub position: i32,
    /// How the line read when the member began to correct it.
    pub was: String,
    /// Nothing, when nobody says anything there.
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CorrectionsError {
    #[error("not found")]
    NotFound,
    /// Another member corrected it, or the video was transcribed anew.
    #[error("the line changed meanwhile")]
    Changed,
    #[error("a line has at most 60 words, and a word 100 letters")]
    TooLong,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Corrects a line of a video's transcript, and returns it. One without
/// words is deleted.
pub async fn correct(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
    correction: &LineCorrection,
) -> Result<Option<TranscriptLine>, CorrectionsError> {
    let wanted: Vec<&str> = correction
        .text
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let too_long = |word: &&str| word.chars().count() > MAX_WORD_CHARS;
    if wanted.len() > MAX_WORDS || wanted.iter().any(too_long) {
        return Err(CorrectionsError::TooLong);
    }
    let mut tx = db.begin().await?;
    let heard = sqlx::query!(
        r#"select l.text, l.words as "words: Json<Vec<Word>>"
           from transcript_lines l join video_sources s on s.id = l.source_id
           where s.organisation_id = $1 and s.id = $2 and l.from_ms = $3 and l.position = $4
           for update of l"#,
        organisation_id,
        source_id,
        correction.from_ms,
        correction.position
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(CorrectionsError::NotFound)?;
    if heard.text != correction.was {
        return Err(CorrectionsError::Changed);
    }
    let line = if wanted.is_empty() {
        sqlx::query!(
            "delete from transcript_lines where source_id = $1 and from_ms = $2 and position = $3",
            source_id,
            correction.from_ms,
            correction.position
        )
        .execute(&mut *tx)
        .await?;
        None
    } else {
        let line = sqlx::query_as!(
            TranscriptLine,
            "update transcript_lines set text = $4, words = $5
             where source_id = $1 and from_ms = $2 and position = $3
             returning from_ms, position, to_ms, text",
            source_id,
            correction.from_ms,
            correction.position,
            wanted.join(" "),
            Json(corrected(&heard.words, &wanted)) as _
        )
        .fetch_one(&mut *tx)
        .await?;
        Some(line)
    };
    tx.commit().await?;
    Ok(line)
}

/// The lines that are said, at least in part, in a cut.
pub async fn lines_of_cut(
    db: &PgPool,
    organisation_id: Uuid,
    cut_id: Uuid,
) -> Result<Vec<TranscriptLine>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptLine,
        "select l.from_ms, l.position, l.to_ms, l.text
         from video_cuts c
         join transcript_lines l
           on l.source_id = c.source_id and l.from_ms < c.to_ms and l.to_ms > c.from_ms
         where c.organisation_id = $1 and c.id = $2
         order by l.from_ms, l.position",
        organisation_id,
        cut_id
    )
    .fetch_all(db)
    .await
}
