//! Text typed by people: names and free-form notes. Request bodies
//! deserialize straight into these types, so invalid text is rejected before
//! any handler runs.

use serde::Deserialize;

/// The longest name accepted, in characters.
pub const MAX_NAME_CHARS: usize = 200;

/// The longest note accepted, in characters.
pub const MAX_NOTE_CHARS: usize = 2000;

/// The longest message accepted, in characters.
pub const MAX_BODY_CHARS: usize = 20_000;

/// A trimmed, non-blank, single-line display name of at most
/// [`MAX_NAME_CHARS`] characters.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Name(String);

/// Trimmed free-form text of at most [`MAX_NOTE_CHARS`] characters, such as
/// a campaign's goal. It may be empty and may span lines.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Note(String);

/// The trimmed, non-blank text of a message, of at most
/// [`MAX_BODY_CHARS`] characters. It may span lines.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Body(String);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InvalidText {
    #[error("name is blank")]
    Blank,
    #[error("name is longer than {MAX_NAME_CHARS} characters")]
    NameTooLong,
    #[error("name contains a line break or another control character")]
    ControlCharacterInName,
    #[error("text is longer than {MAX_NOTE_CHARS} characters")]
    NoteTooLong,
    #[error("text contains a NUL character")]
    NulInNote,
    #[error("message is blank")]
    BlankBody,
    #[error("message is longer than {MAX_BODY_CHARS} characters")]
    BodyTooLong,
}

impl Name {
    pub fn parse(raw: &str) -> Result<Self, InvalidText> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(InvalidText::Blank)
        } else if trimmed.chars().count() > MAX_NAME_CHARS {
            Err(InvalidText::NameTooLong)
        } else if trimmed.chars().any(char::is_control) {
            Err(InvalidText::ControlCharacterInName)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Name {
    type Error = InvalidText;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

impl Note {
    pub fn parse(raw: &str) -> Result<Self, InvalidText> {
        let trimmed = raw.trim();
        if trimmed.chars().count() > MAX_NOTE_CHARS {
            Err(InvalidText::NoteTooLong)
        } else if trimmed.contains('\0') {
            // Postgres cannot store NUL in text.
            Err(InvalidText::NulInNote)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Note {
    type Error = InvalidText;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

impl Body {
    pub fn parse(raw: &str) -> Result<Self, InvalidText> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(InvalidText::BlankBody)
        } else if trimmed.chars().count() > MAX_BODY_CHARS {
            Err(InvalidText::BodyTooLong)
        } else if trimmed.contains('\0') {
            // Postgres cannot store NUL in text.
            Err(InvalidText::NulInNote)
        } else {
            Ok(Self(trimmed.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Body {
    type Error = InvalidText;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed() {
        assert_eq!(Name::parse("  Aeriasong ").unwrap().as_str(), "Aeriasong");
    }

    #[test]
    fn blank_names_are_rejected() {
        assert_eq!(Name::parse(" \t"), Err(InvalidText::Blank));
    }

    #[test]
    fn names_over_the_limit_are_rejected() {
        let at_limit = "å".repeat(MAX_NAME_CHARS);

        assert!(Name::parse(&at_limit).is_ok());
        assert_eq!(
            Name::parse(&format!("{at_limit}x")),
            Err(InvalidText::NameTooLong)
        );
    }

    #[test]
    fn names_with_control_characters_are_rejected() {
        for raw in ["a\0b", "two\nlines", "tab\there"] {
            assert_eq!(
                Name::parse(raw),
                Err(InvalidText::ControlCharacterInName),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn notes_may_be_empty_and_span_lines() {
        assert_eq!(Note::parse("  ").unwrap().as_str(), "");
        assert_eq!(Note::parse("one\ntwo\n").unwrap().as_str(), "one\ntwo");
    }

    #[test]
    fn message_bodies_are_trimmed_and_may_span_lines() {
        assert_eq!(Body::parse(" one\ntwo\n").unwrap().as_str(), "one\ntwo");
    }

    #[test]
    fn blank_or_overlong_message_bodies_or_ones_with_nul_are_rejected() {
        let at_limit = "å".repeat(MAX_BODY_CHARS);

        assert!(Body::parse(&at_limit).is_ok());
        assert_eq!(Body::parse(" \n"), Err(InvalidText::BlankBody));
        assert_eq!(
            Body::parse(&format!("{at_limit}x")),
            Err(InvalidText::BodyTooLong)
        );
        assert_eq!(Body::parse("a\0b"), Err(InvalidText::NulInNote));
    }

    #[test]
    fn notes_over_the_limit_or_with_nul_are_rejected() {
        let at_limit = "å".repeat(MAX_NOTE_CHARS);

        assert!(Note::parse(&at_limit).is_ok());
        assert_eq!(
            Note::parse(&format!("{at_limit}x")),
            Err(InvalidText::NoteTooLong)
        );
        assert_eq!(Note::parse("a\0b"), Err(InvalidText::NulInNote));
    }
}
