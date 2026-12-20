//! Discord conversations a member copies from Discord and pastes on a
//! contact's page, filed as messages on the Discord channel.
//!
//! Discord copies a conversation as a header line per message group,
//! `name — when`, then the text, with a `[time]` line before each further
//! message in the group. Times are as Discord shows them in English, in the
//! member's own time zone: `Today at 14:02`, `Yesterday at 2:02 PM`, or a
//! date (`2026-12-19`, `19/12/2026`, `19.12.2026`, or `12/19/2026` when the
//! time has AM or PM) and a time.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use ts_rs::TS;
use uuid::Uuid;

use crate::contacts::{self, Channel};
use crate::text::{Body, MAX_BODY_CHARS};

/// The longest paste accepted, in characters.
pub const MAX_PASTE_CHARS: usize = 200_000;

/// One message read from a paste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PastedMessage {
    /// The name Discord showed for the author.
    pub author: String,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub sent_at: OffsetDateTime,
    pub body: String,
}

/// A pasted conversation, with the member's UTC offset at the time they
/// pasted, which Discord's times are in.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct DiscordPaste {
    pub text: String,
    pub utc_offset_minutes: i16,
    /// The author name that is the contact; everyone else is the studio.
    /// Needed only to file.
    pub contact_author: Option<String>,
}

/// What filing a paste would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PastePreview {
    /// Oldest first.
    pub messages: Vec<PastedMessage>,
    /// Every author in the paste, in order of first message.
    pub authors: Vec<String>,
    /// The author whose name is one of the contact's Discord handles, if
    /// exactly one is.
    pub contact_author: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PasteError {
    #[error("the paste is longer than {MAX_PASTE_CHARS} characters")]
    TooLong,
    #[error("the UTC offset is not a valid offset")]
    InvalidOffset,
    #[error("Line {line} is not part of a Discord conversation as Discord copies it: {text:?}")]
    NotUnderstood { line: usize, text: String },
    #[error("a message from {author} is longer than {MAX_BODY_CHARS} characters")]
    MessageTooLong { author: String },
    #[error("the paste holds no messages")]
    NoMessages,
    #[error("choose which author in the conversation is the contact")]
    UnknownAuthor,
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// A message being read: its author, time and lines so far.
struct Reading {
    author: String,
    sent_at: OffsetDateTime,
    lines: Vec<String>,
}

impl Reading {
    fn finish(self) -> Option<PastedMessage> {
        let body = self.lines.join("\n").trim().to_owned();
        (!body.is_empty()).then_some(PastedMessage {
            author: self.author,
            sent_at: self.sent_at,
            body,
        })
    }
}

/// Reads the messages of a pasted conversation, oldest first, with `today`
/// the member's date and `offset` their UTC offset. Messages without text,
/// such as an image alone, are left out.
pub fn parse(text: &str, today: Date, offset: UtcOffset) -> Result<Vec<PastedMessage>, PasteError> {
    let mut messages = Vec::new();
    let mut current: Option<Reading> = None;
    for (index, line) in text.lines().enumerate() {
        if let Some((author, sent_at)) = header(line, today, offset) {
            messages.extend(current.take().and_then(Reading::finish));
            current = Some(Reading {
                author,
                sent_at,
                lines: Vec::new(),
            });
        } else if let Some(reading) = current.as_mut() {
            match continuation(line) {
                Some((time, rest)) => {
                    let author = reading.author.clone();
                    let date = reading.sent_at.date();
                    let previous = std::mem::replace(
                        reading,
                        Reading {
                            author,
                            sent_at: PrimitiveDateTime::new(date, time).assume_offset(offset),
                            lines: vec![rest.to_owned()],
                        },
                    );
                    messages.extend(previous.finish());
                }
                None => reading.lines.push(line.to_owned()),
            }
        } else if !line.trim().is_empty() {
            return Err(PasteError::NotUnderstood {
                line: index + 1,
                text: line.chars().take(80).collect(),
            });
        }
    }
    messages.extend(current.and_then(Reading::finish));
    if messages.is_empty() {
        return Err(PasteError::NoMessages);
    }
    if let Some(long) = messages
        .iter()
        .find(|message| message.body.chars().count() > MAX_BODY_CHARS)
    {
        return Err(PasteError::MessageTooLong {
            author: long.author.clone(),
        });
    }
    Ok(messages)
}

/// A header line, `name — when`, as its author and time.
fn header(line: &str, today: Date, offset: UtcOffset) -> Option<(String, OffsetDateTime)> {
    let (author, when) = line.split_once(" — ").or_else(|| line.split_once(" – "))?;
    let author = author.trim();
    if author.is_empty() {
        return None;
    }
    let sent_at = when_of(when.trim(), today)?.assume_offset(offset);
    Some((author.to_owned(), sent_at))
}

/// A `[time]` line that starts another message in a group, as the time and
/// any text after it on the same line.
fn continuation(line: &str) -> Option<(Time, &str)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (time, after) = rest.split_once(']')?;
    Some((time_of(time)?, after.trim_start()))
}

