//! Dates and campaign days. A plan counts in whole days: campaign day 1 is
//! the campaign's first day, and lengths are numbers of days.

use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use time::{Date, Duration};

/// A day count or day number: at least 1, at most 65535.
pub type Days = NonZeroU16;

/// A calendar date in the years 2000 to 2200. Plans never need dates
/// outside that range, and the bound means that adding any [`Days`] to a
/// plan date stays far inside what [`Date`] can represent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "Date")]
pub struct PlanDate(Date);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("dates must fall in the years 2000 to 2200")]
pub struct DateOutOfRange;

impl PlanDate {
    pub fn new(date: Date) -> Result<Self, DateOutOfRange> {
        if (2000..=2200).contains(&date.year()) {
            Ok(Self(date))
        } else {
            Err(DateOutOfRange)
        }
    }

    /// A date read back from the database, where only checked dates are
    /// stored.
    pub(crate) fn stored(date: Date) -> Self {
        Self::new(date).expect("only range-checked plan dates are stored")
    }

    #[must_use]
    pub fn date(self) -> Date {
        self.0
    }

    /// The calendar date of campaign day `day`, counting this date as day 1.
    #[must_use]
    pub fn day(self, day: Days) -> Date {
        self.0 + Duration::days(i64::from(day.get()) - 1)
    }
}

impl TryFrom<Date> for PlanDate {
    type Error = DateOutOfRange;

    fn try_from(date: Date) -> Result<Self, Self::Error> {
        Self::new(date)
    }
}

/// The last day of a span that starts on `first` and lasts `length` days.
#[must_use]
pub fn last_day(first: Date, length: Days) -> Date {
    first + Duration::days(i64::from(length.get()) - 1)
}

/// A day count read back from the database, where check constraints keep it
/// within `1..=65535`.
pub(super) fn stored_days(value: i32) -> Days {
    u16::try_from(value)
        .ok()
        .and_then(Days::new)
        .expect("check constraints keep stored day counts within 1..=65535")
}

#[must_use]
pub fn days_column(days: Days) -> i32 {
    i32::from(days.get())
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn plan_dates_are_limited_to_the_years_2000_to_2200() {
        assert!(PlanDate::new(date!(2000 - 01 - 01)).is_ok());
        assert!(PlanDate::new(date!(2200 - 12 - 31)).is_ok());
        assert_eq!(PlanDate::new(date!(1999 - 12 - 31)), Err(DateOutOfRange));
        assert_eq!(PlanDate::new(date!(2201 - 01 - 01)), Err(DateOutOfRange));
    }

    #[test]
    fn day_one_is_the_date_itself() {
        let start = PlanDate::new(date!(2027 - 03 - 01)).unwrap();

        assert_eq!(start.day(Days::MIN), date!(2027 - 03 - 01));
        assert_eq!(start.day(Days::new(7).unwrap()), date!(2027 - 03 - 07));
    }

    #[test]
    fn the_furthest_day_from_the_latest_date_is_representable() {
        let latest = PlanDate::new(date!(2200 - 12 - 31)).unwrap();

        assert!(last_day(latest.day(Days::MAX), Days::MAX).year() < 2600);
    }
}
