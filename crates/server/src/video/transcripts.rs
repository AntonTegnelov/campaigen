//! What is said in the videos, with the time of every word. The worker that
//! has a video transcribes it in stretches; each is kept as it comes, so a
//! job that was interrupted goes on after the last one.

use campaigen_worker_api::{Word, Work};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::jobs;

/// How long nobody speaks before a new line starts.
const PAUSE_MS: u64 = 700;

/// How many words a line has at most.
const MAX_WORDS_PER_LINE: usize = 14;

/// How long a word can be. Longer ones are not speech.
const MAX_WORD_CHARS: usize = 200;

/// How many lines are read at once.
const LINES_PER_PAGE: i64 = 300;

/// The language spoken in a video: a code such as `en` or `sv`, or `auto`
/// for the transcriber to tell.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Language(String);

#[derive(Debug, thiserror::Error)]
#[error("a language is a code of two or three letters, or auto")]
pub struct InvalidLanguage;

impl TryFrom<String> for Language {
    type Error = InvalidLanguage;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let is_code =
            (2..=3).contains(&raw.len()) && raw.bytes().all(|byte| byte.is_ascii_lowercase());
        if is_code || raw == "auto" {
            Ok(Self(raw))
        } else {
            Err(InvalidLanguage)
        }
    }
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct TranscriptInput {
    #[ts(as = "String")]
    pub language: Language,
}

/// How far a video's transcript has come.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TranscriptSummary {
    pub language: String,
    /// How much of the video is transcribed.
    #[ts(type = "number")]
    pub done_ms: i64,
    pub state: TranscriptState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum TranscriptState {
    /// The worker is on it, or will be when it runs.
    Working,
    Finished,
    Stopped {
        reason: String,
    },
}

