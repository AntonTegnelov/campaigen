//! Contracts: what a party has agreed to do for a campaign group and for
//! what fee, and the deliverables that make up the agreement.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

use std::collections::HashMap;
use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::{Date, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use crate::db::violates;
use crate::money::{Currency, MAX_AMOUNT_MINOR, Money};
use crate::planning::tasks::Due;
use crate::text::{Name, Note};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ContractStatus {
    /// Still being negotiated; its fee is not committed.
    Draft,
    Signed,
    /// Fell through after all; kept for the record.
    Cancelled,
}

impl ContractStatus {
    const ALL: [Self; 3] = [Self::Draft, Self::Signed, Self::Cancelled];

    /// The value stored in the database, matching the serialized name.
    fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Signed => "signed",
            Self::Cancelled => "cancelled",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == raw)
            .expect("the status check constraint keeps stored values in the list")
    }
}

/// What a deliverable is, which decides how it can be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DeliverableKind {
    /// Checked by the minutes sampled on Twitch, when it has a length.
    Stream,
    /// Checked by the uploads kept from YouTube.
    Video,
    Other,
}

impl DeliverableKind {
    const ALL: [Self; 3] = [Self::Stream, Self::Video, Self::Other];

    /// The value stored in the database, matching the serialized name.
    fn as_str(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Video => "video",
            Self::Other => "other",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == raw)
            .expect("a check constraint keeps stored kinds known")
    }
}

/// Whether a deliverable has been checked, and how the check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DeliverableStatus {
    Pending,
    Verified,
    Missed,
}

impl DeliverableStatus {
    const ALL: [Self; 3] = [Self::Pending, Self::Verified, Self::Missed];

    /// The value stored in the database, matching the serialized name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Verified => "verified",
            Self::Missed => "missed",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == raw)
            .expect("the status check constraint keeps stored values in the list")
    }
}

/// A length in minutes: at least 1, at most 65535.
pub type Minutes = NonZeroU16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Deliverable {
    pub id: Uuid,
    /// What the party is to do.
    pub description: String,
    pub kind: DeliverableKind,
    /// For how long, when the agreement says.
    pub duration_minutes: Option<Minutes>,
    pub due: Due,
    /// The date it is due on, when it is known.
    #[ts(type = "string | null")]
    pub due_on: Option<Date>,
    pub status: DeliverableStatus,
    pub evidence: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct DeliverableInput {
    #[ts(as = "String")]
    pub description: Name,
    pub kind: DeliverableKind,
    pub duration_minutes: Option<Minutes>,
    pub due: Due,
    pub status: DeliverableStatus,
    #[ts(as = "String")]
    pub evidence: Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Contract {
    pub id: Uuid,
    pub party_id: Uuid,
    pub party_name: String,
    pub group_id: Uuid,
    pub group_name: String,
    pub campaign_id: Uuid,
    pub campaign_name: String,
    pub brand_name: String,
    pub fee: Money,
    pub terms: String,
    pub status: ContractStatus,
    /// When it was last signed; none unless it is signed.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub signed_at: Option<OffsetDateTime>,
    /// Ordered by due date with undated ones last, then by when they were
    /// added.
    pub deliverables: Vec<Deliverable>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ContractInput {
    pub party_id: Uuid,
    pub group_id: Uuid,
    pub fee: Money,
    #[ts(as = "String")]
    pub terms: Note,
    pub status: ContractStatus,
}

/// A party a contract can be made with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PartyOption {
    pub id: Uuid,
    pub name: String,
}

/// A group a contract can be made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct GroupOption {
    pub id: Uuid,
    pub name: String,
    pub campaign_name: String,
    pub brand_name: String,
}

/// The organisation's contracts, with the parties and groups a contract
/// can be made between.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ContractBoard {
    /// Ordered by brand, campaign, group and party.
    pub contracts: Vec<Contract>,
    pub parties: Vec<PartyOption>,
    pub groups: Vec<GroupOption>,
}

/// The fee of a signed contract, committed against its group's budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commitment {
    pub group_id: Uuid,
    /// Who is paid the fee.
    pub party_id: Uuid,
    pub fee: Money,
}

