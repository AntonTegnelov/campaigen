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

use crate::clips::{self, Stretch};
use crate::contracts::{
    self, Contract, ContractsError, Deliverable, DeliverableKind, DeliverableStatus,
};
use crate::discovery::sampling::{SAMPLING_PERIOD, VOD_DAYS};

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
    /// Its past broadcast on Twitch, once the stream ended and when the
    /// channel keeps them.
    pub vod: Option<Vod>,
    /// Longest first.
    pub categories: Vec<PlayedCategory>,
}

/// A past broadcast on Twitch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Vod {
    pub url: String,
    /// Twitch keeps a past broadcast at least this long, longer for some
    /// channels.
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub kept_until: OffsetDateTime,
}

/// A category a stream was seen in, and for how long: a sampling period
/// for each round that saw it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PlayedCategory {
    pub category_id: String,
    pub name: String,
    pub minutes: u32,
    /// Where each stretch in the category starts in the past broadcast, a
    /// sampling period before the first round that saw it; empty without a
    /// past broadcast.
    pub vod_links: Vec<VodLink>,
}

/// A link into a past broadcast.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct VodLink {
    pub url: String,
    /// Where it starts, in seconds into the broadcast.
    pub from_seconds: u32,
}

/// Where a stretch a round saw at `seen_at` starts, in seconds into the
/// broadcast of a stream that started at `started_at`: a sampling period
/// before.
fn stretch_start(started_at: OffsetDateTime, seen_at: OffsetDateTime) -> u32 {
    let offset = (seen_at - started_at - SAMPLING_PERIOD)
        .whole_seconds()
        .max(0);
    u32::try_from(offset).expect("a broadcast lasts far less than a century")
}

/// A link into the past broadcast `url` of a stream that started at
/// `started_at`, a sampling period before `seen_at`.
fn vod_link(url: &str, started_at: OffsetDateTime, seen_at: OffsetDateTime) -> VodLink {
    let offset = stretch_start(started_at, seen_at);
    VodLink {
        url: format!(
            "{url}?t={}h{}m{}s",
            offset / 3600,
            offset / 60 % 60,
            offset % 60
        ),
        from_seconds: offset,
    }
}

/// One sample of a stream since signing.
struct Sample {
    login: String,
    started_at: OffsetDateTime,
    seen_at: OffsetDateTime,
    viewers: i32,
    category_id: String,
    category_name: String,
    vod_url: Option<String>,
    vod_created_at: Option<OffsetDateTime>,
}

/// A stream from its samples, earliest first.
fn stream_of(stream_id: String, samples: &[Sample]) -> ContractStream {
    let first = &samples[0];
    let mut categories: Vec<PlayedCategory> = Vec::new();
    let mut previous: Option<&str> = None;
    for sample in samples {
        let index = if let Some(index) = categories
            .iter()
            .position(|category| category.category_id == sample.category_id)
        {
            index
        } else {
            categories.push(PlayedCategory {
                category_id: sample.category_id.clone(),
                name: sample.category_name.clone(),
                minutes: 0,
                vod_links: Vec::new(),
            });
            categories.len() - 1
        };
        let category = &mut categories[index];
        category.minutes += period_minutes();
        if previous != Some(sample.category_id.as_str())
            && let Some(url) = &first.vod_url
        {
            category
                .vod_links
                .push(vod_link(url, first.started_at, sample.seen_at));
        }
        previous = Some(sample.category_id.as_str());
    }
    categories.sort_by(|a, b| b.minutes.cmp(&a.minutes).then_with(|| a.name.cmp(&b.name)));
    let count = i64::try_from(samples.len()).expect("a small count");
    let viewer_sum: i64 = samples.iter().map(|sample| i64::from(sample.viewers)).sum();
    ContractStream {
        stream_id,
        login: first.login.clone(),
        started_at: first.started_at,
        last_seen: samples.last().expect("a stream has samples").seen_at,
        average_viewers: u32::try_from(viewer_sum / count)
            .expect("the table keeps viewer counts from being negative"),
        peak_viewers: samples
            .iter()
            .map(|sample| u32::try_from(sample.viewers).expect("viewer counts are not negative"))
            .max()
            .expect("a stream has samples"),
        vod: first
            .vod_url
            .clone()
            .zip(first.vod_created_at)
            .map(|(url, created_at)| Vod {
                url,
                kept_until: created_at + Duration::days(i64::from(VOD_DAYS)),
            }),
        categories,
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
        r#"select s.stream_id as "stream_id!", t.login, s.started_at as "started_at!",
                  r.started_at as seen_at, s.viewers, s.category_id, s.category_name,
                  v.url as "vod_url?", v.created_at as "vod_created_at?"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           join tracked_channels t on t.login = lower(i.handle)
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           left join stream_vods v on v.stream_id = s.stream_id
           where c.organisation_id = $1 and c.id = $2
             and s.stream_id is not null and r.started_at >= c.signed_at
           order by s.stream_id, r.started_at"#,
        organisation_id,
        contract_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut by_stream: Vec<(String, Vec<Sample>)> = Vec::new();
    for row in rows {
        let sample = Sample {
            login: row.login,
            started_at: row.started_at,
            seen_at: row.seen_at,
            viewers: row.viewers,
            category_id: row.category_id,
            category_name: row.category_name,
            vod_url: row.vod_url,
            vod_created_at: row.vod_created_at,
        };
        match by_stream.last_mut() {
            Some((stream_id, samples)) if *stream_id == row.stream_id => samples.push(sample),
            _ => by_stream.push((row.stream_id, vec![sample])),
        }
    }
    let mut streams: Vec<ContractStream> = by_stream
        .into_iter()
        .map(|(stream_id, samples)| stream_of(stream_id, &samples))
        .collect();
    streams.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.stream_id.cmp(&b.stream_id))
    });
    Ok(ContractStreams { signed_at, streams })
}

