//! Ads: the organisation's accounts on ad platforms and what their
//! campaigns cost. A platform sits behind the [`AdPlatform`] trait, with
//! Google Ads as its first implementation.

pub mod google_ads;
pub mod spend;

use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use sqlx::PgPool;
use time::Date;
use ts_rs::TS;
use uuid::Uuid;

use crate::channels::connections::{ConnectionError, ConnectionStart};
use crate::money::Currency;

/// The platform's name, as the counterparty of what is spent on it.
const PLATFORM_NAME: &str = "Google Ads";

/// An ad account a member granted access to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedAdAccount {
    /// The platform's stable id for the account.
    pub external_id: String,
    pub name: String,
    /// What the platform bills the account in.
    pub currency: Currency,
    /// The access, as the platform wants it back in
    /// [`AdPlatform::daily_costs`]. Opaque to everything but the platform.
    pub grant: String,
}

/// One of an account's ad campaigns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdCampaign {
    /// The platform's stable id for the ad campaign.
    pub campaign_id: String,
    pub name: String,
}

/// What one of an account's ad campaigns cost on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyCost {
    /// The platform's stable id for the ad campaign.
    pub campaign_id: String,
    /// In the account's time zone.
    pub day: Date,
    /// In millionths of the account's currency.
    pub cost_micros: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum AdPlatformError {
    /// The organisation has to connect the account again.
    #[error("the connection to the ad account was revoked")]
    Revoked,
    #[error("the ad platform could not be read: {0}")]
    Failed(String),
}

pub type AdConnectionFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<ConnectedAdAccount>, ConnectionError>> + Send + 'a>>;

pub type AdCampaignsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<AdCampaign>, AdPlatformError>> + Send + 'a>>;

pub type DailyCostsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<DailyCost>, AdPlatformError>> + Send + 'a>>;

/// An ad platform, as the organisations' accounts are reached.
pub trait AdPlatform: Send + Sync {
    /// Starts connecting accounts at the platform's consent screen.
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError>;

    /// Finishes a connection when the platform sends the browser back with
    /// `code`; `secret` is the one [`AdPlatform::start_connection`] gave.
    /// Gives every account the consent reaches that can have spend, and at
    /// least one.
    fn finish_connection(&self, code: String, secret: String) -> AdConnectionFuture<'_>;

    /// The account's ad campaigns, except deleted ones.
    fn campaigns<'a>(&'a self, external_id: &'a str, grant: &'a str) -> AdCampaignsFuture<'a>;

    /// What each ad campaign of the account cost on each day from `from` to
    /// `until`, both included. A campaign without cost on a day may be left
    /// out for it.
    fn daily_costs<'a>(
        &'a self,
        external_id: &'a str,
        grant: &'a str,
        from: Date,
        until: Date,
    ) -> DailyCostsFuture<'a>;
}

/// Ads on a server that is not set up for an ad platform.
pub struct NoAdPlatform;

const NOT_CONFIGURED: &str = "no ad platform is configured on this server";

impl AdPlatform for NoAdPlatform {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        Err(ConnectionError(NOT_CONFIGURED.to_owned()))
    }

    fn finish_connection(&self, _code: String, _secret: String) -> AdConnectionFuture<'_> {
        Box::pin(async { Err(ConnectionError(NOT_CONFIGURED.to_owned())) })
    }

    fn campaigns<'a>(&'a self, _external_id: &'a str, _grant: &'a str) -> AdCampaignsFuture<'a> {
        Box::pin(async { Err(AdPlatformError::Failed(NOT_CONFIGURED.to_owned())) })
    }

    fn daily_costs<'a>(
        &'a self,
        _external_id: &'a str,
        _grant: &'a str,
        _from: Date,
        _until: Date,
    ) -> DailyCostsFuture<'a> {
        Box::pin(async { Err(AdPlatformError::Failed(NOT_CONFIGURED.to_owned())) })
    }
}

/// An ad account connected to the organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AdAccountSummary {
    pub id: Uuid,
    /// The platform's id for the account, which tells accounts with the
    /// same name apart.
    pub external_id: String,
    pub name: String,
    pub currency: String,
    /// The platform no longer accepts the account's access; a member has to
    /// connect it again.
    pub needs_reconnect: bool,
}

/// The organisation's ad accounts, by name.
pub async fn accounts(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<Vec<AdAccountSummary>, sqlx::Error> {
    sqlx::query_as!(
        AdAccountSummary,
        "select id, external_id, name, currency, needs_reconnect from ad_accounts
         where organisation_id = $1 order by name, external_id",
        organisation_id
    )
    .fetch_all(db)
    .await
}

/// Connects the accounts to the organisation. Connecting an account the
/// organisation has already replaces its access, name and currency. The
/// platform becomes a party of the organisation with its first account.
pub async fn connect_accounts(
    db: &PgPool,
    organisation_id: Uuid,
    accounts: &[ConnectedAdAccount],
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    // Two members connecting at once share the platform's party.
    sqlx::query!(
        "select id from organisations where id = $1 for update",
        organisation_id
    )
    .fetch_one(&mut *tx)
    .await?;
    let known_party = sqlx::query_scalar!(
        "select party_id from ad_accounts where organisation_id = $1 limit 1",
        organisation_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let party_id = match known_party {
        Some(party_id) => party_id,
        None => {
            sqlx::query_scalar!(
                "insert into parties (organisation_id, kind, name) values ($1, 'company', $2)
                 returning id",
                organisation_id,
                PLATFORM_NAME
            )
            .fetch_one(&mut *tx)
            .await?
        }
    };
    for account in accounts {
        sqlx::query!(
            "insert into ad_accounts
                 (organisation_id, external_id, name, currency, access_grant, party_id)
             values ($1, $2, $3, $4, $5, $6)
             on conflict (organisation_id, external_id)
             do update set name = excluded.name, currency = excluded.currency,
                           access_grant = excluded.access_grant, needs_reconnect = false,
                           read_due_at = now()",
            organisation_id,
            account.external_id,
            account.name,
            account.currency.as_str(),
            account.grant,
            party_id
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}
