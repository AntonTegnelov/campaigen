//! Changes of ad campaigns' daily budgets. A change is proposed, waits in
//! the inbox, and reaches the platform only once a member approves it. The
//! approval is enforced here, not in the client: nothing else in the server
//! changes a budget.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use super::{AdPlatform, BudgetChange, BudgetChangeError};
use crate::money::{Currency, MAX_AMOUNT_MINOR, Money};
use crate::text::Note;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BudgetChangeStatus {
    AwaitingApproval,
    /// Approved, and being handed to the platform.
    Applying,
    /// The platform refused or could not be reached; see `failure`.
    Failed,
    /// The platform did not confirm the change, so it may have been made;
    /// see `failure`.
    Unconfirmed,
}

impl BudgetChangeStatus {
    fn stored(raw: &str) -> Self {
        match raw {
            "awaiting_approval" => Self::AwaitingApproval,
            "applying" => Self::Applying,
            "failed" => Self::Failed,
            "unconfirmed" => Self::Unconfirmed,
            other => unreachable!("open budget changes are never in status {other:?}"),
        }
    }
}

/// A change of an ad campaign's daily budget that has not been made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AdBudgetChange {
    pub id: Uuid,
    pub ad_campaign_id: Uuid,
    pub ad_campaign: String,
    /// The name of its ad account.
    pub account: String,
    /// The budget a day it was proposed from.
    pub from: Money,
    pub to: Money,
    pub reason: String,
    pub status: BudgetChangeStatus,
    /// Why making the change failed last, when it did.
    pub failure: Option<String>,
    /// The email of the member who proposed it.
    pub proposed_by: String,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub proposed_at: OffsetDateTime,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct AdBudgetChangeInput {
    /// The new budget a day, in minor units of the account's currency.
    #[ts(type = "number")]
    pub to_minor: i64,
    #[ts(as = "String")]
    pub reason: Note,
}

#[derive(Debug, thiserror::Error)]
pub enum AdBudgetError {
    #[error("not found")]
    NotFound,
    #[error("only an ad campaign charged to the plan can have its budget changed")]
    NotCharged,
    #[error("the ad campaign has no daily budget of its own")]
    NoDailyBudget,
    #[error("a daily budget is more than zero, and at most ten billion")]
    InvalidAmount,
    #[error("the ad campaign has that daily budget already")]
    Unchanged,
    /// The ad campaign has a change that has not been made.
    #[error("the ad campaign has a budget change waiting already")]
    AlreadyProposed,
    /// The change is being made or was made.
    #[error("the budget change is being made or was made")]
    AlreadyApplied,
    #[error(transparent)]
    Platform(#[from] BudgetChangeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The organisation's budget changes that have not been made, oldest first.
pub async fn open_changes(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<AdBudgetChange>, sqlx::Error> {
    let rows = sqlx::query!(
        "select b.id, b.ad_campaign_id, c.name as ad_campaign, a.name as account, a.currency,
                b.from_minor, b.to_minor, b.reason, b.status, b.failure, u.email, b.created_at
         from ad_budget_changes b
         join ad_campaigns c on c.id = b.ad_campaign_id
         join ad_accounts a on a.id = c.ad_account_id
         join users u on u.id = b.created_by
         where b.organisation_id = $1 and b.status <> 'applied'
         order by b.created_at, b.id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let money = |amount_minor| Money {
                amount_minor,
                currency: Currency::stored(&row.currency),
            };
            AdBudgetChange {
                id: row.id,
                ad_campaign_id: row.ad_campaign_id,
                ad_campaign: row.ad_campaign,
                account: row.account,
                from: money(row.from_minor),
                to: money(row.to_minor),
                reason: row.reason,
                status: BudgetChangeStatus::stored(&row.status),
                failure: row.failure,
                proposed_by: row.email,
                proposed_at: row.created_at,
            }
        })
        .collect())
}

/// Proposes a daily budget for an ad campaign charged to the plan, on
/// behalf of the member `user_id`. Nothing changes until it is approved.
pub async fn propose(
    db: &PgPool,
    organisation_id: Uuid,
    ad_campaign_id: Uuid,
    user_id: Uuid,
    input: &AdBudgetChangeInput,
) -> Result<(), AdBudgetError> {
    if !(1..=MAX_AMOUNT_MINOR).contains(&input.to_minor) {
        return Err(AdBudgetError::InvalidAmount);
    }
    let campaign = sqlx::query!(
        r#"select num_nonnulls(brand_id, campaign_id, group_id) = 1 as "charged!",
                  daily_budget_minor
           from ad_campaigns where organisation_id = $1 and id = $2"#,
        organisation_id,
        ad_campaign_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(AdBudgetError::NotFound)?;
    if !campaign.charged {
        return Err(AdBudgetError::NotCharged);
    }
    let from_minor = campaign
        .daily_budget_minor
        .ok_or(AdBudgetError::NoDailyBudget)?;
    if from_minor == input.to_minor {
        return Err(AdBudgetError::Unchanged);
    }
    sqlx::query!(
        "insert into ad_budget_changes
             (organisation_id, ad_campaign_id, from_minor, to_minor, reason, created_by)
         values ($1, $2, $3, $4, $5, $6)",
        organisation_id,
        ad_campaign_id,
        from_minor,
        input.to_minor,
        input.reason.as_str(),
        user_id
    )
    .execute(db)
    .await
    .map_err(|error| {
        let has_open_change = error
            .as_database_error()
            .is_some_and(|database| database.kind() == ErrorKind::UniqueViolation);
        if has_open_change {
            AdBudgetError::AlreadyProposed
        } else {
            error.into()
        }
    })?;
    Ok(())
}

/// Deletes a change that has not been made. One can be deleted while it is
/// being made, so one that was cut short is never stuck; deleting it never
/// changes a budget.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), AdBudgetError> {
    let deleted = sqlx::query!(
        "delete from ad_budget_changes
         where organisation_id = $1 and id = $2 and status <> 'applied'",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(untouched(db, organisation_id, id).await?);
    }
    Ok(())
}

/// Why a write to a change found none to write to.
async fn untouched(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
) -> Result<AdBudgetError, sqlx::Error> {
    let exists = sqlx::query_scalar!(
        r#"select exists (select 1 from ad_budget_changes
                          where organisation_id = $1 and id = $2) as "exists!""#,
        organisation_id,
        id
    )
    .fetch_one(db)
    .await?;
    Ok(if exists {
        AdBudgetError::AlreadyApplied
    } else {
        AdBudgetError::NotFound
    })
}

