//! What ad campaigns cost, in the ledger. A member links an ad campaign to
//! the brand, campaign or group it is charged to; the server reads each
//! account once a day and records the cost of its linked campaigns per day,
//! correcting the days the platform has revised.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use sqlx::error::ErrorKind;
use time::{Date, Duration, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use super::{AdPlatform, AdPlatformError, PLATFORM_NAME, PlatformBudget};
use crate::money::ledger::{self, AdSpend};
use crate::money::{Currency, Money, Target};
use crate::planning::days::PlanDate;

/// How many days back a read looks for costs revised since the last one.
/// Google does not document how long it revises costs for.
const REVISED_DAYS: Duration = Duration::days(30);

/// How long after a read the account is read again.
const READ_AGAIN_AFTER: Duration = Duration::days(1);

/// How long after a failed read the account is read again.
const RETRY_AFTER: Duration = Duration::minutes(15);

/// How often the server looks for accounts that are due to be read.
const CHECK_PERIOD: std::time::Duration = std::time::Duration::from_mins(1);

/// How far back an ad campaign can be charged from. Google gives daily
/// costs for 37 months.
const MOST_DAYS_BACK: Duration = Duration::days(3 * 365);

/// A campaign on an ad platform, and what its cost is charged to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AdCampaignSummary {
    pub id: Uuid,
    pub name: String,
    /// The name of its ad account.
    pub account: String,
    pub link: Option<AdCampaignLink>,
    /// None until its account has been read.
    pub budget: Option<AdCampaignBudget>,
    /// The last day whose cost is in the ledger, when one is.
    #[ts(type = "string | null")]
    pub read_through: Option<Date>,
}

/// What an ad campaign may spend, when its account was last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum AdCampaignBudget {
    /// An amount a day of its own, the only budget Campaigen changes.
    Daily { amount: Money },
    /// A budget that other ad campaigns can spend too.
    Shared,
    /// An amount for the ad campaign's whole run.
    Total,
}

/// What an ad campaign's cost is charged to, and from which day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AdCampaignLink {
    pub target: Target,
    #[ts(as = "String")]
    pub charged_from: PlanDate,
}

#[derive(Debug, thiserror::Error)]
pub enum AdCampaignError {
    #[error("not found")]
    NotFound,
    #[error("an ad campaign can be charged from at most three years back")]
    ChargedFromTooEarly,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The organisation's ad campaigns, by account and name.
///
/// # Errors
///
/// Fails when the database does.
///
/// # Panics
///
/// Never: a check constraint keeps a linked campaign's first day.
pub async fn campaigns(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<AdCampaignSummary>, sqlx::Error> {
    let rows = sqlx::query!(
        "select c.id, c.name, a.name as account, c.brand_id, c.campaign_id, c.group_id,
                c.charged_from, c.read_through, c.budget_kind, c.daily_budget_minor, a.currency
         from ad_campaigns c join ad_accounts a on a.id = c.ad_account_id
         where c.organisation_id = $1
         order by a.name, a.external_id, c.name, c.external_id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| AdCampaignSummary {
            id: row.id,
            name: row.name,
            account: row.account,
            link: Target::from_optional_columns(row.brand_id, row.campaign_id, row.group_id).map(
                |target| AdCampaignLink {
                    target,
                    charged_from: PlanDate::stored(
                        row.charged_from
                            .expect("a linked ad campaign has a first day"),
                    ),
                },
            ),
            read_through: row.read_through,
            budget: row.budget_kind.map(|kind| match kind.as_str() {
                "daily" => AdCampaignBudget::Daily {
                    amount: Money {
                        amount_minor: row
                            .daily_budget_minor
                            .expect("a check constraint keeps a daily budget's amount"),
                        currency: Currency::stored(&row.currency),
                    },
                },
                "shared" => AdCampaignBudget::Shared,
                "total" => AdCampaignBudget::Total,
                other => unreachable!("the table allows no budget kind {other}"),
            }),
        })
        .collect())
}

/// Charges the ad campaign's cost as `link` says, or to nothing any more.
/// Days already in the ledger stay charged to what they were charged to.
///
/// # Errors
///
/// [`AdCampaignError::NotFound`] when the organisation has no such ad
/// campaign or target.
pub async fn link(
    db: &PgPool,
    organisation_id: Uuid,
    ad_campaign_id: Uuid,
    link: Option<AdCampaignLink>,
    today: Date,
) -> Result<(), AdCampaignError> {
    if link.is_some_and(|link| link.charged_from.date() < today - MOST_DAYS_BACK) {
        return Err(AdCampaignError::ChargedFromTooEarly);
    }
    let (brand_id, campaign_id, group_id) =
        link.map_or((None, None, None), |link| link.target.columns());
    let mut tx = db.begin().await?;
    let account = sqlx::query_scalar!(
        "update ad_campaigns
         set brand_id = $3, campaign_id = $4, group_id = $5, charged_from = $6,
             read_through = null
         where organisation_id = $1 and id = $2
         returning ad_account_id",
        organisation_id,
        ad_campaign_id,
        brand_id,
        campaign_id,
        group_id,
        link.map(|link| link.charged_from.date())
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| {
        let unknown_target = error
            .as_database_error()
            .is_some_and(|database| database.kind() == ErrorKind::ForeignKeyViolation);
        if unknown_target {
            AdCampaignError::NotFound
        } else {
            error.into()
        }
    })?
    .ok_or(AdCampaignError::NotFound)?;
    super::read_soon(&mut *tx, account).await?;
    tx.commit().await?;
    Ok(())
}

/// An account due to be read.
struct DueAccount {
    id: Uuid,
    organisation_id: Uuid,
    external_id: String,
    currency: String,
    grant: String,
    party_id: Uuid,
}

/// What one round of reading ad accounts did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SpendRound {
    pub accounts_read: usize,
    pub accounts_failed: usize,
    /// Ledger entries made, corrections included.
    pub entries: usize,
}

