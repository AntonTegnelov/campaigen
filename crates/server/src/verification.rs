//! Whether creators deliver what their contracts ask. A contracted
//! creator's streams are read from the samples viewer sampling keeps, which
//! look the creator up every round while a deliverable is pending. A
//! deliverable with a length is proposed as verified or missed from the
//! minutes streamed in its group's categories, for a member to confirm.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::Serialize;
use sqlx::PgPool;
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use crate::contracts::{self, Contract, ContractsError, DeliverableStatus};
use crate::discovery::sampling::SAMPLING_PERIOD;

fn period_minutes() -> u32 {
    u32::try_from(SAMPLING_PERIOD.as_secs() / 60).expect("the period is minutes long")
}

/// The Twitch streams a contract's party made since it was signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ContractStreams {
    /// None while the contract is not signed, and then there are no
    /// streams.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub signed_at: Option<OffsetDateTime>,
    /// Latest first.
    pub streams: Vec<ContractStream>,
}

/// One broadcast, as the sampling rounds that saw it live recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ContractStream {
    pub stream_id: String,
    pub login: String,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub started_at: OffsetDateTime,
    /// When a round last saw it live.
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub last_seen: OffsetDateTime,
    pub average_viewers: u32,
    pub peak_viewers: u32,
    /// Longest first.
    pub categories: Vec<PlayedCategory>,
}

/// A category a stream was seen in, and for how long: a sampling period
/// for each round that saw it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PlayedCategory {
    pub category_id: String,
    pub name: String,
    pub minutes: u32,
}

/// What one stream's samples in one category add up to.
struct Part {
    login: String,
    started_at: OffsetDateTime,
    last_seen: OffsetDateTime,
    samples: u32,
    viewer_sum: i64,
    peak_viewers: u32,
    category: PlayedCategory,
}

fn stream_of(stream_id: String, mut parts: Vec<Part>) -> ContractStream {
    parts.sort_by(|a, b| {
        b.category
            .minutes
            .cmp(&a.category.minutes)
            .then_with(|| a.category.name.cmp(&b.category.name))
    });
    let samples: u32 = parts.iter().map(|part| part.samples).sum();
    let viewer_sum: i64 = parts.iter().map(|part| part.viewer_sum).sum();
    ContractStream {
        stream_id,
        login: parts[0].login.clone(),
        started_at: parts
            .iter()
            .map(|part| part.started_at)
            .min()
            .expect("a stream has a part"),
        last_seen: parts
            .iter()
            .map(|part| part.last_seen)
            .max()
            .expect("a stream has a part"),
        average_viewers: u32::try_from(viewer_sum / i64::from(samples))
            .expect("an average of viewer counts fits as they do"),
        peak_viewers: parts
            .iter()
            .map(|part| part.peak_viewers)
            .max()
            .expect("a stream has a part"),
        categories: parts.into_iter().map(|part| part.category).collect(),
    }
}

/// The Twitch streams of a contract's party since it was signed.
///
/// # Errors
///
/// [`ContractsError::NotFound`] when the organisation has no such contract.
///
/// # Panics
///
/// Never: the tables keep counts from being negative.
pub async fn contract_streams(
    db: &PgPool,
    organisation_id: Uuid,
    contract_id: Uuid,
) -> Result<ContractStreams, ContractsError> {
    let mut tx = db.begin().await?;
    let signed_at = sqlx::query_scalar!(
        "select signed_at from contracts where organisation_id = $1 and id = $2",
        organisation_id,
        contract_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ContractsError::NotFound)?;
    let rows = sqlx::query!(
        r#"select s.stream_id as "stream_id!", t.login,
                  min(s.started_at) as "started_at!", max(r.started_at) as "last_seen!",
                  s.category_id, max(s.category_name) as "category_name!",
                  count(*) as "samples!", sum(s.viewers) as "viewer_sum!",
                  max(s.viewers) as "peak_viewers!"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           join tracked_channels t on t.login = lower(i.handle)
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           where c.organisation_id = $1 and c.id = $2
             and s.stream_id is not null and r.started_at >= c.signed_at
           group by s.stream_id, t.login, s.category_id"#,
        organisation_id,
        contract_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let period_minutes = period_minutes();
    let mut by_stream: HashMap<String, Vec<Part>> = HashMap::new();
    for row in rows {
        let samples = u32::try_from(row.samples).expect("a count is not negative");
        by_stream.entry(row.stream_id).or_default().push(Part {
            login: row.login,
            started_at: row.started_at,
            last_seen: row.last_seen,
            samples,
            viewer_sum: row.viewer_sum,
            peak_viewers: u32::try_from(row.peak_viewers)
                .expect("the table keeps viewer counts from being negative"),
            category: PlayedCategory {
                category_id: row.category_id,
                name: row.category_name,
                minutes: samples * period_minutes,
            },
        });
    }
    let mut streams: Vec<ContractStream> = by_stream
        .into_iter()
        .map(|(stream_id, parts)| stream_of(stream_id, parts))
        .collect();
    streams.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.stream_id.cmp(&b.stream_id))
    });
    Ok(ContractStreams { signed_at, streams })
}

