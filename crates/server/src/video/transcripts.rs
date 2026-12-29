//! What is said in the videos, with the time of every word. The worker that
//! has a video transcribes it in stretches; each is kept as it comes, so a
//! job that was interrupted goes on after the last one.

use campaigen_worker_api::{MAX_WORD_CHARS, Word, Work};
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

impl Language {
    /// Left to the transcriber.
    fn unknown() -> Self {
        Self("auto".to_owned())
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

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
    /// Tells it from others that start at the same moment.
    pub position: i32,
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

/// Has the worker that has the video transcribe it. A transcript that was
/// stopped goes on from where it was if it is in the same language, or if
/// that is left to the transcriber; any other is made anew.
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
    let anew = sqlx::query!(
        "delete from transcripts
         where source_id = $1
           and (finished_at is not null or language <> $2 and $2 <> 'auto')",
        source_id,
        language.0
    )
    .execute(&mut *tx)
    .await?;
    if anew.rows_affected() > 0 {
        // How far the old transcript was read, and what was noted by it,
        // says nothing about the new.
        sqlx::query!("delete from cut_searches where source_id = $1", source_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("delete from story_moments where source_id = $1", source_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            "update story_videos set read_ms = 0, skipped_ms = 0 where source_id = $1",
            source_id
        )
        .execute(&mut *tx)
        .await?;
    }
    let video = (source_id, source.content_hash, source.duration_ms);
    ask(&mut tx, organisation_id, worker_id, video, language).await?;
    tx.commit().await?;
    Ok(())
}

/// Leaves the worker the job of transcribing a video, with its content hash
/// and length, on from what is kept.
async fn ask(
    db: &mut PgConnection,
    organisation_id: Uuid,
    worker_id: Uuid,
    (source_id, content_hash, duration_ms): (Uuid, String, i64),
    language: &Language,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "insert into transcripts (source_id, language) values ($1, $2)
         on conflict (source_id) do nothing",
        source_id,
        language.0
    )
    .execute(&mut *db)
    .await?;
    let work = Work::Transcribe {
        source_id,
        content_hash,
        duration_ms: u64::try_from(duration_ms).expect("a check keeps lengths positive"),
        language: language.0.clone(),
        // These and the language are set to how things stand when the job is
        // claimed.
        brand: String::new(),
        from_ms: 0,
    };
    jobs::ask_worker(db, organisation_id, worker_id, Some(source_id), &work).await
}

/// Has a video with sound transcribed unless it was, or is being, in the
/// language the transcriber finds or the one it was begun in. Without a
/// worker that has the video it is left.
pub(super) async fn start_missing(
    db: &mut PgConnection,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<(), sqlx::Error> {
    let missing = sqlx::query!(
        r#"select s.worker_id as "worker_id!", s.content_hash, s.duration_ms
           from video_sources s left join transcripts t on t.source_id = s.id
           where s.id = $1 and s.has_sound and s.worker_id is not null
             and t.finished_at is null
             and not exists (select 1 from worker_jobs
                             where source_id = s.id and work->>'kind' = 'transcribe'
                               and status in ('waiting', 'claimed'))"#,
        source_id
    )
    .fetch_optional(&mut *db)
    .await?;
    if let Some(video) = missing {
        let worker_id = video.worker_id;
        let video = (source_id, video.content_hash, video.duration_ms);
        ask(db, organisation_id, worker_id, video, &Language::unknown()).await?;
    }
    Ok(())
}

/// How a transcript stands: how much of the video is done, in which
/// language, and the brand the video is about.
pub(super) struct Standing {
    pub done_ms: u64,
    pub language: String,
    pub brand: String,
}

pub(super) async fn standing(
    db: &mut PgConnection,
    source_id: Uuid,
) -> Result<Standing, sqlx::Error> {
    let transcript = sqlx::query!(
        "select t.done_ms, t.language, b.name as brand
         from transcripts t
         join video_sources s on s.id = t.source_id
         join brands b on b.id = s.brand_id
         where t.source_id = $1",
        source_id
    )
    .fetch_one(db)
    .await?;
    Ok(Standing {
        done_ms: u64::try_from(transcript.done_ms).expect("a check keeps it from being negative"),
        language: transcript.language,
        brand: transcript.brand,
    })
}

/// Keeps what is said from `from_ms` to `to_ms`. A stretch that is kept
/// already is left as it is, so one that is sent twice counts once.
/// The language its words are in settles one that was left open. Returns
/// whether it follows on what is kept and its words are speech.
pub(super) async fn keep_stretch(
    db: &mut PgConnection,
    source_id: Uuid,
    from_ms: u64,
    to_ms: u64,
    language: Option<String>,
    words: &[Word],
) -> Result<bool, sqlx::Error> {
    let done = standing(db, source_id).await?.done_ms;
    let Ok(language) = language.map(Language::try_from).transpose() else {
        return Ok(false);
    };
    if to_ms <= done {
        return Ok(true);
    }
    let Some(lines) = lines_of_stretch(done, from_ms, to_ms, words) else {
        return Ok(false);
    };
    for line in lines {
        sqlx::query!(
            "insert into transcript_lines (source_id, from_ms, position, to_ms, text, words)
             values ($1, $2, $3, $4, $5, $6)",
            source_id,
            line.from_ms,
            line.position,
            line.to_ms,
            line.text,
            Json(line.words) as _
        )
        .execute(&mut *db)
        .await?;
    }
    sqlx::query!(
        "update transcripts
         set done_ms = $2,
             language = case when language = 'auto' then coalesce($3, language)
                             else language end
         where source_id = $1",
        source_id,
        i64::try_from(to_ms).expect("the lines of the stretch were checked"),
        language.map(|language| language.0)
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// A line of a stretch, as it is kept.
pub(super) struct SaidLine<'a> {
    pub from_ms: i64,
    pub position: i32,
    pub to_ms: i64,
    pub text: String,
    pub words: &'a [Word],
}

/// The lines of what is said from `from_ms` to `to_ms`; none when the
/// stretch does not follow on what is `done`, or its words are not speech
/// in it.
pub(super) fn lines_of_stretch(
    done: u64,
    from_ms: u64,
    to_ms: u64,
    words: &[Word],
) -> Option<Vec<SaidLine<'_>>> {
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
    if from_ms != done || !in_order || !within || i64::try_from(to_ms).is_err() {
        return None;
    }
    let time = |ms: u64| i64::try_from(ms).expect("it is within the stretch");
    let kept = lines(words).into_iter().zip(0..).map(|(line, position)| {
        let text: Vec<&str> = line.iter().map(|word| word.text.trim()).collect();
        SaidLine {
            from_ms: time(line[0].from_ms),
            position,
            to_ms: time(line.iter().map(|word| word.to_ms).max().unwrap_or_default()),
            text: text.join(" "),
            words: line,
        }
    });
    Some(kept.collect())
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
        "select from_ms, position, to_ms, text from transcript_lines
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
