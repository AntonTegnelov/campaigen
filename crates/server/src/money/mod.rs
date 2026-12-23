//! Money: budget lines that plan it, the ledger that records it, and the
//! overview that adds both up through the planning hierarchy.

pub mod budget_lines;
pub mod ledger;
pub mod overview;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use ts_rs::TS;
use uuid::Uuid;

/// The largest amount accepted, in minor units (ten billion in a currency
/// with two decimals). The bound keeps every sum the overview computes far
/// inside `i64`.
pub const MAX_AMOUNT_MINOR: i64 = 1_000_000_000_000;

/// An ISO 4217 currency code such as `SEK`: three upper-case letters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Currency(String);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("a currency is three upper-case letters, such as SEK")]
pub struct InvalidCurrency;

impl Currency {
    pub fn parse(raw: &str) -> Result<Self, InvalidCurrency> {
        if raw.len() == 3 && raw.bytes().all(|byte| byte.is_ascii_uppercase()) {
            Ok(Self(raw.to_owned()))
        } else {
            Err(InvalidCurrency)
        }
    }

    /// A code read back from the database, where a check constraint keeps
    /// it valid.
    pub(crate) fn stored(raw: &str) -> Self {
        Self::parse(raw).expect("the currency check constraint keeps stored codes valid")
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// How many decimals the currency's minor units have, by ISO 4217. The
    /// web app has the same list in `web/src/lib/currency-decimals.json`.
    fn decimals(&self) -> u32 {
        match self.as_str() {
            "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF"
            | "UGX" | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
            "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
            "CLF" | "UYW" => 4,
            _ => 2,
        }
    }

    /// An amount in millionths of the currency in its minor units, rounded
    /// to the nearest, a half upwards.
    pub(crate) fn minor_from_micros(&self, micros: i64) -> i64 {
        let micros_per_minor = 10_i64.pow(6 - self.decimals());
        (micros + micros_per_minor / 2).div_euclid(micros_per_minor)
    }

    /// An amount in the currency's minor units in millionths of it. The
    /// amount is at most [`MAX_AMOUNT_MINOR`].
    pub(crate) fn micros_from_minor(&self, minor: i64) -> i64 {
        minor * 10_i64.pow(6 - self.decimals())
    }
}

impl TryFrom<String> for Currency {
    type Error = InvalidCurrency;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

/// An amount of one currency, in its minor units (öre, cents).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Money {
    /// A JSON number: amounts stay within [`MAX_AMOUNT_MINOR`], far inside
    /// the integers JavaScript represents exactly.
    #[ts(type = "number")]
    pub amount_minor: i64,
    #[ts(as = "String")]
    pub currency: Currency,
}

impl std::fmt::Display for Money {
    /// With the currency's decimals, such as `1234.50 SEK`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let decimals = self.currency.decimals() as usize;
        let sign = if self.amount_minor < 0 { "-" } else { "" };
        let digits = format!(
            "{:0width$}",
            self.amount_minor.unsigned_abs(),
            width = decimals + 1
        );
        let (whole, fraction) = digits.split_at(digits.len() - decimals);
        let point = if decimals > 0 { "." } else { "" };
        write!(
            f,
            "{sign}{whole}{point}{fraction} {}",
            self.currency.as_str()
        )
    }
}

/// Amounts in several currencies, kept apart because nothing converts
/// between them. Listed by currency code; currencies that add up to zero
/// are left out.
fn totals_by_currency<'a>(amounts: impl IntoIterator<Item = &'a Money>) -> Vec<Money> {
    let mut sums: BTreeMap<&Currency, i64> = BTreeMap::new();
    for money in amounts {
        *sums.entry(&money.currency).or_insert(0) += money.amount_minor;
    }
    sums.into_iter()
        .filter(|(_, amount_minor)| *amount_minor != 0)
        .map(|(currency, amount_minor)| Money {
            amount_minor,
            currency: currency.clone(),
        })
        .collect()
}

/// What a budget line or a ledger entry is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
#[ts(export)]
pub enum Target {
    Brand(Uuid),
    Campaign(Uuid),
    Group(Uuid),
}

impl Target {
    pub(crate) fn from_columns(
        brand_id: Option<Uuid>,
        campaign_id: Option<Uuid>,
        group_id: Option<Uuid>,
    ) -> Self {
        match (brand_id, campaign_id, group_id) {
            (Some(id), None, None) => Self::Brand(id),
            (None, Some(id), None) => Self::Campaign(id),
            (None, None, Some(id)) => Self::Group(id),
            _ => unreachable!("a check constraint keeps exactly one target column set"),
        }
    }