#[derive(Debug, thiserror::Error)]
enum ReadError {
    #[error(transparent)]
    Platform(#[from] AdPlatformError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Reads every account that is due, up to the day before `today`. One that
/// cannot be read is tried again a quarter of an hour later; one the
/// platform no longer gives access to needs a member to connect it again.
///
/// # Errors
///
/// Fails when the database does.
pub async fn read_due_accounts(
    db: &PgPool,
    platform: &dyn AdPlatform,
    today: Date,
) -> Result<SpendRound, sqlx::Error> {
    let due = sqlx::query_as!(
        DueAccount,
        "select id, organisation_id, external_id, currency, access_grant as grant, party_id
         from ad_accounts where not needs_reconnect and read_due_at <= now() order by id"
    )
    .fetch_all(db)
    .await?;
    let mut round = SpendRound::default();
    for account in due {
        // Set before reading, so a campaign linked meanwhile makes the
        // account due again.
        read_again_after(db, account.id, READ_AGAIN_AFTER).await?;
        match read_account(db, platform, &account, today).await {
            Ok(entries) => {
                round.accounts_read += 1;
                round.entries += entries;
            }
            Err(ReadError::Database(error)) => {
                read_again_after(db, account.id, RETRY_AFTER).await?;
                return Err(error);
            }
            Err(ReadError::Platform(error)) => {
                tracing::warn!(account = %account.id, %error, "an ad account could not be read");
                round.accounts_failed += 1;
                if matches!(error, AdPlatformError::Revoked) {
                    super::mark_needs_reconnect(db, account.id, &account.grant).await?;
                }
                read_again_after(db, account.id, RETRY_AFTER).await?;
            }
        }
    }
    Ok(round)
}

async fn read_again_after(
    db: &PgPool,
    account_id: Uuid,
    wait: Duration,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update ad_accounts set read_due_at = $2 where id = $1",
        account_id,
        OffsetDateTime::now_utc() + wait
    )
    .execute(db)
    .await?;
    Ok(())
}

/// An ad campaign with days to read, as it was when its account's read
/// began: it is linked, or has recorded days that may have been revised.
struct ReadCampaign {
    id: Uuid,
    external_id: String,
    name: String,
    /// None when it is linked to nothing.
    charged_from: Option<Date>,
    read_through: Option<Date>,
    /// The first day to read.
    from: Date,
}

/// Learns the account's ad campaigns, records the cost of the linked ones,
/// and corrects recorded days that were revised, whatever became of their
/// link. Returns how many ledger entries that made.
async fn read_account(
    db: &PgPool,
    platform: &dyn AdPlatform,
    account: &DueAccount,
    today: Date,
) -> Result<usize, ReadError> {
    let currency = Currency::stored(&account.currency);
    let campaigns = platform
        .campaigns(&account.external_id, &account.grant)
        .await?;
    let listed: Vec<String> = campaigns
        .iter()
        .map(|campaign| campaign.campaign_id.clone())
        .collect();
    // One the platform no longer lists was deleted there.
    sqlx::query!(
        "update ad_campaigns set running = false
         where ad_account_id = $1 and external_id <> all($2)",
        account.id,
        &listed
    )
    .execute(db)
    .await?;
    for campaign in campaigns {
        let (budget_kind, daily_budget_minor) = match campaign.budget {
            PlatformBudget::Daily { micros } => ("daily", Some(currency.minor_from_micros(micros))),
            PlatformBudget::Shared => ("shared", None),
            PlatformBudget::Total => ("total", None),
        };
        sqlx::query!(
            "insert into ad_campaigns
                 (organisation_id, ad_account_id, external_id, name, budget_kind,
                  daily_budget_minor, running)
             values ($1, $2, $3, $4, $5, $6, $7)
             on conflict (ad_account_id, external_id)
             do update set name = excluded.name, budget_kind = excluded.budget_kind,
                           daily_budget_minor = excluded.daily_budget_minor,
                           running = excluded.running",
            account.organisation_id,
            account.id,
            campaign.campaign_id,
            campaign.name,
            budget_kind,
            daily_budget_minor,
            campaign.running
        )
        .execute(db)
        .await?;
    }
    // The last full day. Where the account's time zone is behind UTC its
    // last hours may be missing; later reads correct the day.
    let until = today - Duration::days(1);
    let revised_from = until + Duration::days(1) - REVISED_DAYS;
    let campaigns: Vec<ReadCampaign> = sqlx::query!(
        r#"select c.id, c.external_id, c.name, c.read_through,
                  case when num_nonnulls(c.brand_id, c.campaign_id, c.group_id) = 1
                       then c.charged_from end as charged_from,
                  exists (select 1 from ledger_entries e
                          where e.ad_campaign_id = c.id
                            and e.occurred_on between $2 and $3) as "may_be_revised!"
           from ad_campaigns c where c.ad_account_id = $1"#,
        account.id,
        revised_from,
        until
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .filter_map(|row| {
        let unread_from = row.charged_from.map(|charged_from| {
            row.read_through.map_or(charged_from, |read| {
                charged_from.max(read + Duration::days(1) - REVISED_DAYS)
            })
        });
        let revised_from = row.may_be_revised.then_some(revised_from);
        let from = unread_from.into_iter().chain(revised_from).min()?;
        (from <= until).then_some(ReadCampaign {
            id: row.id,
            external_id: row.external_id,
            name: row.name,
            charged_from: row.charged_from,
            read_through: row.read_through,
            from,
        })
    })
    .collect();
    let Some(from) = campaigns.iter().map(|campaign| campaign.from).min() else {
        return Ok(0);
    };
    let costs = platform
        .daily_costs(&account.external_id, &account.grant, from, until)
        .await?;
    let mut entries = 0;
    for campaign in &campaigns {
        let days: BTreeMap<Date, i64> = costs
            .iter()
            .filter(|cost| cost.campaign_id == campaign.external_id && cost.day >= campaign.from)
            .map(|cost| (cost.day, cost.cost_micros))
            .collect();
        entries += record_days(db, account, campaign, days, until).await?;
    }
    Ok(entries)
}

/// Records the cost of the campaign's days from the first one read to
/// `until`: days already recorded, and days its link charges. A recorded
/// day `days` leaves out costs nothing any more. Records nothing when the
/// link changed since the read began; the change made the account due again.
async fn record_days(
    db: &PgPool,
    account: &DueAccount,
    campaign: &ReadCampaign,
    mut days: BTreeMap<Date, i64>,
    until: Date,
) -> Result<usize, sqlx::Error> {
    let mut tx = db.begin().await?;
    let now = sqlx::query!(
        "select brand_id, campaign_id, group_id, charged_from, read_through
         from ad_campaigns where id = $1 for update",
        campaign.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let link = Target::from_optional_columns(now.brand_id, now.campaign_id, now.group_id)
        .zip(now.charged_from);
    if link.map(|(_, charged_from)| charged_from) != campaign.charged_from
        || now.read_through != campaign.read_through
    {
        return Ok(0);
    }
    for day in ledger::ad_spend_days(&mut tx, campaign.id, campaign.from, until).await? {
        days.entry(day).or_insert(0);
    }
    let currency = Currency::stored(&account.currency);
    let mut entries = 0;
    for (day, cost_micros) in days {
        let target = link
            .filter(|(_, charged_from)| day >= *charged_from)
            .map(|(target, _)| target);
        let recorded = ledger::record_ad_spend(
            &mut tx,
            &AdSpend {
                organisation_id: account.organisation_id,
                ad_campaign_id: campaign.id,
                target,
                day,
                amount_minor: currency.minor_from_micros(cost_micros),
                currency: &currency,
                counterparty: PLATFORM_NAME,
                party_id: account.party_id,
                description: &campaign.name,
            },
        )
        .await?;
        entries += usize::from(recorded);
    }
    if link.is_some() {
        sqlx::query!(
            "update ad_campaigns set read_through = $2 where id = $1",
            campaign.id,
            until
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(entries)
}

/// Reads the ad accounts that are due, for as long as the server runs.
pub async fn keep_spend_read(db: PgPool, platform: Arc<dyn AdPlatform>) {
    let mut ticks = tokio::time::interval(CHECK_PERIOD);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let today = OffsetDateTime::now_utc().date();
        match read_due_accounts(&db, platform.as_ref(), today).await {
            Ok(round) if round == SpendRound::default() => {}
            Ok(round) => tracing::info!(
                read = round.accounts_read,
                failed = round.accounts_failed,
                entries = round.entries,
                "ad accounts read"
            ),
            Err(error) => tracing::error!(%error, "reading ad accounts failed"),
        }
    }
}
