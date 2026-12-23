//! An ad platform a test scripts, for reading spend and changing budgets.

use std::sync::Mutex;

use campaigen_server::ads::{
    AdCampaign, AdCampaignsFuture, AdConnectionFuture, AdPlatform, AdPlatformError, BudgetChange,
    BudgetChangeError, BudgetChangeFuture, DailyCost, DailyCostsFuture, PlatformBudget,
};
use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use serde_json::{Value, json};
use time::Date;

/// The criteria of a group that looks for no creators.
pub fn no_criteria() -> Value {
    json!({
        "categories": [], "languages": [], "min_average_viewers": null,
        "max_average_viewers": null, "min_hours_per_week": null, "youtube_terms": [],
        "min_average_views": null, "max_average_views": null
    })
}

/// A platform with the ad campaign Launch, whose costs a test sets.
#[derive(Default)]
pub struct FakePlatform {
    /// Costs in whole units of the currency per day.
    pub costs: Mutex<Vec<(Date, i64)>>,
    /// Answered instead of the campaigns, once.
    pub failure: Mutex<Option<AdPlatformError>>,
    /// The periods asked about.
    pub asks: Mutex<Vec<(Date, Date)>>,
    /// What the ad campaign may spend; 50 a day when none is set.
    pub budget: Mutex<Option<PlatformBudget>>,
    /// Whether the ad campaign was deleted, so it is not listed.
    pub deleted: Mutex<bool>,
    /// Whether the ad campaign is paused.
    pub paused: Mutex<bool>,
    /// Answered instead of changing the budget, once.
    pub refusal: Mutex<Option<BudgetChangeError>>,
    /// The budgets it was asked to change to, in minor units.
    pub changes: Mutex<Vec<i64>>,
}

impl AdPlatform for FakePlatform {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("reading spend connects nothing")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> AdConnectionFuture<'_> {
        unreachable!("reading spend connects nothing")
    }

    fn campaigns<'a>(&'a self, external_id: &'a str, grant: &'a str) -> AdCampaignsFuture<'a> {
        assert_eq!((external_id, grant), ("11", "grant"));
        let budget = self
            .budget
            .lock()
            .unwrap()
            .unwrap_or(PlatformBudget::Daily { micros: 50_000_000 });
        let answer = match self.failure.lock().unwrap().take() {
            Some(error) => Err(error),
            None if *self.deleted.lock().unwrap() => Ok(Vec::new()),
            None => Ok(vec![AdCampaign {
                campaign_id: "5".to_owned(),
                name: "Launch ads".to_owned(),
                running: !*self.paused.lock().unwrap(),
                budget,
            }]),
        };
        Box::pin(async move { answer })
    }

    fn daily_costs<'a>(
        &'a self,
        _external_id: &'a str,
        _grant: &'a str,
        from: Date,
        until: Date,
    ) -> DailyCostsFuture<'a> {
        self.asks.lock().unwrap().push((from, until));
        let costs = self
            .costs
            .lock()
            .unwrap()
            .iter()
            .filter(|(day, _)| (from..=until).contains(day))
            .map(|(day, units)| DailyCost {
                campaign_id: "5".to_owned(),
                day: *day,
                cost_micros: units * 1_000_000,
            })
            .collect();
        Box::pin(async move { Ok(costs) })
    }

    fn change_daily_budget<'a>(
        &'a self,
        external_id: &'a str,
        grant: &'a str,
        change: BudgetChange<'a>,
    ) -> BudgetChangeFuture<'a> {
        assert_eq!((external_id, grant), ("11", "grant"));
        assert_eq!(change.campaign_id, "5");
        self.changes.lock().unwrap().push(change.to_minor);
        let answer = self.refusal.lock().unwrap().take().map_or(Ok(()), Err);
        Box::pin(async move { answer })
    }
}