/// A pending deliverable what the party did since signing decides. A stream
/// with a length is verified once the streams hold its minutes in the
/// group's categories before it is due, and missed once it is overdue
/// without them. A video is verified by an upload to YouTube before it is
/// due that names one of the group's search terms.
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
    pub measure: ProposalMeasure,
    /// What confirming the proposal writes as the deliverable's evidence.
    pub evidence: String,
    /// The stretches of streams that count for a deliverable proposed as
    /// delivered, clipped once it is confirmed.
    #[serde(skip)]
    #[ts(skip)]
    pub stretches: Vec<Stretch>,
}

/// What a proposal goes by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum ProposalMeasure {
    Minutes {
        needed: u16,
        /// In the group's categories, since signing and before it was due.
        streamed: u32,
    },
    Upload {
        title: String,
        url: String,
        /// The search term it names.
        term: String,
    },
}

/// An upload to the party's YouTube channel since signing that names one of
/// the group's search terms.
struct MatchingUpload {
    title: String,
    url: String,
    published_at: OffsetDateTime,
    term: String,
}

/// The words of `text`, lower-case: its runs of letters and digits.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The first of `terms` that `title` or `description` names as whole words,
/// in order and whatever their case, as the term's words joined by spaces.
fn named_term(terms: &[String], title: &str, description: &str) -> Option<String> {
    let texts = [words(title), words(description)];
    terms
        .iter()
        .map(|term| words(term))
        .find(|term| {
            !term.is_empty()
                && texts
                    .iter()
                    .any(|text| text.windows(term.len()).any(|run| run == term.as_slice()))
        })
        .map(|term| term.join(" "))
}

/// The uploads that name one of their group's search terms, per signed
/// contract of the organisation, earliest first.
async fn matching_uploads(
    db: &PgPool,
    organisation_id: Uuid,
) -> Result<HashMap<Uuid, Vec<MatchingUpload>>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select c.id as contract_id, u.video_id, u.title, u.description, u.published_at,
                  d.youtube_terms
           from contracts c
           join discovery_criteria d on d.group_id = c.group_id
           join party_identities i on i.party_id = c.party_id and i.channel = 'youtube'
           join youtube_channels y
             on y.channel_id = btrim(i.handle)
                or lower(y.handle) = lower('@' || ltrim(btrim(i.handle), '@'))
           join youtube_uploads u on u.channel_id = y.channel_id
           where c.organisation_id = $1 and c.status = 'signed'
             and u.published_at >= c.signed_at
           order by c.id, u.published_at, u.video_id"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    let mut uploads: HashMap<Uuid, Vec<MatchingUpload>> = HashMap::new();
    let mut last: Option<(Uuid, String)> = None;
    for row in rows {
        // A party may give the same channel by its id and by its handle.
        let key = (row.contract_id, row.video_id);
        if last.as_ref() == Some(&key) {
            continue;
        }
        let Some(term) = named_term(&row.youtube_terms, &row.title, &row.description) else {
            last = Some(key);
            continue;
        };
        uploads
            .entry(row.contract_id)
            .or_default()
            .push(MatchingUpload {
                title: row.title,
                url: format!("https://www.youtube.com/watch?v={}", key.1),
                published_at: row.published_at,
                term,
            });
        last = Some(key);
    }
    Ok(uploads)
}

