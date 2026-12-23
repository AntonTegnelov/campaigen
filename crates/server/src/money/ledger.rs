//! The ledger: money actually spent or returned. Entries are only ever
//! added; a mistake is corrected by a new entry that points at the one it
//! corrects.

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::{Date, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use super::{Currency, MAX_AMOUNT_MINOR, Money, MoneyError, Target, unknown_reference_or_database};
use crate::planning::days::PlanDate;
use crate::text::{Name, Note};

/// What money was spent on. A fixed list, so that each category can later
/// map onto an account in a chart of accounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CostCategory {
    CreatorFees,
    Advertising,
    Production,
    ToolsAndServices,
    Events,
    Other,
}

impl CostCategory {
    const ALL: [Self; 6] = [
        Self::CreatorFees,
        Self::Advertising,
        Self::Production,
        Self::ToolsAndServices,
        Self::Events,
        Self::Other,
    ];

    /// The value stored in the database, matching the serialized name.
    fn as_str(self) -> &'static str {
        match self {
            Self::CreatorFees => "creator_fees",
            Self::Advertising => "advertising",
            Self::Production => "production",
            Self::ToolsAndServices => "tools_and_services",
            Self::Events => "events",
            Self::Other => "other",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == raw)
            .expect("the category check constraint keeps stored values in the list")
    }
}

