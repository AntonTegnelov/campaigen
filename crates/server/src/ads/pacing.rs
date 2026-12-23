//! Whether the ads of a campaign or group keep within its plan until it
//! ends. The daily planning run proposes lower budgets where they would
//! not, and the inbox points out ads that still run when nothing is left.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use sqlx::PgPool;
use time::{Date, Duration};
use ts_rs::TS;
use uuid::Uuid;

use super::budgets::{self, AdBudgetChangeInput, AdBudgetError};
use crate::money::ledger::CostCategory;
use crate::money::overview::{self, BudgetOverview, Totals};
use crate::money::{Currency, Money, Target};
use crate::planning::campaigns::{self, Campaign};
use crate::text::Note;

/// How long the run waits before it proposes a budget for the same ad
/// campaign again.
const PROPOSE_AGAIN_AFTER: Duration = Duration::days(7);

/// Ads that still run although nothing is left of what was planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AdsOverPlan {
    /// The campaign, or the campaign and group, the plan is for.
    pub planned_for: String,
    pub planned: Money,
    /// Spent, or owed under signed contracts.
    pub used: Money,
    pub ad_campaigns: Vec<String>,
}

/// An ad campaign the platform runs on a daily budget of its own.
#[derive(Debug, Clone)]
struct RunningAd {
    id: Uuid,
    name: String,
    target: Target,
    daily_minor: i64,
    currency: Currency,
    /// Whether the run may propose a budget for it now.
    proposable: bool,
}

/// How the ads of a campaign or group go with its plan, in one currency.
struct Pace<'a> {
    /// The campaign it is of, or is a group of.
    campaign_id: Uuid,
    of_group: bool,
    planned_for: String,
    ends_on: Date,
    /// From today, both included.
    days_left: i64,
    planned: i64,
    used: i64,
    currency: &'a Currency,
    ads: Vec<&'a RunningAd>,
}

impl Pace<'_> {
    fn left(&self) -> i64 {
        self.planned - self.used
    }

    /// What the ads spend until the end on the budgets they have.
    fn ahead(&self) -> i64 {
        self.ads.iter().map(|ad| ad.daily_minor).sum::<i64>() * self.days_left
    }

    fn money(&self, amount_minor: i64) -> Money {
        Money {
            amount_minor,
            currency: self.currency.clone(),
        }
    }

    /// Budgets that fit what is left, each ad's lowered in proportion;
    /// none when the ads fit already, give or take a tenth, or when nothing
    /// is left to spread.
    fn lowered(&self) -> Vec<(Uuid, i64)> {
        let (left, ahead) = (i128::from(self.left()), i128::from(self.ahead()));
        if left <= 0 || ahead * 10 <= left * 11 {
            return Vec::new();
        }
        self.ads
            .iter()
            .map(|ad| {
                let fits = i128::from(ad.daily_minor) * left / ahead;
                (
                    ad.id,
                    i64::try_from(fits).expect("it is less than the budget it lowers"),
                )
            })
            .filter(|(_, daily_minor)| *daily_minor > 0)
            .collect()
    }

    fn reason(&self) -> String {
        format!(
            "{} has {} planned, and {} is spent or owed under signed contracts. It ends on {}: \
             until then its ads would spend {} on the budgets they have, and {} is left.",
            self.planned_for,
            self.money(self.planned),
            self.money(self.used),
            self.ends_on,
            self.money(self.ahead()),
            self.money(self.left())
        )
    }
}

fn in_currency(amounts: &[Money], currency: &Currency) -> i64 {
    amounts
        .iter()
        .find(|money| money.currency == *currency)
        .map_or(0, |money| money.amount_minor)
}

/// The paces of every campaign that has an end and has not ended, and of
/// its groups, where money is planned and ads run in the same currency.
fn paces<'a>(
    overview: &'a BudgetOverview,
    campaigns: &[Campaign],
    ads: &'a [RunningAd],
    today: Date,
) -> Vec<Pace<'a>> {
    let ends: HashMap<Uuid, Date> = campaigns
        .iter()
        .filter_map(|campaign| Some((campaign.id, campaign.ends_on?)))
        .filter(|(_, ends_on)| *ends_on >= today)
        .collect();
    let mut paces = Vec::new();
    let mut add = |campaign_id: Uuid,
                   planned_for: &str,
                   ends_on: Date,
                   totals: &'a Totals,
                   within: &[Target]| {
        for planned in &totals.planned {
            let currency = &planned.currency;
            let ads: Vec<&RunningAd> = ads
                .iter()
                .filter(|ad| ad.currency == *currency && within.contains(&ad.target))
                .collect();
            if ads.is_empty() {
                continue;
            }
            // A fee that was paid is both committed and spent.
            let fees_paid: i64 = overview
                .entries
                .iter()
                .filter(|entry| {
                    entry.category == CostCategory::CreatorFees
                        && entry.amount.currency == *currency
                        && within.contains(&entry.target)
                })
                .map(|entry| entry.amount.amount_minor)
                .sum();
            let owed = (in_currency(&totals.committed, currency) - fees_paid).max(0);
            paces.push(Pace {
                campaign_id,
                of_group: matches!(within, [Target::Group(_)]),
                planned_for: planned_for.to_owned(),
                ends_on,
                days_left: (ends_on - today).whole_days() + 1,
                planned: planned.amount_minor,
                used: in_currency(&totals.spent, currency) + owed,
                currency,
                ads,
            });
        }
    };
    for campaign in overview.brands.iter().flat_map(|brand| &brand.campaigns) {
        let Some(ends_on) = ends.get(&campaign.id).copied() else {
            continue;
        };
        let groups = campaign.groups.iter().map(|group| Target::Group(group.id));
        let within: Vec<Target> = std::iter::once(Target::Campaign(campaign.id))
            .chain(groups)
            .collect();
        add(
            campaign.id,
            &campaign.name,
            ends_on,
            &campaign.totals,
            &within,
        );
        for group in &campaign.groups {
            add(
                campaign.id,
                &format!("{} / {}", campaign.name, group.name),
                ends_on,
                &group.totals,
                &[Target::Group(group.id)],
            );
        }
    }
    paces
}

