//! Correcting what a transcriber misheard. A member writes a line of the
//! transcript as it should be; words that stay keep their times, and the
//! others share the time of those they replace.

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

/// Some words that were heard and those that take their place, as ranges.
struct Change {
    heard: std::ops::Range<usize>,
    wanted: std::ops::Range<usize>,
}

/// The words `wanted` with times from those `heard`, of which there is at
/// least one.
pub(super) fn corrected(heard: &[Word], wanted: &[&str]) -> Vec<Word> {
    changes(heard, wanted)
        .into_iter()
        .flat_map(|change| shared_time(&heard[change.heard], &wanted[change.wanted]))
        .collect()
}

/// How `heard` becomes `wanted`, in order. Words that stay are a change
/// each. Every change has heard words, since a word that was only added
/// shares the time of one beside it.
fn changes(heard: &[Word], wanted: &[&str]) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let (mut heard_to, mut wanted_to) = (0, 0);
    let ends = std::iter::once((heard.len(), wanted.len()));
    for (at_heard, at_wanted) in unchanged(heard, wanted).into_iter().chain(ends) {
        let added = wanted_to..at_wanted;
        if heard_to < at_heard {
            changes.push(Change {
                heard: heard_to..at_heard,
                wanted: added,
            });
        } else if !added.is_empty()
            && let Some(before) = changes.last_mut()
        {
            before.wanted.end = at_wanted;
        }
        if at_heard < heard.len() {
            // Words added before the first one share its time.
            let from = if changes.is_empty() { 0 } else { at_wanted };
            changes.push(Change {
                heard: at_heard..at_heard + 1,
                wanted: from..at_wanted + 1,
            });
        }
        (heard_to, wanted_to) = (at_heard + 1, at_wanted + 1);
    }
    changes
}

/// The places of the words that stay, in both: a longest common
/// subsequence.
fn unchanged(heard: &[Word], wanted: &[&str]) -> Vec<(usize, usize)> {
    let same = |i: usize, j: usize| heard[i].text.trim() == wanted[j];
    // How many words stay from each pair of places on.
    let mut stay = vec![vec![0_usize; wanted.len() + 1]; heard.len() + 1];
    for i in (0..heard.len()).rev() {
        for j in (0..wanted.len()).rev() {
            stay[i][j] = if same(i, j) {
                stay[i + 1][j + 1] + 1
            } else {
                stay[i + 1][j].max(stay[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut places = Vec::new();
    while i < heard.len() && j < wanted.len() {
        if same(i, j) {
            places.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if stay[i + 1][j] >= stay[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    places
}

/// The words in the time of those heard: one for one if they are as many,
/// and otherwise each as long as it has letters.
fn shared_time(heard: &[Word], wanted: &[&str]) -> Vec<Word> {
    if heard.len() == wanted.len() {
        return heard
            .iter()
            .zip(wanted)
            .map(|(word, text)| Word {
                text: (*text).to_owned(),
                ..*word
            })
            .collect();
    }
    let from_ms = heard[0].from_ms;
    let to_ms = heard.iter().map(|word| word.to_ms).max().unwrap_or(from_ms);
    let letters =
        |words: &[&str]| -> u64 { words.iter().map(|word| word.chars().count() as u64).sum() };
    let at =
        |count: usize| from_ms + (to_ms - from_ms) * letters(&wanted[..count]) / letters(wanted);
    wanted
        .iter()
        .enumerate()
        .map(|(place, text)| Word {
            text: (*text).to_owned(),
            from_ms: at(place),
            to_ms: at(place + 1),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "We made area song here", each word a second long.
    fn heard() -> Vec<Word> {
        ["We", "made", "area", "song", "here"]
            .iter()
            .zip(0..)
            .map(|(text, second)| Word {
                text: (*text).to_owned(),
                from_ms: second * 1000,
                to_ms: second * 1000 + 1000,
            })
            .collect()
    }

    fn corrected_to(text: &str) -> Vec<(String, u64, u64)> {
        let wanted: Vec<&str> = text.split(' ').collect();
        corrected(&heard(), &wanted)
            .into_iter()
            .map(|word| (word.text, word.from_ms, word.to_ms))
            .collect()
    }

    fn word(text: &str, from_ms: u64, to_ms: u64) -> (String, u64, u64) {
        (text.to_owned(), from_ms, to_ms)
    }

    #[test]
    fn a_word_that_was_heard_as_two_takes_the_time_of_both() {
        assert_eq!(
            corrected_to("We made Aeriasong here"),
            [
                word("We", 0, 1000),
                word("made", 1000, 2000),
                word("Aeriasong", 2000, 4000),
                word("here", 4000, 5000)
            ]
        );
    }

    #[test]
    fn words_replaced_one_for_one_keep_their_times() {
        assert_eq!(
            corrected_to("We mate Aeria song here")[1..3],
            [word("mate", 1000, 2000), word("Aeria", 2000, 3000)]
        );
    }

    #[test]
    fn an_added_word_shares_the_time_of_one_beside_it() {
        assert_eq!(
            corrected_to("So We made area song here")[..2],
            [word("So", 0, 500), word("We", 500, 1000)]
        );
        assert_eq!(
            corrected_to("We made area song here, now")[4..],
            [word("here,", 4000, 4625), word("now", 4625, 5000)]
        );
        assert_eq!(
            corrected_to("We made made area song here")[1..3],
            [word("made", 1000, 1500), word("made", 1500, 2000)]
        );
    }

    #[test]
    fn whatever_is_written_is_kept_in_order_within_the_line() {
        for text in [
            "We",
            "here",
            "song area made We",
            "entirely other words than those that were heard",
            "here We here made here",
            "a We b made c area d song e here f",
        ] {
            let words = corrected_to(text);

            let kept: Vec<&str> = words.iter().map(|(text, _, _)| text.as_str()).collect();
            assert_eq!(kept.join(" "), text);
            assert!(words.iter().all(|(_, from, to)| from <= to && *to <= 5000));
            assert!(
                words.windows(2).all(|pair| pair[0].2 <= pair[1].1),
                "{words:?}"
            );
        }
    }
}
