//! The guide voice: a script read aloud by a computer's voice, so its words
//! have times before a person records them. It is never in a finished video.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::alignment::corrected;
use campaigen_worker_api::{MAX_GUIDE_BYTES, SpokenLine, Word, Work};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::narrations;
use super::transcripts::Language;

/// A script that takes longer than this to say, by the estimate, is not
/// read: it is far too long for any part.
const MAX_SPOKEN_MS: i64 = 300_000;

/// How many words are heard in a guide at most.
const MAX_HEARD: usize = 5_000;

/// A word of a script, in milliseconds from the start of the guide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GuideWord {
    pub text: String,
    #[ts(type = "number")]
    pub from_ms: u64,
    #[ts(type = "number")]
    pub to_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GuideLine {
    #[ts(type = "number")]
    pub from_ms: u64,
    #[ts(type = "number")]
    pub to_ms: u64,
    pub words: Vec<GuideWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum NarrationGuide {
    /// A worker reads the script aloud, or will.
    Working,
    Stopped {
        reason: String,
    },
    Ready {
        language: String,
        /// How long the voice takes.
        #[ts(type = "number")]
        spoken_ms: i64,
        /// How much of the narration's part is left over then; negative
        /// when it is too short.
        #[ts(type = "number")]
        spare_ms: i64,
        lines: Vec<GuideLine>,
        /// Why reading it once more failed, when that was tried last.
        failure: Option<String>,
    },
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct GuideInput {
    /// The language the script is in, such as `en`.
    #[ts(as = "String")]
    pub language: Language,
}

#[derive(Debug, thiserror::Error)]
pub enum GuidesError {
    #[error("not found")]
    NotFound,
    #[error("say which language the script is in")]
    NoLanguage,
    #[error("the script takes more than five minutes to say; shorten it first")]
    TooLong,
    #[error(
        "no computer has a voice to read with; give one sherpa-onnx and a guide voice, and check \
         it again on the Videos page"
    )]
    NoVoice,
    #[error("the script is being read")]
    AlreadyWorking,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Has a worker with a voice read the narration's script aloud; returns its
/// video. A guide there is stays until the new one is there.
pub async fn ask(
    db: &PgPool,
    organisation_id: Uuid,
    narration_id: Uuid,
    language: &Language,
) -> Result<Uuid, GuidesError> {
    if language.as_str() == "auto" {
        return Err(GuidesError::NoLanguage);
    }
    let mut tx = db.begin().await?;
    let narration = sqlx::query!(
        "select n.source_id, n.script, b.name as brand
         from narrations n
         join video_sources s on s.id = n.source_id
         join brands b on b.id = s.brand_id
         where n.organisation_id = $1 and n.id = $2
         for no key update of n",
        organisation_id,
        narration_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(GuidesError::NotFound)?;
    if narrations::estimate(&narration.script).1 > MAX_SPOKEN_MS {
        return Err(GuidesError::TooLong);
    }
    let now = sqlx::query!(
        r#"select exists (select 1 from speaking_workers where organisation_id = $1) as "voice!",
                  exists (select 1 from worker_jobs
                          where narration_id = $2 and work->>'kind' = 'speak'
                            and status in ('waiting', 'claimed'))
                      as "working!""#,
        organisation_id,
        narration_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !now.voice {
        return Err(GuidesError::NoVoice);
    }
    if now.working {
        return Err(GuidesError::AlreadyWorking);
    }
    let work = Work::Speak {
        narration_id,
        language: language.as_str().to_owned(),
        brand: narration.brand,
        lines: narrations::lines(&narration.script)
            .map(str::to_owned)
            .collect(),
    };
    sqlx::query!(
        "insert into worker_jobs (organisation_id, narration_id, work) values ($1, $2, $3)",
        organisation_id,
        narration_id,
        Json(&work) as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(narration.source_id)
}

/// How a narration's guide stands, by the last job about it and the guide
/// there is.
pub(super) fn state(
    job: Option<&str>,
    failure: Option<String>,
    guide: Option<(String, Vec<GuideLine>)>,
    part_ms: i64,
) -> Option<NarrationGuide> {
    match (job, failure, guide) {
        (Some("waiting" | "claimed"), _, _) => Some(NarrationGuide::Working),
        (_, failure, Some((language, lines))) => {
            let spoken_ms = lines.last().map_or(0, |line| {
                i64::try_from(line.to_ms).expect("a guide is minutes long")
            });
            Some(NarrationGuide::Ready {
                language,
                spoken_ms,
                spare_ms: part_ms - spoken_ms,
                lines,
                failure,
            })
        }
        (_, Some(reason), None) => Some(NarrationGuide::Stopped { reason }),
        (_, None, None) => None,
    }
}

/// Drops the guide of a script that changed, and the work on it. The job
/// goes first, so a worker that is just done with it adds none after.
pub(super) async fn forget(db: &mut PgConnection, narration_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "delete from worker_jobs where narration_id = $1 and work->>'kind' = 'speak'",
        narration_id
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "delete from narration_guides where narration_id = $1",
        narration_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Keeps a script read aloud in place of the guide there was. `heard` is
/// what a transcriber heard of it, which gives the words of the script their
/// times. Returns whether it can be the reading of these lines.
pub(super) async fn keep(
    db: &mut PgConnection,
    narration_id: Uuid,
    language: &str,
    script: &[String],
    sound_base64: &str,
    (spoken, heard): (&[SpokenLine], &[Word]),
) -> Result<bool, sqlx::Error> {
    let sound = STANDARD
        .decode(sound_base64)
        .ok()
        .filter(|sound| sound.len() <= MAX_GUIDE_BYTES && sound.get(4..8) == Some(b"ftyp"));
    let (Some(sound), Some(lines)) = (sound, timed(script, spoken, heard)) else {
        return Ok(false);
    };
    sqlx::query!(
        "insert into narration_guides (narration_id, language, sound, lines)
         values ($1, $2, $3, $4)
         on conflict (narration_id) do update
         set language = excluded.language, sound = excluded.sound, lines = excluded.lines",
        narration_id,
        language,
        sound,
        Json(&lines) as _
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// The words of each line of the script with their times, from where the
/// lines were spoken and what was heard in them. None when the lines do not
/// follow on each other, or are not as many, or when a word ends before it
/// starts or there are more than anybody says in that time.
fn timed(script: &[String], spoken: &[SpokenLine], heard: &[Word]) -> Option<Vec<GuideLine>> {
    let in_order = spoken.iter().all(|line| line.from_ms < line.to_ms)
        && spoken
            .windows(2)
            .all(|pair| pair[0].to_ms <= pair[1].from_ms)
        && spoken
            .last()
            .is_some_and(|line| line.to_ms <= 2 * MAX_SPOKEN_MS.unsigned_abs());
    let can_be_heard =
        heard.len() <= MAX_HEARD && heard.iter().all(|word| word.from_ms <= word.to_ms);
    if !in_order || !can_be_heard || script.len() != spoken.len() {
        return None;
    }
    Some(
        script
            .iter()
            .zip(spoken)
            .map(|(text, line)| timed_line(text, *line, heard))
            .collect(),
    )
}

fn timed_line(text: &str, line: SpokenLine, heard: &[Word]) -> GuideLine {
    let within = |moment: u64| moment.clamp(line.from_ms, line.to_ms);
    let mut in_line: Vec<Word> = heard
        .iter()
        .filter(|word| {
            (line.from_ms..line.to_ms).contains(&u64::midpoint(word.from_ms, word.to_ms))
        })
        .cloned()
        .collect();
    in_line.sort_by_key(|word| word.from_ms);
    if in_line.is_empty() {
        // Nothing was understood, so the words share the line's time.
        in_line.push(Word {
            text: String::new(),
            from_ms: line.from_ms,
            to_ms: line.to_ms,
        });
    }
    let wanted: Vec<&str> = text.split_whitespace().collect();
    let mut words: Vec<GuideWord> = corrected(&in_line, &wanted)
        .into_iter()
        .map(|word| GuideWord {
            text: word.text,
            from_ms: within(word.from_ms),
            to_ms: within(word.to_ms),
        })
        .collect();
    // A word ends where the next one starts at the latest, so one at a time
    // is said. The end of a line's last word is often told too early.
    let mut end = line.to_ms;
    for (after, word) in words.iter_mut().rev().enumerate() {
        word.to_ms = if after == 0 { end } else { word.to_ms.min(end) };
        word.from_ms = word.from_ms.min(word.to_ms);
        end = word.from_ms;
    }
    GuideLine {
        from_ms: line.from_ms,
        to_ms: line.to_ms,
        words,
    }
}

/// Whether the narration has a guide.
pub(super) async fn is_kept(
    db: &mut PgConnection,
    narration_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select exists (select 1 from narration_guides where narration_id = $1) as "kept!""#,
        narration_id
    )
    .fetch_one(db)
    .await
}

/// The sound of a narration's guide, as an MP4 file.
pub async fn sound(
    db: &PgPool,
    organisation_id: Uuid,
    narration_id: Uuid,
) -> Result<Vec<u8>, GuidesError> {
    sqlx::query_scalar!(
        "select g.sound from narration_guides g join narrations n on n.id = g.narration_id
         where n.organisation_id = $1 and n.id = $2",
        organisation_id,
        narration_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(GuidesError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, from_ms: u64, to_ms: u64) -> Word {
        Word {
            text: text.to_owned(),
            from_ms,
            to_ms,
        }
    }

    fn script() -> [String; 2] {
        ["We made Aeriasong.", "It is out now."].map(str::to_owned)
    }

    const SPOKEN: [SpokenLine; 2] = [
        SpokenLine {
            from_ms: 0,
            to_ms: 2_000,
        },
        SpokenLine {
            from_ms: 2_400,
            to_ms: 4_000,
        },
    ];

    #[test]
    fn the_words_of_the_script_take_the_times_of_what_was_heard() {
        let heard = [
            word("We", 0, 300),
            word("made", 300, 750),
            word("area", 700, 1_200),
            word("song.", 1_200, 1_900),
        ];

        let lines = timed(&script(), &SPOKEN, &heard).unwrap();

        let first: Vec<(&str, u64, u64)> = lines[0]
            .words
            .iter()
            .map(|word| (word.text.as_str(), word.from_ms, word.to_ms))
            .collect();
        assert_eq!(
            first,
            [
                ("We", 0, 300),
                ("made", 300, 700),
                ("Aeriasong.", 700, 2_000)
            ]
        );
        // Nothing was heard of the second line.
        assert_eq!(lines[1].words.len(), 4);
        assert_eq!(lines[1].words[0].from_ms, 2_400);
        assert_eq!(lines[1].words[3].to_ms, 4_000);
    }

    #[test]
    fn lines_that_are_not_those_of_the_script_in_order_are_refused() {
        let [first, second] = SPOKEN;
        let empty = SpokenLine {
            from_ms: 2_400,
            to_ms: 2_400,
        };
        let far = SpokenLine {
            from_ms: 2_400,
            to_ms: u64::MAX,
        };
        for spoken in [
            vec![],
            vec![first],
            vec![second, first],
            vec![first, empty],
            vec![first, far],
        ] {
            assert_eq!(timed(&script(), &spoken, &[]), None, "{spoken:?}");
        }
    }

    #[test]
    fn words_nobody_can_have_heard_are_refused() {
        let backwards = [word("We", 700, 300)];
        let too_many = vec![word("We", 0, 1); MAX_HEARD + 1];

        assert_eq!(timed(&script(), &SPOKEN, &backwards), None);
        assert_eq!(timed(&script(), &SPOKEN, &too_many), None);
    }
}