fn when_of(when: &str, today: Date) -> Option<PrimitiveDateTime> {
    if let Some(time) = when.strip_prefix("Today at ") {
        return Some(PrimitiveDateTime::new(today, time_of(time)?));
    }
    if let Some(time) = when.strip_prefix("Yesterday at ") {
        return Some(PrimitiveDateTime::new(
            today.checked_sub(Duration::days(1))?,
            time_of(time)?,
        ));
    }
    let (date, time) = when.split_once(' ')?;
    let date = date.trim_end_matches(',');
    let time = time.trim();
    let twelve_hour = has_am_or_pm(time);
    Some(PrimitiveDateTime::new(
        date_of(date, twelve_hour)?,
        time_of(time)?,
    ))
}

fn has_am_or_pm(time: &str) -> bool {
    let upper = time.to_ascii_uppercase();
    upper.ends_with("AM") || upper.ends_with("PM")
}

/// A time as `14:02` or `2:02 PM`.
fn time_of(text: &str) -> Option<Time> {
    let text = text.trim();
    let upper = text.to_ascii_uppercase();
    let (clock, pm) = if let Some(clock) = upper.strip_suffix("PM") {
        (clock.trim(), Some(true))
    } else if let Some(clock) = upper.strip_suffix("AM") {
        (clock.trim(), Some(false))
    } else {
        (upper.as_str(), None)
    };
    let (hour, minute) = clock.split_once(':')?;
    let hour: u8 = hour.parse().ok()?;
    let minute: u8 = minute.parse().ok()?;
    let hour = match pm {
        None => hour,
        Some(_) if hour == 0 || hour > 12 => return None,
        Some(false) => hour % 12,
        Some(true) => hour % 12 + 12,
    };
    Time::from_hms(hour, minute, 0).ok()
}

/// A date as `2026-12-19`, `19.12.2026`, `19/12/2026`, or `12/19/2026`
/// when the clock is a twelve-hour one, with two-digit years in this
/// century.
fn date_of(text: &str, twelve_hour: bool) -> Option<Date> {
    let numbers = |separator: char| -> Option<[u16; 3]> {
        let parts: Vec<u16> = text
            .split(separator)
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        parts.try_into().ok()
    };
    let (year, month, day) = if text.contains('-') {
        let [year, month, day] = numbers('-')?;
        (year, month, day)
    } else if text.contains('.') {
        let [day, month, year] = numbers('.')?;
        (year, month, day)
    } else if twelve_hour {
        let [month, day, year] = numbers('/')?;
        (year, month, day)
    } else {
        let [day, month, year] = numbers('/')?;
        (year, month, day)
    };
    let year = if year < 100 { year + 2000 } else { year };
    Date::from_calendar_date(
        i32::from(year),
        Month::try_from(u8::try_from(month).ok()?).ok()?,
        u8::try_from(day).ok()?,
    )
    .ok()
}

/// The paste read in the member's time zone.
fn read(paste: &DiscordPaste) -> Result<Vec<PastedMessage>, PasteError> {
    if paste.text.chars().count() > MAX_PASTE_CHARS {
        return Err(PasteError::TooLong);
    }
    let offset = UtcOffset::from_whole_seconds(i32::from(paste.utc_offset_minutes) * 60)
        .map_err(|_| PasteError::InvalidOffset)?;
    let today = OffsetDateTime::now_utc().to_offset(offset).date();
    parse(&paste.text, today, offset)
}

fn authors_of(messages: &[PastedMessage]) -> Vec<String> {
    let mut authors: Vec<String> = Vec::new();
    for message in messages {
        if !authors.contains(&message.author) {
            authors.push(message.author.clone());
        }
    }
    authors
}

/// What filing the paste on the party would file, and which author looks
/// like the contact.
pub async fn preview(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    paste: &DiscordPaste,
) -> Result<PastePreview, PasteError> {
    let messages = read(paste)?;
    let authors = authors_of(&messages);
    let handles = contacts::handles(db, organisation_id, party_id, Channel::Discord).await?;
    let mut matching = authors.iter().filter(|author| {
        let name = author.trim_start_matches('@').to_lowercase();
        handles
            .iter()
            .any(|handle| handle.trim_start_matches('@') == name)
    });
    let contact_author = match (matching.next(), matching.next()) {
        (Some(only), None) => Some(only.clone()),
        _ => None,
    };
    Ok(PastePreview {
        messages,
        authors,
        contact_author,
    })
}

