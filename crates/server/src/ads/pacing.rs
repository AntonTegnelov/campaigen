//! Whether the ads of a campaign or group keep within its plan until it
//! ends. The daily planning run proposes lower budgets where they would
//! not, and the inbox points out ads that still run when nothing is left.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;
use sqlx::PgPool;
use time::{Date, Duration};
use ts_rs::TS;
use uuid::Uuid;

use super::budgets::{self, AdBudgetChangeInput, AdBudgetError};
use crate::contracts::{self, Commitment};
use crate::money::ledger::CostCategory;
use crate::money::overview::{self, BudgetOverview, Totals};
use crate::money::{Currency, Money, Target};
use crate::planning::campaigns;
use crate::text::Note;

/// How long the run waits before it proposes a budget for the same ad
/// campaign again.
const PROPOSE_AGAIN_AFTER: Duration = Duration::days(7);

/// Ads that still run although nothing is left of what was planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AdsOverPlan {
    /// The campaign or group the plan is for.
    pub target: Target,
    /// Its name; a group's after its campaign's.
    pub name: String,
    pub planned: Money,
    /// Spent, or owed under signed contracts.
    pub used: Money,
    pub ad_campaigns: Vec<String>,
}

/// An ad campaign the platform runs, of an account it gives access to.
#[derive(Debug, Clone)]
struct RunningAd {
    id: Uuid,
    name: String,
    target: Target,
    currency: Currency,
    /// None for a budget shared with other ad campaigns or for its whole
    /// run, of which it is not known how much goes to the plan.
    daily_minor: Option<i64>,
    charged_from: Date,
    /// The last day whose cost is in the ledger.
    read_through: Option<Date>,
    /// Whether the run may propose a budget for it now.
    proposable: bool,
}

impl RunningAd {
    /// The days before `today` that it is charged and whose cost is not in
    /// the ledger yet.
    fn unread_days(&self, today: Date) -> i64 {
        let from = self.read_through.map_or(self.charged_from, |read| {
            self.charged_from.max(read + Duration::days(1))
        });
        (today - from).whole_days().max(0)
    }

    /// The days from `today` to `ends_on` that it is charged.
    fn days_ahead(&self, today: Date, ends_on: Date) -> i64 {
        ((ends_on - today.max(self.charged_from)).whole_days() + 1).max(0)
    }
}

/// What was planned for a campaign or group and is left of it, in one
/// currency.
struct Scope<'a> {
    target: Target,
    name: String,
    /// What it includes: itself, and a campaign's groups.
    within: Vec<Target>,
    currency: &'a Currency,
    planned: i64,
    /// Spent, or owed under signed contracts.
    used: i64,
}

impl Scope<'_> {
    fn left(&self) -> i64 {
        self.planned - self.used
    }

    fn money(&self, amount_minor: i64) -> Money {
        Money {
            amount_minor,
            currency: self.currency.clone(),
        }
    }

    fn ads<'b>(&self, ads: &'b [RunningAd]) -> Vec<&'b RunningAd> {
        ads.iter()
            .filter(|ad| ad.currency == *self.currency && self.within.contains(&ad.target))
            .collect()
    }
}

/// A campaign's plan in one currency, and those of its groups. Either may
/// have none.
struct CampaignPlan<'a> {
    ends_on: Option<Date>,
    whole: Option<Scope<'a>>,
    groups: Vec<Scope<'a>>,
}

/// The organisation's plan and running ads.
struct Plan {
    overview: BudgetOverview,
    commitments: Vec<Commitment>,
    ends: HashMap<Uuid, Date>,
    ads: Vec<RunningAd>,
}

/// A lower budget for an ad campaign, and why.
struct Lowered {
    ad_campaign_id: Uuid,
    daily_minor: i64,
    reason: String,
}

fn in_currency(amounts: &[Money], currency: &Currency) -> i64 {
    amounts
        .iter()
        .find(|money| money.currency == *currency)
        .map_or(0, |money| money.amount_minor)
}

