//! What needs attention: reminders read from the state of every campaign,
//! without an LLM. The inbox shows them, and the daily planning run works
//! from them.

use serde::Serialize;
use sqlx::PgPool;
use time::{Date, Duration, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use crate::ads::pacing::{self, AdsOverPlan};
use crate::contacts::Channel;
use crate::contracts::{self, ContractStatus, DeliverableStatus};
use crate::planning::releases::{self, ReleaseDue};
use crate::planning::schedule::{self, OutdatedSchedule};
use crate::verification::{self, DeliverableProposal};

/// How far ahead a deliverable counts as due soon.
const DUE_SOON: Duration = Duration::days(7);

/// A contact whose conversation ends with a message from them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Unanswered {
    pub party_id: Uuid,
    pub name: String,
    /// Where and when their last message came.
    pub channel: Channel,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub since: OffsetDateTime,
}

/// A lead nobody has exchanged a message with yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct NotContacted {
    pub party_id: Uuid,
    pub name: String,
}

/// A deliverable of a signed contract, not yet verified or missed, due
/// within a week or overdue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DeliverableDue {
    pub contract_id: Uuid,
    pub deliverable_id: Uuid,
    pub party_id: Uuid,
    pub party_name: String,
    pub description: String,
    #[ts(type = "string")]
    pub due_on: Date,
    pub overdue: bool,
}

/// Everything that needs attention in an organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Attention {
    /// Longest waiting first.
    pub unanswered: Vec<Unanswered>,
    /// Earliest due first.
    pub deliverables_due: Vec<DeliverableDue>,
    /// Deliverables the streams since signing decide, for a member to
    /// confirm. By contract, then by due date.
    pub proposals: Vec<DeliverableProposal>,
    /// Ads that still run although nothing is left of their plan.
    pub ads_over_plan: Vec<AdsOverPlan>,
    /// Earliest due first.
    pub releases_due: Vec<ReleaseDue>,
    /// Campaigns whose first day changed since their schedule was made.
    pub outdated_schedules: Vec<OutdatedSchedule>,
    /// By name.
    pub not_contacted: Vec<NotContacted>,
}

/// What needs attention in the organisation on `today`. Only contacts
/// followed through the pipeline and not declined count: one kept off it,
/// such as an ad platform, sends mail nobody answers.
pub async fn of_organisation(
    db: &PgPool,
    organisation_id: Uuid,
    today: Date,
) -> Result<Attention, sqlx::Error> {
    let unanswered = sqlx::query!(
        r#"select last.party_id as "party_id!", p.name, last.channel as "channel!",
                  last.sent_at as "sent_at!"
           from (select distinct on (c.party_id) c.party_id, c.channel, c.direction, c.sent_at
                 from conversations c
                 where c.organisation_id = $1
                 order by c.party_id, c.sent_at desc, c.logged_at desc nulls last, c.id) last
           join parties p on p.id = last.party_id
           where last.direction = 'inbound' and p.pipeline_stage is not null
             and p.pipeline_stage <> 'declined'
           order by last.sent_at, p.id"#,
        organisation_id
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|row| Unanswered {
        party_id: row.party_id,
        name: row.name,
        channel: Channel::stored(&row.channel),
        since: row.sent_at,
    })
    .collect();
    let not_contacted = sqlx::query_as!(
        NotContacted,
        "select p.id as party_id, p.name from parties p
         where p.organisation_id = $1 and p.pipeline_stage = 'lead'
           and not exists (select 1 from conversations c where c.party_id = p.id)
         order by lower(p.name), p.id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    let board = contracts::board(db, organisation_id).await?;
    let proposals = verification::proposals(db, organisation_id, &board.contracts, today).await?;
    let mut deliverables_due: Vec<DeliverableDue> = board
        .contracts
        .into_iter()
        .filter(|contract| contract.status == ContractStatus::Signed)
        .flat_map(|contract| {
            contract
                .deliverables
                .into_iter()
                .filter(|deliverable| deliverable.status == DeliverableStatus::Pending)
                .filter_map(move |deliverable| {
                    let due_on = deliverable.due_on?;
                    (due_on <= today + DUE_SOON).then(|| DeliverableDue {
                        contract_id: contract.id,
                        deliverable_id: deliverable.id,
                        party_id: contract.party_id,
                        party_name: contract.party_name.clone(),
                        description: deliverable.description,
                        due_on,
                        overdue: due_on < today,
                    })
                })
        })
        .collect();
    deliverables_due.sort_by_key(|due| (due.due_on, due.deliverable_id));
    Ok(Attention {
        unanswered,
        deliverables_due,
        proposals,
        ads_over_plan: pacing::ads_over_plan(db, organisation_id, today).await?,
        releases_due: releases::due(db, organisation_id, today).await?,
        outdated_schedules: schedule::outdated(db, organisation_id, today).await?,
        not_contacted,
    })
}