/// A broadcast's samples in a contract's group categories.
struct CountedStream {
    stream_id: String,
    started_at: OffsetDateTime,
    /// When each round that saw it in the categories started.
    rounds: Vec<OffsetDateTime>,
    categories: Vec<String>,
    /// Its past broadcast, once looked up.
    vod_url: Option<String>,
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
                  s.category_name, v.url as "vod_url?"
           from contracts c
           join party_identities i on i.party_id = c.party_id and i.channel = 'twitch'
           join tracked_channels t on t.login = lower(i.handle)
           join stream_samples s on s.channel_id = t.channel_id
           join sampling_rounds r on r.id = s.round_id
           left join stream_vods v on v.stream_id = s.stream_id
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
                vod_url: row.vod_url,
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

/// A line of evidence for each stream the chosen looks belong to, linking
/// into its past broadcast where the first of them was seen.
fn evidence_lines(streams: &[CountedStream], looks: &[Look], chosen: &[usize]) -> Vec<String> {
    let shown = format_description!("[year]-[month]-[day] [hour]:[minute] UTC");
    let mut per_stream: Vec<(u32, Option<OffsetDateTime>)> = vec![(0, None); streams.len()];
    for index in chosen {
        let look = &looks[*index];
        let (minutes, first_seen) = &mut per_stream[look.stream];
        *minutes += period_minutes();
        first_seen.get_or_insert(look.at);
    }
    streams
        .iter()
        .zip(per_stream)
        .filter_map(|(stream, (minutes, first_seen))| first_seen.map(|at| (stream, minutes, at)))
        .map(|(stream, minutes, first_seen)| {
            let mut line = format!(
                "- Twitch stream {} started {}: {minutes} minutes of {}",
                stream.stream_id,
                stream
                    .started_at
                    .format(shown)
                    .expect("the format has only date and time parts"),
                stream.categories.join(", ")
            );
            if let Some(url) = &stream.vod_url {
                write!(
                    line,
                    ", {}",
                    vod_link(url, stream.started_at, first_seen).url
                )
                .expect("writing to a string succeeds");
            }
            line
        })
        .collect()
}

/// For each stream the chosen looks belong to, the stretch from a sampling
/// period before the first of them to the last.
fn stretches(streams: &[CountedStream], looks: &[Look], chosen: &[usize]) -> Vec<Stretch> {
    let mut seen: Vec<Option<(OffsetDateTime, OffsetDateTime)>> = vec![None; streams.len()];
    for index in chosen {
        let look = &looks[*index];
        let (first, last) = seen[look.stream].get_or_insert((look.at, look.at));
        *first = (*first).min(look.at);
        *last = (*last).max(look.at);
    }
    streams
        .iter()
        .zip(seen)
        .filter_map(|(stream, seen)| seen.map(|(first, last)| (stream, first, last)))
        .map(|(stream, first, last)| {
            let from_seconds = stretch_start(stream.started_at, first);
            let to = (last - stream.started_at).whole_seconds();
            // A round may start moments before the stream it sees, so the
            // stretch lasts at least a minute.
            let to_seconds = u32::try_from(to.max(0))
                .expect("a broadcast lasts far less than a century")
                .max(from_seconds + 60);
            Stretch {
                stream_id: stream.stream_id.clone(),
                from_seconds,
                to_seconds,
            }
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

/// What the party did since signing proposes for the pending deliverables
/// of `contracts` (the organisation's), on `today`.
///
/// A stream with a length is checked by the streams when the group
/// names Twitch categories and the party has a Twitch login. A contract's
/// deliverables share its streams: in the order they are due, each pending
/// or verified one takes the earliest minutes no earlier one took, from
/// before the end of its due day. It is proposed as delivered once it takes
/// its minutes, and as missed once it is overdue without them, provided
/// sampling ran through the time from signing to its due day.
///
/// A video is checked by the party's YouTube uploads: in the same order,
/// each pending or verified one takes the earliest upload naming one of the
/// group's search terms that no earlier one took, from before the end of
/// its due day, and is proposed as delivered once it takes one. It is never
/// proposed as missed, since the scan reads only a channel's latest
/// uploads.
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
    let uploads = matching_uploads(db, organisation_id).await?;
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
        let no_uploads = Vec::new();
        let uploads = uploads.get(&contract.id).unwrap_or(&no_uploads);
        let mut uploads_taken = vec![false; uploads.len()];
        let Some(signed_at) = contract.signed_at else {
            continue;
        };
        let no_streams = Vec::new();
        let checkable = streams.get(&contract.id);
        let streams = checkable.unwrap_or(&no_streams);
        let looks = looks_of(streams);
        let mut taken = vec![false; looks.len()];
        for deliverable in &contract.deliverables {
            if deliverable.status == DeliverableStatus::Missed {
                continue;
            }
            let due_end = deliverable
                .due_on
                .map(|due_on| due_on.midnight().assume_utc() + Duration::days(1));
            if deliverable.kind == DeliverableKind::Video {
                let upload = (0..uploads.len()).find(|index| {
                    !uploads_taken[*index]
                        && due_end.is_none_or(|until| uploads[*index].published_at < until)
                });
                let Some(index) = upload else {
                    continue;
                };
                uploads_taken[index] = true;
                if deliverable.status == DeliverableStatus::Pending {
                    proposals.push(upload_proposal(contract, deliverable, &uploads[index]));
                }
                continue;
            }
            let (DeliverableKind::Stream, Some(needed), true) = (
                deliverable.kind,
                deliverable.duration_minutes,
                checkable.is_some(),
            ) else {
                continue;
            };
            let chosen = take(&looks, &mut taken, due_end, needed.get());
            if deliverable.status != DeliverableStatus::Pending {
                continue;
            }
            let needed = needed.get();
            let streamed = u32::try_from(chosen.len()).expect("a small count") * period_minutes();
            let missed = deliverable.due_on.is_some_and(|due_on| due_on < today)
                && due_end.is_some_and(|until| sampled_throughout(&rounds, signed_at, until));
            let Some((proposed, summary)) = judged_minutes(streamed, needed, missed) else {
                continue;
            };
            let mut evidence = summary;
            for line in evidence_lines(streams, &looks, &chosen) {
                write!(evidence, "\n{line}").expect("writing to a string succeeds");
            }
            let stretches = if proposed == DeliverableStatus::Verified {
                stretches(streams, &looks, &chosen)
            } else {
                Vec::new()
            };
            proposals.push(DeliverableProposal {
                contract_id: contract.id,
                deliverable_id: deliverable.id,
                party_id: contract.party_id,
                party_name: contract.party_name.clone(),
                description: deliverable.description.clone(),
                proposed,
                measure: ProposalMeasure::Minutes { needed, streamed },
                evidence,
                stretches,
            });
        }
    }
    Ok(proposals)
}

/// What `streamed` of `needed` minutes propose for a pending deliverable,
/// with the evidence's first line: delivered once they are enough, missed
/// when not and the deliverable is `missed`, and nothing otherwise.
fn judged_minutes(streamed: u32, needed: u16, missed: bool) -> Option<(DeliverableStatus, String)> {
    let period = period_minutes();
    if streamed >= u32::from(needed) {
        Some((
            DeliverableStatus::Verified,
            format!(
                "Streamed {streamed} of {needed} minutes in the group's categories, sampled every {period} minutes:"
            ),
        ))
    } else if missed {
        Some((
            DeliverableStatus::Missed,
            format!(
                "Streamed {streamed} of {needed} minutes in the group's categories by the day it was due, sampled every {period} minutes."
            ),
        ))
    } else {
        None
    }
}

fn upload_proposal(
    contract: &Contract,
    deliverable: &Deliverable,
    upload: &MatchingUpload,
) -> DeliverableProposal {
    let shown = format_description!("[year]-[month]-[day] [hour]:[minute] UTC");
    DeliverableProposal {
        contract_id: contract.id,
        deliverable_id: deliverable.id,
        party_id: contract.party_id,
        party_name: contract.party_name.clone(),
        description: deliverable.description.clone(),
        proposed: DeliverableStatus::Verified,
        measure: ProposalMeasure::Upload {
            title: upload.title.clone(),
            url: upload.url.clone(),
            term: upload.term.clone(),
        },
        evidence: format!(
            "Uploaded to YouTube {}, naming \"{}\": {}, {}",
            upload
                .published_at
                .format(shown)
                .expect("the format has only date and time parts"),
            upload.term,
            upload.title,
            upload.url
        ),
        stretches: Vec::new(),
    }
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

/// Sets a pending deliverable to what the streams propose on `today`, adds
/// the proposal's evidence after any it had, and leaves a clip waiting for
/// each stretch of a stream that counted.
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
    let mut tx = db.begin().await?;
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
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ConfirmError::NothingProposed);
    }
    clips::leave_waiting(
        &mut tx,
        organisation_id,
        deliverable_id,
        &proposal.stretches,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
