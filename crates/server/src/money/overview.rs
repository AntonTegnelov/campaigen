//! The budget overview: planned, committed and spent money added up through the
//! planning hierarchy (group, campaign, brand, organisation). Totals are
//! computed on every request, never stored.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

use super::budget_lines::{self, BudgetLine};
use super::ledger::{self, LedgerEntry};
use super::{Money, Target, totals_by_currency};
use crate::contracts::{self, Commitment};
use crate::planning::brands::{self, Brand};
use crate::planning::campaigns::{self, Campaign};
use crate::planning::groups::{self, GroupInCampaign};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Totals {
    pub planned: Vec<Money>,
    /// The fees of signed contracts.
    pub committed: Vec<Money>,
    pub spent: Vec<Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct GroupBudget {
    pub id: Uuid,
    pub name: String,
    pub totals: Totals,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct CampaignBudget {
    pub id: Uuid,
    pub name: String,
    /// Everything planned for or spent on the campaign, its groups included.
    pub totals: Totals,
    pub groups: Vec<GroupBudget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct BrandBudget {
    pub id: Uuid,
    pub name: String,
    /// Everything planned for or spent on the brand, its campaigns included.
    pub totals: Totals,
    pub campaigns: Vec<CampaignBudget>,
}

/// The organisation's money, with its budget lines and ledger entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct BudgetOverview {
    pub totals: Totals,
    pub brands: Vec<BrandBudget>,
    pub lines: Vec<BudgetLine>,
    pub entries: Vec<LedgerEntry>,
}

/// Reads everything from one snapshot, so a campaign or group created
/// between two reads cannot leave a line or entry with no place to go.
pub async fn overview(db: &PgPool, organisation_id: Uuid) -> Result<BudgetOverview, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let overview = summarise(
        brands::list(&mut *tx, organisation_id).await?,
        &campaigns::list(&mut *tx, organisation_id).await?,
        &groups::list_in_organisation(&mut *tx, organisation_id).await?,
        budget_lines::list(&mut *tx, organisation_id).await?,
        &contracts::commitments(&mut *tx, organisation_id).await?,
        ledger::list(&mut *tx, organisation_id).await?,
    );
    tx.commit().await?;
    Ok(overview)
}

/// Where a target sits: its brand, and its campaign unless it is a brand.
struct Placement {
    brand: Uuid,
    campaign: Option<Uuid>,
}

fn summarise(
    brands: Vec<Brand>,
    campaigns: &[Campaign],
    groups: &[GroupInCampaign],
    lines: Vec<BudgetLine>,
    commitments: &[Commitment],
    entries: Vec<LedgerEntry>,
) -> BudgetOverview {
    let brand_of_campaign: HashMap<Uuid, Uuid> = campaigns
        .iter()
        .map(|campaign| (campaign.id, campaign.brand_id))
        .collect();
    let campaign_of_group: HashMap<Uuid, Uuid> = groups
        .iter()
        .map(|group| (group.id, group.campaign_id))
        .collect();
    let place = |target: Target| match target {
        Target::Brand(brand) => Placement {
            brand,
            campaign: None,
        },
        Target::Campaign(campaign) => Placement {
            brand: brand_of_campaign[&campaign],
            campaign: Some(campaign),
        },
        Target::Group(group) => {
            let campaign = campaign_of_group[&group];
            Placement {
                brand: brand_of_campaign[&campaign],
                campaign: Some(campaign),
            }
        }
    };
    let placed_lines: Vec<(&BudgetLine, Placement)> = lines
        .iter()
        .map(|line| (line, place(line.target)))
        .collect();
    let placed_commitments: Vec<(&Commitment, Target, Placement)> = commitments
        .iter()
        .map(|commitment| {
            let target = Target::Group(commitment.group_id);
            (commitment, target, place(target))
        })
        .collect();
    let placed_entries: Vec<(&LedgerEntry, Placement)> = entries
        .iter()
        .map(|entry| (entry, place(entry.target)))
        .collect();
    let totals_where = |include: &dyn Fn(Target, &Placement) -> bool| Totals {
        planned: totals_by_currency(
            placed_lines
                .iter()
                .filter(|(line, placement)| include(line.target, placement))
                .map(|(line, _)| &line.amount),
        ),
        committed: totals_by_currency(
            placed_commitments
                .iter()
                .filter(|(_, target, placement)| include(*target, placement))
                .map(|(commitment, _, _)| &commitment.fee),
        ),
        spent: totals_by_currency(
            placed_entries
                .iter()
                .filter(|(entry, placement)| include(entry.target, placement))
                .map(|(entry, _)| &entry.amount),
        ),
    };

    let brand_budgets = brands
        .into_iter()
        .map(|brand| BrandBudget {
            totals: totals_where(&|_, placement| placement.brand == brand.id),
            campaigns: campaigns
                .iter()
                .filter(|campaign| campaign.brand_id == brand.id)
                .map(|campaign| CampaignBudget {
                    id: campaign.id,
                    name: campaign.name.clone(),
                    totals: totals_where(&|_, placement| placement.campaign == Some(campaign.id)),
                    groups: groups
                        .iter()
                        .filter(|group| group.campaign_id == campaign.id)
                        .map(|group| GroupBudget {
                            id: group.id,
                            name: group.name.clone(),
                            totals: totals_where(&|target, _| target == Target::Group(group.id)),
                        })
                        .collect(),
                })
                .collect(),
            id: brand.id,
            name: brand.name,
        })
        .collect();

    BudgetOverview {
        totals: totals_where(&|_, _| true),
        brands: brand_budgets,
        lines,
        entries,
    }
}
