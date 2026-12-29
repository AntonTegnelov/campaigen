//! The graphics that explain something in a story: a few templates that are
//! filled with words and numbers.

use serde::{Deserialize, Serialize};

/// How long a text in a graphic is at most, in characters, so it fits.
pub const MAX_LABEL_CHARS: usize = 60;

/// How long a unit is at most, in characters.
pub const MAX_UNIT_CHARS: usize = 12;

/// How many values a comparison and a curve have at most, and how many steps
/// there are.
pub const MAX_COMPARED: usize = 6;
pub const MAX_CURVE_VALUES: usize = 12;
pub const MAX_STEPS: usize = 5;

/// How large a number is at most either way, and how close to zero one that
/// is not zero.
const MAX_VALUE: f64 = 1e12;
const MIN_VALUE: f64 = 1e-9;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Graphic {
    /// Words by themselves.
    Title { title: String, subtitle: String },
    /// One number that becomes another.
    Change {
        title: String,
        from: f64,
        to: f64,
        unit: String,
    },
    /// Values beside each other, as bars.
    Comparison {
        title: String,
        values: Vec<Labelled>,
        unit: String,
    },
    /// A value over time, as a curve.
    Curve {
        title: String,
        values: Vec<Labelled>,
        unit: String,
    },
    /// What led to what.
    Steps { title: String, steps: Vec<String> },
}

/// A number with what it is of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Labelled {
    pub label: String,
    pub value: f64,
}

impl Graphic {
    /// Whether its words fit and its numbers can be drawn.
    #[must_use]
    pub fn can_be_drawn(&self) -> bool {
        let text = |text: &str| fits(text, MAX_LABEL_CHARS);
        let named = |name: &str| text(name) && !name.trim().is_empty();
        let unit = |unit: &str| fits(unit, MAX_UNIT_CHARS);
        let number = |value: f64| {
            value.is_finite()
                && value.abs() <= MAX_VALUE
                && (value == 0.0 || value.abs() >= MIN_VALUE)
        };
        let all = |values: &[Labelled]| {
            values
                .iter()
                .all(|value| named(&value.label) && number(value.value))
        };
        match self {
            Self::Title { title, subtitle } => named(title) && text(subtitle),
            Self::Change {
                title,
                from,
                to,
                unit: of,
            } => named(title) && number(*from) && number(*to) && unit(of),
            // A bar has no length below nothing.
            Self::Comparison {
                title,
                values,
                unit: of,
            } => {
                named(title)
                    && unit(of)
                    && (2..=MAX_COMPARED).contains(&values.len())
                    && all(values)
                    && values.iter().all(|value| value.value >= 0.0)
            }
            Self::Curve {
                title,
                values,
                unit: of,
            } => {
                named(title)
                    && unit(of)
                    && (2..=MAX_CURVE_VALUES).contains(&values.len())
                    && all(values)
            }
            Self::Steps { title, steps } => {
                named(title)
                    && (2..=MAX_STEPS).contains(&steps.len())
                    && steps.iter().all(|step| named(step))
            }
        }
    }
}

fn fits(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit && !text.chars().any(char::is_control)
}

impl Graphic {
    /// Every text in it, also units.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        let (title, others): (&String, Vec<&String>) = match self {
            Self::Title { title, subtitle } => (title, vec![subtitle]),
            Self::Change { title, unit, .. } => (title, vec![unit]),
            Self::Comparison {
                title,
                values,
                unit,
            }
            | Self::Curve {
                title,
                values,
                unit,
            } => {
                let labels = values.iter().map(|value| &value.label);
                (title, labels.chain([unit]).collect())
            }
            Self::Steps { title, steps } => (title, steps.iter().collect()),
        };
        std::iter::once(title).chain(others).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(label: &str, value: f64) -> Labelled {
        Labelled {
            label: label.to_owned(),
            value,
        }
    }

    #[test]
    fn a_graphic_can_be_drawn_when_its_words_fit_and_its_numbers_are_numbers() {
        let comparison = |values: Vec<Labelled>| Graphic::Comparison {
            title: "Damage".to_owned(),
            values,
            unit: "hp".to_owned(),
        };
        let two = vec![value("Before", 900.0), value("After", 120.0)];

        assert!(comparison(two.clone()).can_be_drawn());
        for wrong in [
            comparison(vec![value("Alone", 1.0)]),
            comparison(vec![value("Before", 900.0), value(" ", 1.0)]),
            comparison(vec![value("Before", 900.0), value("After", -1.0)]),
            comparison(vec![value("Before", 900.0), value("After", f64::NAN)]),
            comparison(vec![value("Before", 900.0), value(&"a".repeat(61), 1.0)]),
            comparison(vec![value("Before", 900.0), value("Af\nter", 1.0)]),
            Graphic::Steps {
                title: "Why".to_owned(),
                steps: vec!["One".to_owned()],
            },
        ] {
            assert!(!wrong.can_be_drawn(), "{wrong:?}");
        }
    }
}