/// A pending deliverable the streams since signing decide: verified once
/// they hold its minutes in the group's categories before it is due, missed
/// once it is overdue without them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DeliverableProposal {
    pub contract_id: Uuid,
    pub deliverable_id: Uuid,
    pub party_id: Uuid,
    pub party_name: String,
    pub description: String,
    /// Verified or missed.
    pub proposed: DeliverableStatus,
    pub minutes_needed: u16,
    /// In the group's categories, since signing and before it was due.
    pub minutes_streamed: u32,
    /// What confirming the proposal writes as the deliverable's evidence.
    pub evidence: String,
}

/// A broadcast's samples in a contract's group categories.
struct CountedStream {
    stream_id: String,
    started_at: OffsetDateTime,
    /// When each round that saw it in the categories started.
    rounds: Vec<OffsetDateTime>,
    categories: Vec<String>,
}

/// The streams of the signed contracts that can be checked: their group
/// names Twitch categories, and their party a Twitch login. Each stream's
/// samples are those in the group's categories since signing.
async fn counted_streams(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<HashMap<Uuid, Vec<CountedStream>>, sqlx::Error> {
    let checkable = sqlx::query_scalar!(
        r#"select c.id from contracts c
           where c.organisation_id = $1 and c.status = 'signed'
             and exists (select 1 from discovery_categories g where g.group_id = c.group_id)
             and exists (select 1 from party_identities i
                         where i.party_id = c.party_id and i.channel = 'twitch'
                           and lower(i.handle) ~ '^[a-z0-9_]{1,25}$')"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    let rows = sqlx::query!(
        r#"select c.id as contract_id, s.stream_id as "stream_id!",
                  s.started_at as "started_at!", r.started_at as round_started_at,
                  s.category_name
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           join tracked_channels t on t.login = lower(i.handle)
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           where c.id = any($1) and s.stream_id is not null and r.started_at >= c.signed_at
             and s.category_id in (select g.category_id from discovery_categories g
                                   where g.group_id = c.group_id)
           order by c.id, s.started_at, s.stream_id, r.started_at"#,
        &checkable
    )
    .fetch_all(db)
    .await?;
    let mut streams: HashMap<Uuid, Vec<CountedStream>> = checkable
        .into_iter()
        .map(|contract| (contract, Vec::new()))
        .collect();
    for row in rows {
        let of_contract = streams
            .get_mut(&row.contract_id)
            .expect("the rows are of checkable contracts");
        let same_stream = of_contract
            .last()
            .is_some_and(|stream| stream.stream_id == row.stream_id);
        if !same_stream {
            of_contract.push(CountedStream {
                stream_id: row.stream_id,
                started_at: row.started_at,
                rounds: Vec::new(),
                categories: Vec::new(),
            });
        }
        let stream = of_contract.last_mut().expect("a stream was just pushed");
        stream.rounds.push(row.round_started_at);
        if !stream.categories.contains(&row.category_name) {
            stream.categories.push(row.category_name);
        }
    }
    Ok(streams)
}

/// A round that saw one of a contract's streams in its group's categories.
struct Look {
    at: OffsetDateTime,
    /// Its index among the contract's streams.
    stream: usize,
}

/// The rounds of `streams`, earliest first.
fn looks_of(streams: &[CountedStream]) -> Vec<Look> {
    let mut looks: Vec<Look> = streams
        .iter()
        .enumerate()
        .flat_map(|(stream, counted)| {
            counted
                .rounds
                .iter()
                .map(move |at| Look { at: *at, stream })
        })
        .collect();
    looks.sort_by_key(|look| look.at);
    looks
}

/// Takes the earliest looks not taken yet from before `until` (any time
/// when none), up to `needed` minutes' worth, and returns their indices.
fn take(
    looks: &[Look],
    taken: &mut [bool],
    until: Option<OffsetDateTime>,
    needed: u16,
) -> Vec<usize> {
    let wanted = u32::from(needed).div_ceil(period_minutes());
    let chosen: Vec<usize> = looks
        .iter()
        .enumerate()
        .filter(|(index, look)| !taken[*index] && until.is_none_or(|until| look.at < until))
        .map(|(index, _)| index)
        .take(usize::try_from(wanted).expect("a small count"))
        .collect();
    for index in &chosen {
        taken[*index] = true;
    }
    chosen
}

/// A line of evidence for each stream the chosen looks belong to.
fn evidence_lines(streams: &[CountedStream], looks: &[Look], chosen: &[usize]) -> Vec<String> {
    let shown = format_description!("[year]-[month]-[day] [hour]:[minute] UTC");
    let mut per_stream: Vec<u32> = vec![0; streams.len()];
    for index in chosen {
        per_stream[looks[*index].stream] += period_minutes();
    }
    streams
        .iter()
        .zip(per_stream)
        .filter(|(_, minutes)| *minutes > 0)
        .map(|(stream, minutes)| {
            format!(
                "- Twitch stream {} started {}: {minutes} minutes of {}",
                stream.stream_id,
                stream
                    .started_at
                    .format(shown)
                    .expect("the format has only date and time parts"),
                stream.categories.join(", ")
            )
        })
        .collect()
}

/// Whether finished sampling rounds cover at least nine tenths of the
/// period from `from` to `until`, so that streams missing from it were not
/// streamed rather than not looked for.
fn sampled_throughout(
    rounds: &[OffsetDateTime],
    from: OffsetDateTime,
    until: OffsetDateTime,
) -> bool {
    let period = i64::try_from(SAMPLING_PERIOD.as_secs()).expect("the period is short");
    let expected = (until - from).whole_seconds() / period;
    let held = rounds
        .iter()
        .filter(|round| (from..until).contains(*round))
        .count();
    i64::try_from(held).expect("a small count") * 10 >= expected * 9
}

/// What the streams since signing propose for the pending deliverables with
/// a length of `contracts` (the organisation's), on `today`. A deliverable
/// is proposed only when its contract is signed and can be checked: the
/// group names Twitch categories and the party has a Twitch login.
///
/// A contract's deliverables share its streams: in the order they are due,
/// each pending or verified one takes the earliest minutes no earlier one
/// took, from before the end of its due day. A deliverable is proposed as
/// delivered once it takes its minutes, and as missed once it is overdue
/// without them, provided sampling ran through the time from signing to
/// its due day.
///
/// # Errors
///
/// Fails when the database does.
///
/// # Panics
///
/// Never: a signed contract has a signing time, and the counts are small.
pub async fn proposals(
    db: &PgPool,
    organisation_id: Uuid,
    contracts: &[Contract],
    today: Date,
) -> Result<Vec<DeliverableProposal>, sqlx::Error> {
    let streams = counted_streams(db, organisation_id).await?;
    let earliest_signing = contracts
        .iter()
        .filter(|contract| streams.contains_key(&contract.id))
        .filter_map(|contract| contract.signed_at)
        .min();
    let rounds = match earliest_signing {
        Some(from) => {
            sqlx::query_scalar!(
                "select started_at from sampling_rounds
                 where finished_at is not null and started_at >= $1",
                from
            )
            .fetch_all(db)
            .await?
        }
        None => Vec::new(),
    };
    let mut proposals = Vec::new();
    for contract in contracts {
        let Some(streams) = streams.get(&contract.id) else {
            continue;
        };
        let signed_at = contract
            .signed_at
            .expect("a check keeps a signed contract's signing time");
        let looks = looks_of(streams);
        let mut taken = vec![false; looks.len()];
        for deliverable in &contract.deliverables {
            let Some(needed) = deliverable.duration_minutes else {
                continue;
            };
            if deliverable.status == DeliverableStatus::Missed {
                continue;
            }
            let due_end = deliverable
                .due_on
                .map(|due_on| due_on.midnight().assume_utc() + Duration::days(1));
            let chosen = take(&looks, &mut taken, due_end, needed.get());
            if deliverable.status != DeliverableStatus::Pending {
                continue;
            }
            let needed = needed.get();
            let streamed = u32::try_from(chosen.len()).expect("a small count") * period_minutes();
            let overdue = deliverable.due_on.is_some_and(|due_on| due_on < today);
            let (proposed, summary) = if streamed >= u32::from(needed) {
                (
                    DeliverableStatus::Verified,
                    format!(
                        "Streamed {streamed} of {needed} minutes in the group's categories, sampled every {} minutes:",
                        period_minutes()
                    ),
                )
            } else if overdue
                && due_end.is_some_and(|until| sampled_throughout(&rounds, signed_at, until))
            {
                (
                    DeliverableStatus::Missed,
                    format!(
                        "Streamed {streamed} of {needed} minutes in the group's categories by the day it was due, sampled every {} minutes.",
                        period_minutes()
                    ),
                )
            } else {
                continue;
            };
            let mut evidence = summary;
            for line in evidence_lines(streams, &looks, &chosen) {
                write!(evidence, "\n{line}").expect("writing to a string succeeds");
            }
            proposals.push(DeliverableProposal {
                contract_id: contract.id,
                deliverable_id: deliverable.id,
                party_id: contract.party_id,
                party_name: contract.party_name.clone(),
                description: deliverable.description.clone(),
                proposed,
                minutes_needed: needed,
                minutes_streamed: streamed,
                evidence,
            });
        }
    }
    Ok(proposals)
}

#[derive(Debug, thiserror::Error)]
pub enum ConfirmError {
    #[error("not found")]
    NotFound,
    /// The streams no longer decide the deliverable, or it was decided.
    #[error("nothing is proposed for the deliverable")]
    NothingProposed,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Sets a pending deliverable to what the streams propose on `today`, and
/// adds the proposal's evidence after any it had.
///
/// # Errors
///
/// [`ConfirmError::NotFound`] when the organisation has no such
/// deliverable, [`ConfirmError::NothingProposed`] when nothing is proposed
/// for it.
pub async fn confirm_proposal(
    db: &PgPool,
    organisation_id: Uuid,
    deliverable_id: Uuid,
    today: Date,
) -> Result<(), ConfirmError> {
    let exists = sqlx::query_scalar!(
        r#"select 1 as "one!" from deliverables where organisation_id = $1 and id = $2"#,
        organisation_id,
        deliverable_id
    )
    .fetch_optional(db)
    .await?;
    if exists.is_none() {
        return Err(ConfirmError::NotFound);
    }
    let board = contracts::board(db, organisation_id).await?;
    let proposal = proposals(db, organisation_id, &board.contracts, today)
        .await?
        .into_iter()
        .find(|proposal| proposal.deliverable_id == deliverable_id)
        .ok_or(ConfirmError::NothingProposed)?;
    let updated = sqlx::query!(
        "update deliverables
         set status = $3,
             evidence = case when evidence = '' then $4 else evidence || E'\\n\\n' || $4 end
         where organisation_id = $1 and id = $2 and status = 'pending'",
        organisation_id,
        deliverable_id,
        proposal.proposed.as_str(),
        proposal.evidence
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ConfirmError::NothingProposed);
    }
    Ok(())
}
