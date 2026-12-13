use serde::Deserialize;

/// The longest name accepted, in characters.
pub const MAX_NAME_CHARS: usize = 200;

/// A trimmed, non-blank display name of at most [`MAX_NAME_CHARS`]
/// characters. Request bodies deserialize straight into it, so an invalid
/// name is rejected before any handler runs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Name(String);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InvalidName {
    #[error("name is blank")]
    Blank,
    #[error("name is longer than {MAX_NAME_CHARS} characters")]
    TooLong,
}

impl Name {
    pub fn parse(raw: &str) -> Result<Self, InvalidName> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(InvalidName::Blank)
        } else if trimmed.chars().count() > MAX_NAME_CHARS {
            Err(InvalidName::TooLong)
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
    type Error = InvalidName;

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
        assert_eq!(Name::parse(" \t"), Err(InvalidName::Blank));
    }

    #[test]
    fn names_over_the_limit_are_rejected() {
        let at_limit = "å".repeat(MAX_NAME_CHARS);

        assert!(Name::parse(&at_limit).is_ok());
        assert_eq!(
            Name::parse(&format!("{at_limit}x")),
            Err(InvalidName::TooLong)
        );
    }
}