#[derive(Debug, thiserror::Error)]
pub enum ContractsError {
    #[error("not found")]
    NotFound,
    #[error("a fee is zero or more, and at most ten billion")]
    InvalidFee,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

struct ContractRow {
    id: Uuid,
    party_id: Uuid,
    party_name: String,
    group_id: Uuid,
    group_name: String,
    campaign_id: Uuid,
    campaign_name: String,
    campaign_starts_on: Option<Date>,
    brand_name: String,
    fee_minor: i64,
    currency: String,
    terms: String,
    status: String,
    signed_at: Option<OffsetDateTime>,
}

struct DeliverableRow {
    id: Uuid,
    contract_id: Uuid,
    description: String,
    kind: String,
    duration_minutes: Option<i32>,
    due_on: Option<Date>,
    due_day: Option<i32>,
    status: String,
    evidence: String,
    created_at: OffsetDateTime,
}

fn stored_minutes(value: i32) -> Minutes {
    u16::try_from(value)
        .ok()
        .and_then(Minutes::new)
        .expect("a check constraint keeps stored lengths within 1..=65535")
}

/// The organisation's contracts with their deliverables, or only those
/// made with the party `only_party`. `tx` must read from one snapshot, so
/// that every deliverable read belongs to a contract read.
async fn read(
    tx: &mut PgConnection,
    organisation_id: Uuid,
    only_party: Option<Uuid>,
) -> Result<Vec<Contract>, sqlx::Error> {
    let contract_rows = sqlx::query_as!(
        ContractRow,
        "select c.id, c.party_id, p.name as party_name, c.group_id, g.name as group_name,
                g.campaign_id, ca.name as campaign_name, ca.starts_on as campaign_starts_on,
                b.name as brand_name, c.fee_minor, c.currency, c.terms, c.status, c.signed_at
         from contracts c
         join parties p on p.id = c.party_id
         join campaign_groups g on g.id = c.group_id
         join campaigns ca on ca.id = g.campaign_id
         join brands b on b.id = ca.brand_id
         where c.organisation_id = $1
           and ($2::uuid is null or c.party_id = $2)
         order by lower(b.name), lower(ca.name), lower(g.name), lower(p.name), c.created_at, c.id",
        organisation_id,
        only_party
    )
    .fetch_all(&mut *tx)
    .await?;
    let deliverable_rows = sqlx::query_as!(
        DeliverableRow,
        "select d.id, d.contract_id, d.description, d.kind, d.duration_minutes, d.due_on, d.due_day,
                d.status, d.evidence, d.created_at
         from deliverables d join contracts c on c.id = d.contract_id
         where d.organisation_id = $1
           and ($2::uuid is null or c.party_id = $2)",
        organisation_id,
        only_party
    )
    .fetch_all(&mut *tx)
    .await?;

    let starts_on: HashMap<Uuid, Option<Date>> = contract_rows
        .iter()
        .map(|row| (row.id, row.campaign_starts_on))
        .collect();
    let mut deliverables: HashMap<Uuid, Vec<(Deliverable, OffsetDateTime)>> = HashMap::new();
    for row in deliverable_rows {
        let due = Due::stored(row.due_on, row.due_day);
        let deliverable = Deliverable {
            id: row.id,
            description: row.description,
            kind: DeliverableKind::stored(&row.kind),
            duration_minutes: row.duration_minutes.map(stored_minutes),
            due,
            due_on: due.falls_on(starts_on[&row.contract_id]),
            status: DeliverableStatus::stored(&row.status),
            evidence: row.evidence,
        };
        deliverables
            .entry(row.contract_id)
            .or_default()
            .push((deliverable, row.created_at));
    }
    Ok(contract_rows
        .into_iter()
        .map(|row| {
            let mut own = deliverables.remove(&row.id).unwrap_or_default();
            own.sort_by_key(|(deliverable, created_at)| {
                (
                    deliverable.due_on.is_none(),
                    deliverable.due_on,
                    *created_at,
                )
            });
            Contract {
                id: row.id,
                party_id: row.party_id,
                party_name: row.party_name,
                group_id: row.group_id,
                group_name: row.group_name,
                campaign_id: row.campaign_id,
                campaign_name: row.campaign_name,
                brand_name: row.brand_name,
                fee: Money {
                    amount_minor: row.fee_minor,
                    currency: Currency::stored(&row.currency),
                },
                terms: row.terms,
                status: ContractStatus::stored(&row.status),
                signed_at: row.signed_at,
                deliverables: own
                    .into_iter()
                    .map(|(deliverable, _)| deliverable)
                    .collect(),
            }
        })
        .collect())
}

pub async fn board(db: &PgPool, organisation_id: Uuid) -> Result<ContractBoard, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let board = ContractBoard {
        contracts: read(&mut tx, organisation_id, None).await?,
        parties: sqlx::query_as!(
            PartyOption,
            "select id, name from parties where organisation_id = $1 order by lower(name), id",
            organisation_id
        )
        .fetch_all(&mut *tx)
        .await?,
        groups: sqlx::query_as!(
            GroupOption,
            "select g.id, g.name, c.name as campaign_name, b.name as brand_name
             from campaign_groups g
             join campaigns c on c.id = g.campaign_id
             join brands b on b.id = c.brand_id
             where g.organisation_id = $1
             order by lower(b.name), lower(c.name), lower(g.name), g.id",
            organisation_id
        )
        .fetch_all(&mut *tx)
        .await?,
    };
    tx.commit().await?;
    Ok(board)
}

