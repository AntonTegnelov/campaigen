//! Budget lines: money planned for a brand, a campaign or a group.

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool};
use ts_rs::TS;
use uuid::Uuid;

use super::{Currency, MAX_AMOUNT_MINOR, Money, MoneyError, Target, unknown_reference_or_database};
use crate::text::Name;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct BudgetLine {
    pub id: Uuid,
    pub target: Target,
    pub name: String,
    pub amount: Money,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct BudgetLineInput {
    pub target: Target,
    #[ts(as = "String")]
    pub name: Name,
    pub amount: Money,
}

struct BudgetLineRow {
    id: Uuid,
    brand_id: Option<Uuid>,
    campaign_id: Option<Uuid>,
    group_id: Option<Uuid>,
    name: String,
    amount_minor: i64,
    currency: String,
}

impl From<BudgetLineRow> for BudgetLine {
    fn from(row: BudgetLineRow) -> Self {
        Self {
            id: row.id,
            target: Target::from_columns(row.brand_id, row.campaign_id, row.group_id),
            name: row.name,
            amount: Money {
                amount_minor: row.amount_minor,
                currency: Currency::stored(&row.currency),
            },
        }
    }
}

fn check_amount(amount: &Money) -> Result<(), MoneyError> {
    if (0..=MAX_AMOUNT_MINOR).contains(&amount.amount_minor) {
        Ok(())
    } else {
        Err(MoneyError::InvalidAmount(
            "a planned amount is zero or more, and at most ten billion",
        ))
    }
}

/// The organisation's budget lines, ordered by name.
pub async fn list(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
) -> Result<Vec<BudgetLine>, sqlx::Error> {
    let rows = sqlx::query_as!(
        BudgetLineRow,
        "select id, brand_id, campaign_id, group_id, name, amount_minor, currency
         from budget_lines where organisation_id = $1
         order by name, id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(BudgetLine::from).collect())
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &BudgetLineInput,
) -> Result<BudgetLine, MoneyError> {
    check_amount(&input.amount)?;
    let (brand_id, campaign_id, group_id) = input.target.columns();
    let row = sqlx::query_as!(
        BudgetLineRow,
        "insert into budget_lines
             (organisation_id, brand_id, campaign_id, group_id, name, amount_minor, currency)
         values ($1, $2, $3, $4, $5, $6, $7)
         returning id, brand_id, campaign_id, group_id, name, amount_minor, currency",
        organisation_id,
        brand_id,
        campaign_id,
        group_id,
        input.name.as_str(),
        input.amount.amount_minor,
        input.amount.currency.as_str()
    )
    .fetch_one(db)
    .await
    .map_err(unknown_reference_or_database)?;
    Ok(row.into())
}

/// Replaces every field of a budget line, including what it is for.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &BudgetLineInput,
) -> Result<BudgetLine, MoneyError> {
    check_amount(&input.amount)?;
    let (brand_id, campaign_id, group_id) = input.target.columns();
    let row = sqlx::query_as!(
        BudgetLineRow,
        "update budget_lines
         set brand_id = $3, campaign_id = $4, group_id = $5, name = $6,
             amount_minor = $7, currency = $8
         where organisation_id = $1 and id = $2
         returning id, brand_id, campaign_id, group_id, name, amount_minor, currency",
        organisation_id,
        id,
        brand_id,
        campaign_id,
        group_id,
        input.name.as_str(),
        input.amount.amount_minor,
        input.amount.currency.as_str()
    )
    .fetch_optional(db)
    .await
    .map_err(unknown_reference_or_database)?
    .ok_or(MoneyError::NotFound)?;
    Ok(row.into())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), MoneyError> {
    let deleted = sqlx::query!(
        "delete from budget_lines where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(MoneyError::NotFound);
    }
    Ok(())
}