/// Something said, in one breath.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TranscriptLine {
    #[ts(type = "number")]
    pub from_ms: i64,
    #[ts(type = "number")]
    pub to_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TranscriptPage {
    pub lines: Vec<TranscriptLine>,
    /// Where the next page starts; null on the last.
    #[ts(type = "number | null")]
    pub next_from_ms: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum TranscriptsError {
    #[error("not found")]
    NotFound,
    #[error("the video has no sound")]
    NoSound,
    #[error("no computer has the video; add it again with campaigen-worker add")]
    NoWorker,
    #[error("the video is being transcribed")]
    AlreadyWorking,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has the worker that has the video transcribe it. A transcript in the
/// same language that was stopped goes on from where it was; any other is
/// made anew.
///
/// # Panics
///
/// Never: a check constraint keeps lengths positive.
pub async fn start(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
    language: &Language,
) -> Result<(), TranscriptsError> {
    let mut tx = db.begin().await?;
    let source = sqlx::query!(
        "select worker_id, content_hash, duration_ms, has_sound from video_sources
         where organisation_id = $1 and id = $2 for update",
        organisation_id,
        source_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TranscriptsError::NotFound)?;
    if !source.has_sound {
        return Err(TranscriptsError::NoSound);
    }
    let worker_id = source.worker_id.ok_or(TranscriptsError::NoWorker)?;
    let working = sqlx::query_scalar!(
        r#"select exists (select 1 from worker_jobs
                          where source_id = $1 and work->>'kind' = 'transcribe'
                            and status in ('waiting', 'claimed')) as "working!""#,
        source_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if working {
        return Err(TranscriptsError::AlreadyWorking);
    }
    sqlx::query!(
        "delete from transcripts
         where source_id = $1 and (language <> $2 or finished_at is not null)",
        source_id,
        language.0
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "insert into transcripts (source_id, language) values ($1, $2)
         on conflict (source_id) do nothing",
        source_id,
        language.0
    )
    .execute(&mut *tx)
    .await?;
    let work = Work::Transcribe {
        source_id,
        content_hash: source.content_hash,
        duration_ms: u64::try_from(source.duration_ms).expect("a check keeps lengths positive"),
        language: language.0.clone(),
        // Set when the job is claimed, to what is done by then.
        from_ms: 0,
    };
    jobs::ask_worker(&mut tx, organisation_id, worker_id, Some(source_id), &work).await?;
    tx.commit().await?;
    Ok(())
}

/// How much of the video is transcribed.
pub(super) async fn done_ms(db: &mut PgConnection, source_id: Uuid) -> Result<u64, sqlx::Error> {
    let done = sqlx::query_scalar!(
        "select done_ms from transcripts where source_id = $1",
        source_id
    )
    .fetch_one(db)
    .await?;
    Ok(u64::try_from(done).expect("a check keeps it from being negative"))
}

/// Keeps what is said from `from_ms` to `to_ms`. A stretch that is kept
/// already is left as it is, so one that is sent twice counts once.
/// Returns whether it follows on what is kept and its words are speech.
pub(super) async fn keep_stretch(
    db: &mut PgConnection,
    source_id: Uuid,
    from_ms: u64,
    to_ms: u64,
    words: &[Word],
) -> Result<bool, sqlx::Error> {
    let done = done_ms(db, source_id).await?;
    if to_ms <= done {
        return Ok(true);
    }
    let in_order = words
        .windows(2)
        .all(|pair| pair[0].from_ms <= pair[1].from_ms);
    let within = words.iter().all(|word| {
        from_ms <= word.from_ms
            && word.from_ms <= word.to_ms
            && word.to_ms <= to_ms
            && !word.text.trim().is_empty()
            && !word.text.contains('\0')
            && word.text.chars().count() <= MAX_WORD_CHARS
    });
    let (Ok(end), true) = (i64::try_from(to_ms), from_ms == done && in_order && within) else {
        return Ok(false);
    };
    for (position, line) in lines(words).into_iter().enumerate() {
        let text: Vec<&str> = line.iter().map(|word| word.text.trim()).collect();
        let time = |ms: u64| i64::try_from(ms).expect("it is within the stretch");
        sqlx::query!(
            "insert into transcript_lines (source_id, from_ms, position, to_ms, text, words)
             values ($1, $2, $3, $4, $5, $6)",
            source_id,
            time(line[0].from_ms),
            i32::try_from(position).expect("a stretch has few lines"),
            time(line.iter().map(|word| word.to_ms).max().unwrap_or_default()),
            text.join(" "),
            Json(line) as _
        )
        .execute(&mut *db)
        .await?;
    }
    sqlx::query!(
        "update transcripts set done_ms = $2 where source_id = $1",
        source_id,
        end
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// Marks the transcript as whole.
pub(super) async fn finish(db: &mut PgConnection, source_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update transcripts set finished_at = now() where source_id = $1",
        source_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The words in lines as they are said: a new one after a pause, after the
/// end of a sentence, and when one gets long. No line is empty.
fn lines(words: &[Word]) -> Vec<&[Word]> {
    let mut lines = Vec::new();
    let mut start = 0;
    for end in 1..=words.len() {
        let line = &words[start..end];
        let last = &words[end - 1];
        let ends = words.get(end).is_none_or(|next| {
            next.from_ms.saturating_sub(last.to_ms) >= PAUSE_MS
                || last.text.trim_end().ends_with(['.', '?', '!'])
                || line.len() >= MAX_WORDS_PER_LINE
        });
        if ends {
            lines.push(line);
            start = end;
        }
    }
    lines
}

/// The lines of the video's transcript from `from_ms`, or only those that
/// contain `search`, whatever the case.
///
/// # Panics
///
/// Never: a page is a small count.
pub async fn read(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
    from_ms: i64,
    search: &str,
) -> Result<TranscriptPage, TranscriptsError> {
    let known = sqlx::query_scalar!(
        r#"select exists (select 1 from video_sources
                          where organisation_id = $1 and id = $2) as "known!""#,
        organisation_id,
        source_id
    )
    .fetch_one(db)
    .await?;
    if !known {
        return Err(TranscriptsError::NotFound);
    }
    let mut lines = sqlx::query_as!(
        TranscriptLine,
        "select from_ms, to_ms, text from transcript_lines
         where source_id = $1 and from_ms >= $2 and position(lower($3) in lower(text)) > 0
         order by from_ms, position
         limit $4",
        source_id,
        from_ms,
        search,
        LINES_PER_PAGE + 1
    )
    .fetch_all(db)
    .await?;
    let page = usize::try_from(LINES_PER_PAGE).expect("a small count");
    let next_from_ms = lines.get(page).map(|line| line.from_ms);
    // The next page starts with every line of its first moment.
    lines.truncate(page);
    lines.retain(|line| next_from_ms.is_none_or(|next| line.from_ms < next));
    Ok(TranscriptPage {
        lines,
        next_from_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(words: &[(&str, u64, u64)]) -> Vec<Word> {
        words
            .iter()
            .map(|(text, from_ms, to_ms)| Word {
                text: (*text).to_owned(),
                from_ms: *from_ms,
                to_ms: *to_ms,
            })
            .collect()
    }

    fn texts(words: &[Word]) -> Vec<String> {
        lines(words)
            .into_iter()
            .map(|line| {
                line.iter()
                    .map(|word| word.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    #[test]
    fn a_line_ends_with_its_sentence_a_pause_or_when_it_is_long() {
        let words = said(&[
            ("We", 0, 100),
            ("began.", 100, 400),
            ("Then", 450, 600),
            ("nothing", 600, 900),
            ("happened", 1_700, 2_000),
        ]);
        let long: Vec<Word> = (0..15)
            .flat_map(|index| said(&[("la", index * 10, index * 10 + 10)]))
            .collect();

        assert_eq!(texts(&words), ["We began.", "Then nothing", "happened"]);
        assert_eq!(lines(&long).len(), 2);
        assert_eq!(lines(&[]).len(), 0);
    }

    #[test]
    fn a_language_is_a_code_or_left_to_the_transcriber() {
        for good in ["en", "sv", "yue", "auto"] {
            assert!(Language::try_from(good.to_owned()).is_ok(), "{good}");
        }
        for bad in ["", "e", "EN", "english", "e1", "--"] {
            assert!(Language::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }
}