/// The contracts made with one party.
pub async fn of_party(
    db: &PgPool,
    organisation_id: Uuid,
    party_id: Uuid,
) -> Result<Vec<Contract>, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let contracts = read(&mut tx, organisation_id, Some(party_id)).await?;
    tx.commit().await?;
    Ok(contracts)
}

/// The fees of the organisation's signed contracts.
pub async fn commitments(
    db: impl PgExecutor<'_>,
    organisation_id: Uuid,
) -> Result<Vec<Commitment>, sqlx::Error> {
    let rows = sqlx::query!(
        "select group_id, party_id, fee_minor, currency from contracts
         where organisation_id = $1 and status = 'signed'",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Commitment {
            group_id: row.group_id,
            party_id: row.party_id,
            fee: Money {
                amount_minor: row.fee_minor,
                currency: Currency::stored(&row.currency),
            },
        })
        .collect())
}

fn check_fee(fee: &Money) -> Result<(), ContractsError> {
    if (0..=MAX_AMOUNT_MINOR).contains(&fee.amount_minor) {
        Ok(())
    } else {
        Err(ContractsError::InvalidFee)
    }
}

/// Maps a failed write that names a party, group or contract: a foreign key
/// violation means it is not in this organisation.
fn unknown_reference_or_database(error: sqlx::Error) -> ContractsError {
    if violates(&error, &ErrorKind::ForeignKeyViolation) {
        ContractsError::NotFound
    } else {
        ContractsError::Database(error)
    }
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &ContractInput,
) -> Result<(), ContractsError> {
    check_fee(&input.fee)?;
    sqlx::query!(
        "insert into contracts
             (organisation_id, party_id, group_id, fee_minor, currency, terms, status, signed_at)
         values ($1, $2, $3, $4, $5, $6, $7, case when $7 = 'signed' then now() end)",
        organisation_id,
        input.party_id,
        input.group_id,
        input.fee.amount_minor,
        input.fee.currency.as_str(),
        input.terms.as_str(),
        input.status.as_str()
    )
    .execute(db)
    .await
    .map_err(unknown_reference_or_database)?;
    Ok(())
}

pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &ContractInput,
) -> Result<(), ContractsError> {
    check_fee(&input.fee)?;
    let updated = sqlx::query!(
        "update contracts
         set party_id = $3, group_id = $4, fee_minor = $5, currency = $6, terms = $7, status = $8,
             signed_at = case when $8 = 'signed' then coalesce(signed_at, now()) end
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        input.party_id,
        input.group_id,
        input.fee.amount_minor,
        input.fee.currency.as_str(),
        input.terms.as_str(),
        input.status.as_str()
    )
    .execute(db)
    .await
    .map_err(unknown_reference_or_database)?;
    if updated.rows_affected() == 0 {
        return Err(ContractsError::NotFound);
    }
    Ok(())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), ContractsError> {
    let deleted = sqlx::query!(
        "delete from contracts where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ContractsError::NotFound);
    }
    Ok(())
}

pub async fn add_deliverable(
    db: &PgPool,
    organisation_id: Uuid,
    contract_id: Uuid,
    input: &DeliverableInput,
) -> Result<(), ContractsError> {
    let (due_on, due_day) = input.due.columns();
    sqlx::query!(
        "insert into deliverables
             (organisation_id, contract_id, description, duration_minutes, due_on, due_day,
              status, evidence, kind)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        organisation_id,
        contract_id,
        input.description.as_str(),
        input
            .duration_minutes
            .map(|minutes| i32::from(minutes.get())),
        due_on,
        due_day,
        input.status.as_str(),
        input.evidence.as_str(),
        input.kind.as_str()
    )
    .execute(db)
    .await
    .map_err(unknown_reference_or_database)?;
    Ok(())
}

pub async fn update_deliverable(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &DeliverableInput,
) -> Result<(), ContractsError> {
    let (due_on, due_day) = input.due.columns();
    let updated = sqlx::query!(
        "update deliverables
         set description = $3, duration_minutes = $4, due_on = $5, due_day = $6, status = $7,
             evidence = $8, kind = $9
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        input.description.as_str(),
        input
            .duration_minutes
            .map(|minutes| i32::from(minutes.get())),
        due_on,
        due_day,
        input.status.as_str(),
        input.evidence.as_str(),
        input.kind.as_str()
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ContractsError::NotFound);
    }
    Ok(())
}

pub async fn delete_deliverable(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
) -> Result<(), ContractsError> {
    let deleted = sqlx::query!(
        "delete from deliverables where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ContractsError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_is_stored_under_its_serialized_name() {
        for status in ContractStatus::ALL {
            assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
            assert_eq!(ContractStatus::stored(status.as_str()), status);
        }
        for kind in DeliverableKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
            assert_eq!(DeliverableKind::stored(kind.as_str()), kind);
        }
        for status in DeliverableStatus::ALL {
            assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
            assert_eq!(DeliverableStatus::stored(status.as_str()), status);
        }
    }
}