impl Plan {
    async fn load(db: &PgPool, organisation_id: Uuid, today: Date) -> Result<Self, sqlx::Error> {
        let ads = sqlx::query!(
            r#"select c.id, c.name, c.brand_id, c.campaign_id, c.group_id, c.daily_budget_minor,
                      c.charged_from as "charged_from!", c.read_through, a.currency,
                      (c.run_proposed_on is null or c.run_proposed_on <= $2)
                      and not exists (select 1 from ad_budget_changes b
                                      where b.ad_campaign_id = c.id and b.status <> 'applied')
                          as "proposable!"
               from ad_campaigns c join ad_accounts a on a.id = c.ad_account_id
               where c.organisation_id = $1 and c.running and not a.needs_reconnect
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
            currency: Currency::stored(&row.currency),
            daily_minor: row.daily_budget_minor,
            charged_from: row.charged_from,
            read_through: row.read_through,
            proposable: row.proposable,
        })
        .collect();
        Ok(Self {
            overview: overview::overview(db, organisation_id).await?,
            commitments: contracts::commitments(db, organisation_id).await?,
            ends: campaigns::list(db, organisation_id)
                .await?
                .into_iter()
                .filter_map(|campaign| Some((campaign.id, campaign.ends_on?)))
                .collect(),
            ads,
        })
    }

    /// Every campaign's plan, once per currency ads run in.
    fn campaigns(&self) -> Vec<CampaignPlan<'_>> {
        let currencies: BTreeSet<&Currency> = self.ads.iter().map(|ad| &ad.currency).collect();
        let mut plans = Vec::new();
        for campaign in self
            .overview
            .brands
            .iter()
            .flat_map(|brand| &brand.campaigns)
        {
            let groups = campaign.groups.iter().map(|group| Target::Group(group.id));
            let within: Vec<Target> = std::iter::once(Target::Campaign(campaign.id))
                .chain(groups)
                .collect();
            for currency in &currencies {
                plans.push(CampaignPlan {
                    ends_on: self.ends.get(&campaign.id).copied(),
                    whole: self.scope(
                        Target::Campaign(campaign.id),
                        campaign.name.clone(),
                        within.clone(),
                        &campaign.totals,
                        currency,
                    ),
                    groups: campaign
                        .groups
                        .iter()
                        .filter_map(|group| {
                            self.scope(
                                Target::Group(group.id),
                                format!("{} / {}", campaign.name, group.name),
                                vec![Target::Group(group.id)],
                                &group.totals,
                                currency,
                            )
                        })
                        .collect(),
                });
            }
        }
        plans
    }

    /// What was planned and used in `currency`; none when nothing was
    /// planned.
    fn scope<'a>(
        &self,
        target: Target,
        name: String,
        within: Vec<Target>,
        totals: &Totals,
        currency: &'a Currency,
    ) -> Option<Scope<'a>> {
        let planned = in_currency(&totals.planned, currency);
        if planned == 0 {
            return None;
        }
        Some(Scope {
            planned,
            used: in_currency(&totals.spent, currency) + self.owed(&within, currency),
            target,
            name,
            within,
            currency,
        })
    }

    /// The fees of signed contracts that are not paid. What was paid to a
    /// contact as creator fees counts against that contact's fees only.
    fn owed(&self, within: &[Target], currency: &Currency) -> i64 {
        let mut fees: HashMap<Uuid, i64> = HashMap::new();
        for commitment in &self.commitments {
            if commitment.fee.currency == *currency
                && within.contains(&Target::Group(commitment.group_id))
            {
                *fees.entry(commitment.party_id).or_default() += commitment.fee.amount_minor;
            }
        }
        for entry in &self.overview.entries {
            if entry.category == CostCategory::CreatorFees
                && entry.amount.currency == *currency
                && within.contains(&entry.target)
                && let Some(owed) = entry.party_id.and_then(|party| fees.get_mut(&party))
            {
                *owed -= entry.amount.amount_minor;
            }
        }
        fees.into_values().map(|owed| owed.max(0)).sum()
    }
}