/// Makes a change, approved by `user_id`. It moves to "applying" before the
/// platform is called, so of two approvals at once only one makes it. The
/// platform makes it only while the ad campaign still has the budget it was
/// proposed from. When that fails, the change is left "failed", or
/// "unconfirmed" when it may have been made, with the reason, and the error
/// is returned. An account whose access was revoked is marked as needing to
/// be connected again.
pub async fn approve(
    db: &PgPool,
    platform: &dyn AdPlatform,
    organisation_id: Uuid,
    id: Uuid,
    user_id: Uuid,
) -> Result<(), AdBudgetError> {
    let claimed = sqlx::query!(
        "update ad_budget_changes b
         set status = 'applying', approved_by = $3, failure = null
         from ad_campaigns c join ad_accounts a on a.id = c.ad_account_id
         where b.organisation_id = $1 and b.id = $2 and c.id = b.ad_campaign_id
           and b.status in ('awaiting_approval', 'failed', 'unconfirmed')
         returning b.from_minor, b.to_minor, c.id as ad_campaign_id,
                   c.external_id as campaign, a.external_id as account, a.id as account_id,
                   a.currency, a.access_grant",
        organisation_id,
        id,
        user_id
    )
    .fetch_optional(db)
    .await?;
    let Some(change) = claimed else {
        return Err(untouched(db, organisation_id, id).await?);
    };
    let made = platform
        .change_daily_budget(
            &change.account,
            &change.access_grant,
            BudgetChange {
                campaign_id: &change.campaign,
                currency: &Currency::stored(&change.currency),
                from_minor: change.from_minor,
                to_minor: change.to_minor,
            },
        )
        .await;
    match made {
        Ok(()) => {
            let mut tx = db.begin().await?;
            sqlx::query!(
                "update ad_budget_changes set status = 'applied', applied_at = now()
                 where id = $1",
                id
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "update ad_campaigns set budget_kind = 'daily', daily_budget_minor = $2
                 where id = $1",
                change.ad_campaign_id,
                change.to_minor
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(())
        }
        Err(error) => {
            let status = match error {
                BudgetChangeError::Unconfirmed(_) => "unconfirmed",
                BudgetChangeError::Revoked
                | BudgetChangeError::Outdated
                | BudgetChangeError::Refused(_) => "failed",
            };
            sqlx::query!(
                "update ad_budget_changes set status = $2, failure = $3 where id = $1",
                id,
                status,
                error.to_string()
            )
            .execute(db)
            .await?;
            if matches!(error, BudgetChangeError::Revoked) {
                super::mark_needs_reconnect(db, change.account_id, &change.access_grant).await?;
            }
            if matches!(error, BudgetChangeError::Outdated) {
                super::read_soon(db, change.account_id).await?;
            }
            Err(error.into())
        }
    }
}
