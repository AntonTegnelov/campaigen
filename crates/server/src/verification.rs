//! Whether creators deliver what their contracts ask. A contracted
//! creator's streams are read from the samples viewer sampling keeps, which
//! look the creator up every round while a deliverable is pending.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use crate::contracts::ContractsError;
use crate::discovery::sampling::SAMPLING_PERIOD;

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

    let period_minutes =
        u32::try_from(SAMPLING_PERIOD.as_secs() / 60).expect("the period is minutes long");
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
