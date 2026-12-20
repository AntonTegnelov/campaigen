//! Discord conversations a member copies from Discord and pastes on a
//! contact's page, filed as messages on the Discord channel.
//!
//! Discord copies a conversation as a header line per message group,
//! `name — when`, then the text, with a `[time]` line before each further
//! message in the group. Times are as Discord shows them in English, in the
//! member's own time zone: `Today at 14:02`, `Yesterday at 2:02 PM`, or a
//! date (`2026-12-19`, `19/12/2026`, `19.12.2026`, or `12/19/2026` when the
//! time has AM or PM) and a time.
//!
//! The server reads those as the member's wall-clock times. Which UTC
//! offset applied on each message's date is known to the member's browser,
//! which files the previewed messages with their instants.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;

use time::macros::format_description;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time};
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
    /// When it was sent on the member's clock, as `2026-12-19T14:02`.
    pub local_time: String,
    pub body: String,
}

/// A conversation copied from Discord, and the member's date as they paste
/// it, which `Today` and `Yesterday` are relative to.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct DiscordPaste {
    pub text: String,
    #[ts(type = "string")]
    pub today: Date,
}

/// What a paste would file.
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

/// A previewed message with the instant it was sent.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct DiscordMessage {
    pub author: String,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub sent_at: OffsetDateTime,
    #[ts(as = "String")]
    pub body: Body,
}

/// Previewed messages to file, and which author is the contact; everyone
/// else is the studio.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct DiscordFiling {
    pub contact_author: String,
    pub messages: Vec<DiscordMessage>,
}

#[derive(Debug, thiserror::Error)]
pub enum PasteError {
    #[error("the paste is longer than {MAX_PASTE_CHARS} characters")]
    TooLong,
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
    sent_at: PrimitiveDateTime,
    lines: Vec<String>,
}

impl Reading {
    fn finish(self) -> Option<PastedMessage> {
        let body = self.lines.join("\n").trim().to_owned();
        (!body.is_empty()).then(|| PastedMessage {
            author: self.author,
            local_time: self
                .sent_at
                .format(format_description!("[year]-[month]-[day]T[hour]:[minute]"))
                .expect("a date and time always format"),
            body,
        })
    }
}