/// The organisation's plan and running ads, as `paces` compares them.
struct Plan {
    overview: BudgetOverview,
    campaigns: Vec<Campaign>,
    ads: Vec<RunningAd>,
}

impl Plan {
    async fn load(db: &PgPool, organisation_id: Uuid, today: Date) -> Result<Self, sqlx::Error> {
        let ads = sqlx::query!(
            r#"select c.id, c.name, c.brand_id, c.campaign_id, c.group_id,
                      c.daily_budget_minor as "daily_budget_minor!", a.currency,
                      (c.run_proposed_on is null or c.run_proposed_on <= $2)
                      and not exists (select 1 from ad_budget_changes b
                                      where b.ad_campaign_id = c.id and b.status <> 'applied')
                          as "proposable!"
               from ad_campaigns c join ad_accounts a on a.id = c.ad_account_id
               where c.organisation_id = $1 and c.running and c.budget_kind = 'daily'
                 and num_nonnulls(c.brand_id, c.campaign_id, c.group_id) = 1
               order by c.name, c.id"#,
            organisation_id,
            today - PROPOSE_AGAIN_AFTER
        )
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| RunningAd {
            id: row.id,
            name: row.name,
            target: Target::from_columns(row.brand_id, row.campaign_id, row.group_id),
            daily_minor: row.daily_budget_minor,
            currency: Currency::stored(&row.currency),
            proposable: row.proposable,
        })
        .collect();
        Ok(Self {
            overview: overview::overview(db, organisation_id).await?,
            campaigns: campaigns::list(db, organisation_id).await?,
            ads,
        })
    }
}

/// The campaigns and groups whose ads still run on `today` although
/// nothing is left of what was planned for them. A campaign's ads include
/// its groups', so its groups are not named beside it.
///
/// # Errors
///
/// Fails when the database does.
pub async fn ads_over_plan(
    db: &PgPool,
    organisation_id: Uuid,
    today: Date,
) -> Result<Vec<AdsOverPlan>, sqlx::Error> {
    let plan = Plan::load(db, organisation_id, today).await?;
    let over: Vec<Pace> = paces(&plan.overview, &plan.campaigns, &plan.ads, today)
        .into_iter()
        .filter(|pace| pace.left() <= 0)
        .collect();
    let campaigns: HashSet<(Uuid, &str)> = over
        .iter()
        .filter(|pace| !pace.of_group)
        .map(|pace| (pace.campaign_id, pace.currency.as_str()))
        .collect();
    Ok(over
        .into_iter()
        .filter(|pace| {
            !pace.of_group || !campaigns.contains(&(pace.campaign_id, pace.currency.as_str()))
        })
        .map(|pace| AdsOverPlan {
            planned: pace.money(pace.planned),
            used: pace.money(pace.used),
            ad_campaigns: pace.ads.iter().map(|ad| ad.name.clone()).collect(),
            planned_for: pace.planned_for,
        })
        .collect())
}

/// Proposes lower budgets for the ads that would spend more than is left of
/// their campaign's or group's plan until it ends, the lower one where both
/// ask for one. An ad campaign with a change waiting, or one the run
/// proposed a budget for in the last week, is left out. Returns how many it
/// proposed.
///
/// # Errors
///
/// Fails when the database does.
///
/// # Panics
///
/// Never: the reason is far shorter than a note may be.
pub async fn propose_lower_budgets(
    db: &PgPool,
    organisation_id: Uuid,
    today: Date,
) -> Result<usize, sqlx::Error> {
    let plan = Plan::load(db, organisation_id, today).await?;
    let mut lowest: HashMap<Uuid, (i64, String)> = HashMap::new();
    for pace in paces(&plan.overview, &plan.campaigns, &plan.ads, today) {
        for (ad, daily_minor) in pace.lowered() {
            if lowest
                .get(&ad)
                .is_none_or(|(known, _)| daily_minor < *known)
            {
                lowest.insert(ad, (daily_minor, pace.reason()));
            }
        }
    }
    let mut proposed = 0;
    for ad in plan.ads.iter().filter(|ad| ad.proposable) {
        let Some((to_minor, reason)) = lowest.remove(&ad.id) else {
            continue;
        };
        let input = AdBudgetChangeInput {
            to_minor,
            reason: Note::parse(&reason).expect("names are short, so the reason is a short note"),
        };
        match budgets::propose(db, organisation_id, ad.id, None, &input).await {
            Ok(()) => proposed += 1,
            Err(AdBudgetError::Database(error)) => return Err(error),
            // A member changed the ad campaign or proposed a budget since
            // the plan was read.
            Err(error) => {
                tracing::info!(ad_campaign = %ad.id, %error, "no budget was proposed");
                continue;
            }
        }
        sqlx::query!(
            "update ad_campaigns set run_proposed_on = $2 where id = $1",
            ad.id,
            today
        )
        .execute(db)
        .await?;
    }
    Ok(proposed)
}