/// Where an entry comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum EntrySource {
    Member {
        email: String,
    },
    /// Read from the cost of an ad campaign on the ad platform.
    AdAccount {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct LedgerEntry {
    pub id: Uuid,
    pub target: Target,
    #[ts(type = "string")]
    pub occurred_on: Date,
    /// Positive for money spent, negative for money returned or a
    /// correction.
    pub amount: Money,
    pub counterparty: String,
    /// The party the counterparty is, when it is one of the organisation's
    /// contacts.
    pub party_id: Option<Uuid>,
    pub category: CostCategory,
    pub description: String,
    /// The entry this one corrects, if it is a correction.
    pub corrects_entry_id: Option<Uuid>,
    /// The entry that corrects this one, if it has been corrected.
    pub corrected_by_entry_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub recorded_at: OffsetDateTime,
    pub source: EntrySource,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct LedgerEntryInput {
    pub target: Target,
    #[ts(as = "String")]
    pub occurred_on: PlanDate,
    pub amount: Money,
    #[ts(as = "String")]
    pub counterparty: Name,
    pub party_id: Option<Uuid>,
    pub category: CostCategory,
    #[ts(as = "String")]
    pub description: Note,
    pub corrects_entry_id: Option<Uuid>,
}

struct LedgerEntryRow {
    id: Uuid,
    brand_id: Option<Uuid>,
    campaign_id: Option<Uuid>,
    group_id: Option<Uuid>,
    occurred_on: Date,
    amount_minor: i64,
    currency: String,
    counterparty: String,
    party_id: Option<Uuid>,
    category: String,
    description: String,
    corrects_entry_id: Option<Uuid>,
    corrected_by_entry_id: Option<Uuid>,
    recorded_at: OffsetDateTime,
    member: Option<String>,
    ad_account: Option<String>,
}

impl From<LedgerEntryRow> for LedgerEntry {
    fn from(row: LedgerEntryRow) -> Self {
        Self {
            id: row.id,
            target: Target::from_columns(row.brand_id, row.campaign_id, row.group_id),
            occurred_on: row.occurred_on,
            amount: Money {
                amount_minor: row.amount_minor,
                currency: Currency::stored(&row.currency),
            },
            counterparty: row.counterparty,
            party_id: row.party_id,
            category: CostCategory::stored(&row.category),
            description: row.description,
            corrects_entry_id: row.corrects_entry_id,
            corrected_by_entry_id: row.corrected_by_entry_id,
            recorded_at: row.recorded_at,
            source: match (row.member, row.ad_account) {
                (Some(email), None) => EntrySource::Member { email },
                (None, Some(name)) => EntrySource::AdAccount { name },
                _ => unreachable!("a check constraint keeps one source per entry"),
            },
        }
    }
}

/// The organisation's ledger, newest first.
pub async fn list(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
) -> Result<Vec<LedgerEntry>, sqlx::Error> {
    let rows = sqlx::query_as!(
        LedgerEntryRow,
        r#"select e.id, e.brand_id, e.campaign_id, e.group_id, e.occurred_on, e.amount_minor,
                e.currency, e.counterparty, e.party_id, e.category, e.description,
                e.corrects_entry_id,
                (select c.id from ledger_entries c
                 where c.corrects_entry_id = e.id
                 order by c.recorded_at limit 1) as corrected_by_entry_id,
                e.recorded_at, u.email as "member?", a.name as "ad_account?"
         from ledger_entries e
         left join users u on u.id = e.recorded_by
         left join ad_campaigns c on c.id = e.ad_campaign_id
         left join ad_accounts a on a.id = c.ad_account_id
         where e.organisation_id = $1
         order by e.occurred_on desc, e.recorded_at desc"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(LedgerEntry::from).collect())
}

/// Records an entry on behalf of `user_id` and returns its id.
pub async fn record(
    db: &PgPool,
    organisation_id: Uuid,
    user_id: Uuid,
    input: &LedgerEntryInput,
) -> Result<Uuid, MoneyError> {
    let amount = input.amount.amount_minor;
    if amount == 0 || !(-MAX_AMOUNT_MINOR..=MAX_AMOUNT_MINOR).contains(&amount) {
        return Err(MoneyError::InvalidAmount(
            "an entry's amount is not zero, and at most ten billion either way",
        ));
    }
    if let Some(corrected_id) = input.corrects_entry_id {
        let corrected = sqlx::query!(
            "select currency, brand_id, campaign_id, group_id, party_id, ad_campaign_id
             from ledger_entries
             where organisation_id = $1 and id = $2",
            organisation_id,
            corrected_id
        )
        .fetch_optional(db)
        .await?
        .ok_or(MoneyError::NotFound)?;
        if corrected.ad_campaign_id.is_some() {
            return Err(MoneyError::InvalidCorrection(
                "spend read from an ad account follows the ad platform and is not corrected by hand",
            ));
        }
        if corrected.currency != input.amount.currency.as_str() {
            return Err(MoneyError::InvalidCorrection(
                "a correction uses the currency of the entry it corrects",
            ));
        }
        let corrected_target = Target::from_columns(
            corrected.brand_id,
            corrected.campaign_id,
            corrected.group_id,
        );
        if corrected_target != input.target {
            return Err(MoneyError::InvalidCorrection(
                "a correction is charged to what the entry it corrects was charged to",
            ));
        }
        if corrected.party_id != input.party_id {
            return Err(MoneyError::InvalidCorrection(
                "a correction names the party of the entry it corrects",
            ));
        }
    }
    let (brand_id, campaign_id, group_id) = input.target.columns();
    sqlx::query_scalar!(
        "insert into ledger_entries
             (organisation_id, brand_id, campaign_id, group_id, occurred_on, amount_minor,
              currency, counterparty, party_id, category, description, corrects_entry_id,
              recorded_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         returning id",
        organisation_id,
        brand_id,
        campaign_id,
        group_id,
        input.occurred_on.date(),
        input.amount.amount_minor,
        input.amount.currency.as_str(),
        input.counterparty.as_str(),
        input.party_id,
        input.category.as_str(),
        input.description.as_str(),
        input.corrects_entry_id,
        user_id
    )
    .fetch_one(db)
    .await
    .map_err(|error| {
        let is_second_correction = error
            .as_database_error()
            .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation);
        if is_second_correction {
            MoneyError::AlreadyCorrected
        } else {
            unknown_reference_or_database(error)
        }
    })
}

/// What an ad campaign cost on a day, as its platform says now.
pub(crate) struct AdSpend<'a> {
    pub organisation_id: Uuid,
    pub ad_campaign_id: Uuid,
    /// What the day is charged to when it is not in the ledger yet; none
    /// when only a recorded day is corrected.
    pub target: Option<Target>,
    pub day: Date,
    pub amount_minor: i64,
    pub currency: &'a Currency,
    pub counterparty: &'a str,
    pub party_id: Uuid,
    pub description: &'a str,
}

/// The days from `from` to `until` with entries for the ad campaign.
pub(crate) async fn ad_spend_days(
    db: &mut PgConnection,
    ad_campaign_id: Uuid,
    from: Date,
    until: Date,
) -> Result<Vec<Date>, sqlx::Error> {
    sqlx::query_scalar!(
        "select distinct occurred_on from ledger_entries
         where ad_campaign_id = $1 and occurred_on between $2 and $3",
        ad_campaign_id,
        from,
        until
    )
    .fetch_all(db)
    .await
}

/// Makes the ledger say what the ad campaign cost on the day: with a first
/// entry, or with a correction of the day's newest entry for the difference,
/// charged to what that entry was charged to. Returns whether an entry was
/// made.
pub(crate) async fn record_ad_spend(
    db: &mut PgConnection,
    spend: &AdSpend<'_>,
) -> Result<bool, sqlx::Error> {
    let recorded = sqlx::query!(
        "select e.id, e.amount_minor, e.brand_id, e.campaign_id, e.group_id,
                not exists (select 1 from ledger_entries c
                            where c.corrects_entry_id = e.id) as \"newest!\"
         from ledger_entries e where e.ad_campaign_id = $1 and e.occurred_on = $2",
        spend.ad_campaign_id,
        spend.day
    )
    .fetch_all(&mut *db)
    .await?;
    let sum: i64 = recorded.iter().map(|entry| entry.amount_minor).sum();
    let difference = spend.amount_minor - sum;
    if difference == 0 {
        return Ok(false);
    }
    let newest = recorded.iter().find(|entry| entry.newest);
    let target = newest.map_or(spend.target, |entry| {
        Some(Target::from_columns(
            entry.brand_id,
            entry.campaign_id,
            entry.group_id,
        ))
    });
    let Some((brand_id, campaign_id, group_id)) = target.map(Target::columns) else {
        return Ok(false);
    };
    sqlx::query!(
        "insert into ledger_entries
             (organisation_id, brand_id, campaign_id, group_id, occurred_on, amount_minor,
              currency, counterparty, party_id, category, description, corrects_entry_id,
              ad_campaign_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        spend.organisation_id,
        brand_id,
        campaign_id,
        group_id,
        spend.day,
        difference,
        spend.currency.as_str(),
        spend.counterparty,
        spend.party_id,
        CostCategory::Advertising.as_str(),
        spend.description,
        newest.map(|entry| entry.id),
        spend.ad_campaign_id
    )
    .execute(db)
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_is_stored_under_its_serialized_name() {
        for category in CostCategory::ALL {
            let serialized = serde_json::to_value(category).unwrap();

            assert_eq!(serialized, category.as_str());
            assert_eq!(CostCategory::stored(category.as_str()), category);
        }
    }
}