/// Reads the messages of a pasted conversation, oldest first, with `today`
/// the member's date. Messages without text, such as an image alone, are
/// left out.
pub fn parse(text: &str, today: Date) -> Result<Vec<PastedMessage>, PasteError> {
    if text.chars().count() > MAX_PASTE_CHARS {
        return Err(PasteError::TooLong);
    }
    let mut messages = Vec::new();
    let mut current: Option<Reading> = None;
    for (index, line) in text.lines().enumerate() {
        if let Some((author, sent_at)) = header(line, today) {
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
                    // Discord leaves the date out within a group, which
                    // can run past midnight.
                    let date = if time < reading.sent_at.time() {
                        reading.sent_at.date().next_day().unwrap_or(Date::MAX)
                    } else {
                        reading.sent_at.date()
                    };
                    let previous = std::mem::replace(
                        reading,
                        Reading {
                            author,
                            sent_at: PrimitiveDateTime::new(date, time),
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
fn header(line: &str, today: Date) -> Option<(String, PrimitiveDateTime)> {
    let (author, when) = line.split_once(" — ").or_else(|| line.split_once(" – "))?;
    let author = author.trim();
    if author.is_empty() {
        return None;
    }
    let sent_at = when_of(when.trim(), today)?;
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

fn authors_of<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut authors: Vec<String> = Vec::new();
    for name in names {
        if !authors.contains(name) {
            authors.push(name.clone());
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
    let messages = parse(&paste.text, paste.today)?;
    let authors = authors_of(messages.iter().map(|message| &message.author));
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

/// Files previewed messages as Discord messages of the party: the contact
/// author's as received, everyone else's as sent. Messages filed before
/// with the same time and text are not filed again, so filing an
/// overlapping stretch of a conversation adds only what is new. Returns how
/// many were filed.
pub async fn file(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
    user_id: Uuid,
    filing: &DiscordFiling,
) -> Result<usize, PasteError> {
    if filing.messages.is_empty() {
        return Err(PasteError::NoMessages);
    }
    if !filing
        .messages
        .iter()
        .any(|message| message.author == filing.contact_author)
    {
        return Err(PasteError::UnknownAuthor);
    }
    let times: Vec<OffsetDateTime> = filing
        .messages
        .iter()
        .map(|message| message.sent_at)
        .collect();
    let mut tx = db.begin().await?;
    // How often each (time, text) was filed before; a message repeated
    // within the same minute is filed as often as it was sent.
    let mut filed_before: HashMap<(OffsetDateTime, String), usize> = HashMap::new();
    let earlier = sqlx::query!(
        "select sent_at, body from messages
         where organisation_id = $1 and party_id = $2 and channel = 'discord'
           and sent_at = any($3)",
        organisation_id,
        party_id,
        &times
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in earlier {
        *filed_before.entry((row.sent_at, row.body)).or_default() += 1;
    }
    let mut filed = 0;
    for message in &filing.messages {
        let key = (message.sent_at, message.body.as_str().to_owned());
        if let Some(count) = filed_before.get_mut(&key).filter(|count| **count > 0) {
            *count -= 1;
            continue;
        }
        let direction = if message.author == filing.contact_author {
            "inbound"
        } else {
            "outbound"
        };
        // `clock_timestamp()`, not the transaction's `now()`, so messages
        // filed together keep their order when their minutes are equal.
        sqlx::query!(
            "insert into messages
                 (organisation_id, party_id, channel, direction, sent_at, body, logged_by,
                  logged_at)
             values ($1, $2, 'discord', $3, $4, $5, $6, clock_timestamp())",
            organisation_id,
            party_id,
            direction,
            message.sent_at,
            message.body.as_str(),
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
        filed += 1;
    }
    tx.commit().await?;
    Ok(filed)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    const TODAY: Date = date!(2026 - 12 - 20);

    fn read(text: &str) -> Vec<(String, String, String)> {
        parse(text, TODAY)
            .unwrap()
            .into_iter()
            .map(|message| (message.author, message.local_time, message.body))
            .collect()
    }

    fn message(author: &str, local_time: &str, body: &str) -> (String, String, String) {
        (author.to_owned(), local_time.to_owned(), body.to_owned())
    }

    #[test]
    fn groups_and_their_further_messages_are_read_in_order() {
        let text = "Yara — Today at 14:02\nHey! Got a key for the demo?\n[14:03]\nI stream Fridays.\n\
                    Parabel Studio — Today at 14:10\nSure, here it is:\nABC-123\n";

        assert_eq!(
            read(text),
            [
                message("Yara", "2026-12-20T14:02", "Hey! Got a key for the demo?"),
                message("Yara", "2026-12-20T14:03", "I stream Fridays."),
                message(
                    "Parabel Studio",
                    "2026-12-20T14:10",
                    "Sure, here it is:\nABC-123"
                ),
            ]
        );
    }

    #[test]
    fn dates_are_read_in_each_form_discord_shows() {
        let cases = [
            ("Yesterday at 9:05 PM", "2026-12-19T21:05"),
            ("2026-12-01 08:30", "2026-12-01T08:30"),
            ("01.12.2026 08:30", "2026-12-01T08:30"),
            ("01/12/2026 08:30", "2026-12-01T08:30"),
            ("12/01/2026 8:30 AM", "2026-12-01T08:30"),
            ("12/01/26, 12:30 AM", "2026-12-01T00:30"),
            ("12/01/2026 12:30 PM", "2026-12-01T12:30"),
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
                "2026-12-20T14:02",
                "The build — the new one — crashes\n[not a time] either"
            )]
        );
    }

    #[test]
    fn a_message_without_text_is_left_out() {
        let text = "Yara — Today at 14:02\n\n[14:03]\nThere you go";

        assert_eq!(
            read(text),
            [message("Yara", "2026-12-20T14:03", "There you go")]
        );
    }

    #[test]
    fn text_that_is_not_a_conversation_is_refused_with_its_line() {
        let refused = parse("\nhello there\nYara — Today at 14:02\nHi", TODAY);

        assert!(
            matches!(refused, Err(PasteError::NotUnderstood { line: 2, ref text }) if text == "hello there"),
            "{refused:?}"
        );
        assert!(matches!(parse("  \n", TODAY), Err(PasteError::NoMessages)));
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

            assert!(parse(&text, TODAY).is_err(), "{when}");
        }
    }

    #[test]
    fn a_group_that_runs_past_midnight_moves_to_the_next_day() {
        let text = "Yara — Yesterday at 11:58 PM\nStill up?\n[12:01 AM]\nhi";

        assert_eq!(
            read(text),
            [
                message("Yara", "2026-12-19T23:58", "Still up?"),
                message("Yara", "2026-12-20T00:01", "hi"),
            ]
        );
    }
}