impl CampaignPlan<'_> {
    /// Daily budgets that keep the campaign's and its groups' ads within
    /// what is left until the campaign ends: first each group's, then the
    /// campaign's from what the groups' leave. None for ads that fit, give
    /// or take a tenth, and none where nothing is left, which is for a
    /// member to stop.
    fn lowered(&self, ads: &[RunningAd], today: Date) -> Vec<Lowered> {
        let Some(ends_on) = self.ends_on.filter(|ends_on| *ends_on >= today) else {
            return Vec::new();
        };
        if self.whole.as_ref().is_some_and(|whole| whole.left() <= 0) {
            return Vec::new();
        }
        let mut lowered: HashMap<Uuid, Lowered> = HashMap::new();
        let mut stopped: HashSet<Uuid> = HashSet::new();
        for scope in self.groups.iter().chain(&self.whole) {
            let daily: Vec<(&RunningAd, i64)> = scope
                .ads(ads)
                .into_iter()
                .filter_map(|ad| {
                    let budget = ad.daily_minor?;
                    Some((
                        ad,
                        lowered.get(&ad.id).map_or(budget, |low| low.daily_minor),
                    ))
                })
                .collect();
            // An ad campaign whose cost was never read since it was linked
            // may have spent anything; the next run knows.
            if daily
                .iter()
                .any(|(ad, _)| ad.read_through.is_none() && ad.charged_from < today)
            {
                continue;
            }
            let unread: i64 = daily
                .iter()
                .filter_map(|(ad, _)| Some(ad.daily_minor? * ad.unread_days(today)))
                .sum();
            let left = i128::from(scope.left() - unread);
            if left <= 0 {
                stopped.extend(daily.iter().map(|(ad, _)| ad.id));
                continue;
            }
            let ahead: i64 = daily
                .iter()
                .map(|(ad, budget)| budget * ad.days_ahead(today, ends_on))
                .sum();
            if i128::from(ahead) * 10 <= left * 11 {
                continue;
            }
            let reason = format!(
                "{} has {} planned, of which {} is spent, owed under signed contracts or not \
                 read from the ad account yet. It ends on {ends_on}: until then its ads would \
                 spend {}, and {} is left.",
                scope.name,
                scope.money(scope.planned),
                scope.money(scope.used + unread),
                scope.money(ahead),
                scope.money(scope.left() - unread)
            );
            for (ad, budget) in daily {
                let fits = i128::from(budget) * left / i128::from(ahead);
                lowered.insert(
                    ad.id,
                    Lowered {
                        ad_campaign_id: ad.id,
                        daily_minor: i64::try_from(fits).expect("it is less than the budget"),
                        reason: reason.clone(),
                    },
                );
            }
        }
        lowered
            .into_values()
            .filter(|low| low.daily_minor > 0 && !stopped.contains(&low.ad_campaign_id))
            .collect()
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
    let over = |scope: &Scope| {
        let ad_campaigns: Vec<String> = scope
            .ads(&plan.ads)
            .into_iter()
            .filter(|ad| ad.charged_from <= today)
            .map(|ad| ad.name.clone())
            .collect();
        (scope.left() <= 0 && !ad_campaigns.is_empty()).then(|| AdsOverPlan {
            target: scope.target,
            name: scope.name.clone(),
            planned: scope.money(scope.planned),
            used: scope.money(scope.used),
            ad_campaigns,
        })
    };
    Ok(plan
        .campaigns()
        .iter()
        .flat_map(|campaign| match campaign.whole.as_ref().and_then(over) {
            Some(whole) => vec![whole],
            None => campaign.groups.iter().filter_map(over).collect(),
        })
        .collect())
}

/// Proposes lower budgets for the ads that would spend more than is left of
/// their campaign's or group's plan until it ends. An ad campaign with a
/// change waiting, or one the run proposed a budget for in the last week,
/// is left out. Returns how many it proposed.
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
    let mut lowered: HashMap<Uuid, Lowered> = plan
        .campaigns()
        .iter()
        .flat_map(|campaign| campaign.lowered(&plan.ads, today))
        .map(|low| (low.ad_campaign_id, low))
        .collect();
    let mut proposed = 0;
    for ad in plan.ads.iter().filter(|ad| ad.proposable) {
        let Some(low) = lowered.remove(&ad.id) else {
            continue;
        };
        let input = AdBudgetChangeInput {
            to_minor: low.daily_minor,
            reason: Note::parse(&low.reason)
                .expect("names are short, so the reason is a short note"),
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