/// Files the paste as Discord messages of the party: the contact author's
/// as received, everyone else's as sent. A message filed before, with the
/// same time and text, is not filed again. Returns how many were filed.
pub async fn file(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    user_id: Uuid,
    paste: &DiscordPaste,
) -> Result<usize, PasteError> {
    let messages = read(paste)?;
    let contact = paste
        .contact_author
        .as_ref()
        .filter(|author| messages.iter().any(|message| &message.author == *author))
        .ok_or(PasteError::UnknownAuthor)?;
    let mut tx = db.begin().await?;
    let mut filed = 0;
    for message in &messages {
        let direction = if &message.author == contact {
            "inbound"
        } else {
            "outbound"
        };
        let body = Body::parse(&message.body).map_err(|_| PasteError::MessageTooLong {
            author: message.author.clone(),
        })?;
        // `clock_timestamp()`, not the transaction's `now()`, so messages
        // filed in one paste keep their order when their minutes are equal.
        let inserted = sqlx::query!(
            "insert into messages
                 (organisation_id, party_id, channel, direction, sent_at, body, logged_by,
                  logged_at)
             select $1, $2, 'discord', $3, $4, $5, $6, clock_timestamp()
             where not exists (
                 select 1 from messages
                 where organisation_id = $1 and party_id = $2 and channel = 'discord'
                   and sent_at = $4 and body = $5)",
            organisation_id,
            party_id,
            direction,
            message.sent_at,
            body.as_str(),
            user_id
        )
        .execute(&mut *tx)
        .await
        .map_err(|error| match &error {
            sqlx::Error::Database(database)
                if database.kind() == sqlx::error::ErrorKind::ForeignKeyViolation =>
            {
                PasteError::NotFound
            }
            _ => PasteError::Database(error),
        })?;
        if inserted.rows_affected() > 0 {
            filed += 1;
        }
    }
    tx.commit().await?;
    Ok(filed)
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime, offset};

    use super::*;

    const TODAY: Date = date!(2026 - 12 - 20);
    const STOCKHOLM: UtcOffset = offset!(+1);

    fn read(text: &str) -> Vec<(String, OffsetDateTime, String)> {
        parse(text, TODAY, STOCKHOLM)
            .unwrap()
            .into_iter()
            .map(|message| (message.author, message.sent_at, message.body))
            .collect()
    }

    fn message(
        author: &str,
        sent_at: OffsetDateTime,
        body: &str,
    ) -> (String, OffsetDateTime, String) {
        (author.to_owned(), sent_at, body.to_owned())
    }

    #[test]
    fn groups_and_their_further_messages_are_read_in_order() {
        let text = "Yara — Today at 14:02\nHey! Got a key for the demo?\n[14:03]\nI stream Fridays.\n\
                    Parabel Studio — Today at 14:10\nSure, here it is:\nABC-123\n";

        assert_eq!(
            read(text),
            [
                message(
                    "Yara",
                    datetime!(2026-12-20 14:02 +1),
                    "Hey! Got a key for the demo?"
                ),
                message("Yara", datetime!(2026-12-20 14:03 +1), "I stream Fridays."),
                message(
                    "Parabel Studio",
                    datetime!(2026-12-20 14:10 +1),
                    "Sure, here it is:\nABC-123"
                ),
            ]
        );
    }

    #[test]
    fn dates_are_read_in_each_form_discord_shows() {
        let cases = [
            ("Yesterday at 9:05 PM", datetime!(2026-12-19 21:05 +1)),
            ("2026-12-01 08:30", datetime!(2026-12-01 08:30 +1)),
            ("01.12.2026 08:30", datetime!(2026-12-01 08:30 +1)),
            ("01/12/2026 08:30", datetime!(2026-12-01 08:30 +1)),
            ("12/01/2026 8:30 AM", datetime!(2026-12-01 08:30 +1)),
            ("12/01/26, 12:30 AM", datetime!(2026-12-01 00:30 +1)),
            ("12/01/2026 12:30 PM", datetime!(2026-12-01 12:30 +1)),
        ];
        for (when, expected) in cases {
            let text = format!("Yara — {when}\nHello");

            assert_eq!(read(&text)[0].1, expected, "{when}");
        }
    }

    #[test]
    fn a_line_with_a_dash_that_is_no_header_stays_in_the_message() {
        let text = "Yara — Today at 14:02\nThe build — the new one — crashes\n[not a time] either";

        assert_eq!(
            read(text),
            [message(
                "Yara",
                datetime!(2026-12-20 14:02 +1),
                "The build — the new one — crashes\n[not a time] either"
            )]
        );
    }

    #[test]
    fn a_message_without_text_is_left_out() {
        let text = "Yara — Today at 14:02\n\n[14:03]\nThere you go";

        assert_eq!(
            read(text),
            [message(
                "Yara",
                datetime!(2026-12-20 14:03 +1),
                "There you go"
            )]
        );
    }

    #[test]
    fn text_that_is_not_a_conversation_is_refused_with_its_line() {
        let refused = parse("\nhello there\nYara — Today at 14:02\nHi", TODAY, STOCKHOLM);

        assert!(
            matches!(refused, Err(PasteError::NotUnderstood { line: 2, ref text }) if text == "hello there"),
            "{refused:?}"
        );
        assert!(matches!(
            parse("  \n", TODAY, STOCKHOLM),
            Err(PasteError::NoMessages)
        ));
    }

    #[test]
    fn impossible_times_are_not_headers() {
        for when in [
            "Today at 25:00",
            "13/13/2026 10:00",
            "Today at 13:00 PM",
            "31/02/2026 10:00",
        ] {
            let text = format!("Yara — {when}\nHello");

            assert!(parse(&text, TODAY, STOCKHOLM).is_err(), "{when}");
        }
    }
}