    /// Like [`Target::from_columns`], where no column is set when there is
    /// no target.
    pub(crate) fn from_optional_columns(
        brand_id: Option<Uuid>,
        campaign_id: Option<Uuid>,
        group_id: Option<Uuid>,
    ) -> Option<Self> {
        match (brand_id, campaign_id, group_id) {
            (None, None, None) => None,
            _ => Some(Self::from_columns(brand_id, campaign_id, group_id)),
        }
    }

    /// The brand, campaign and group columns, exactly one of them set.
    pub(crate) fn columns(self) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>) {
        match self {
            Self::Brand(id) => (Some(id), None, None),
            Self::Campaign(id) => (None, Some(id), None),
            Self::Group(id) => (None, None, Some(id)),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MoneyError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    InvalidAmount(&'static str),
    /// A correction must use the corrected entry's currency, target and
    /// party.
    #[error("{0}")]
    InvalidCorrection(&'static str),
    #[error("the entry has already been corrected")]
    AlreadyCorrected,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Maps a failed write that names a brand, campaign, group, party or entry: a
/// foreign key violation means one of them is not in this organisation.
fn unknown_reference_or_database(error: sqlx::Error) -> MoneyError {
    let is_foreign_key_violation = error
        .as_database_error()
        .is_some_and(|database_error| database_error.kind() == ErrorKind::ForeignKeyViolation);
    if is_foreign_key_violation {
        MoneyError::NotFound
    } else {
        MoneyError::Database(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn money(amount_minor: i64, currency: &str) -> Money {
        Money {
            amount_minor,
            currency: Currency::parse(currency).unwrap(),
        }
    }

    #[test]
    fn currencies_are_three_upper_case_letters() {
        assert!(Currency::parse("SEK").is_ok());
        for raw in ["sek", "SE", "SEKK", "S3K", "ÅÄÖ"] {
            assert_eq!(Currency::parse(raw), Err(InvalidCurrency), "{raw}");
        }
    }

    #[test]
    fn millionths_become_minor_units_of_the_currency() {
        let minor =
            |currency: &str, micros| Currency::parse(currency).unwrap().minor_from_micros(micros);

        assert_eq!(minor("SEK", 12_340_000), 1_234);
        assert_eq!(minor("SEK", 4_999), 0);
        assert_eq!(minor("SEK", 5_000), 1);
        assert_eq!(minor("JPY", 12_340_000), 12);
        assert_eq!(minor("KWD", 1_234_500), 1_235);
        let sek = Currency::parse("SEK").unwrap();
        assert_eq!(sek.micros_from_minor(1_234), 12_340_000);
    }

    #[test]
    fn the_web_app_shows_every_currency_with_the_decimals_it_is_stored_with() {
        let shown: BTreeMap<String, u32> = serde_json::from_str(include_str!(
            "../../../../web/src/lib/currency-decimals.json"
        ))
        .unwrap();

        let letters = || 'A'..='Z';
        for code in letters()
            .flat_map(|a| letters().map(move |b| (a, b)))
            .flat_map(|(a, b)| letters().map(move |c| String::from_iter([a, b, c])))
        {
            let currency = Currency::parse(&code).unwrap();

            assert_eq!(
                currency.decimals(),
                shown.get(&code).copied().unwrap_or(2),
                "{code}"
            );
        }
    }

    #[test]
    fn money_is_written_with_its_currencys_decimals() {
        assert_eq!(money(123_450, "SEK").to_string(), "1234.50 SEK");
        assert_eq!(money(-5, "SEK").to_string(), "-0.05 SEK");
        assert_eq!(money(1_234, "JPY").to_string(), "1234 JPY");
    }

    #[test]
    fn totals_are_kept_per_currency() {
        let amounts = [money(500, "SEK"), money(300, "USD"), money(250, "SEK")];

        assert_eq!(
            totals_by_currency(&amounts),
            [money(750, "SEK"), money(300, "USD")]
        );
    }

    #[test]
    fn a_currency_that_adds_up_to_zero_is_left_out() {
        let amounts = [money(500, "SEK"), money(-500, "SEK"), money(1, "USD")];

        assert_eq!(totals_by_currency(&amounts), [money(1, "USD")]);
    }
}
