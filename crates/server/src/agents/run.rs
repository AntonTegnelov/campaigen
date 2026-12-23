//! The daily planning run: once a day per organisation, it turns what needs
//! attention into drafts and ad budgets for approval, and tasks. Nothing it
//! makes is sent or changes a budget.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{AgentDraft, DraftKind, DraftRequest, PlanningAgent};
use crate::ads::pacing;
use crate::attention;
use crate::channels::drafts::{self, DraftsError, MailDraftInput};
use crate::channels::whispers::{self, WhisperDraftInput, WhispersError};
use crate::channels::{self, mail, twitch};
use crate::contacts::{self, Channel, ContactsError};
use crate::text::{Body, Name};

/// What one run prepared.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RunSummary {
    /// Contacts the agent drafted a message to.
    pub drafted: usize,
    /// Contacts with nothing to send a draft on.
    pub without_channel: usize,
    /// Contacts the agent wrote no usable draft for.
    pub failed: usize,
    /// Tasks made for overdue deliverables.
    pub tasks: usize,
    /// Lower budgets proposed for ads that would exceed their plan.
    pub ad_budgets: usize,
}

/// What the run did for one contact.
enum Outcome {
    Drafted(DraftKind),
    NoChannel,
    Failed(String),
}

impl Outcome {
    fn stored(&self) -> (&'static str, String) {
        match self {
            Self::Drafted(DraftKind::Mail) => ("mail", String::new()),
            Self::Drafted(DraftKind::Whisper) => ("whisper", String::new()),
            Self::NoChannel => ("no_channel", String::new()),
            Self::Failed(detail) => ("failed", detail.clone()),
        }
    }
}

/// Where a draft to a contact goes.
enum Route {
    Mail { mailbox_id: Uuid, to: String },
    Whisper { account_id: Uuid, to: String },
}

/// Runs the organisation's planning for `today`, unless it already ran
/// that day; then it returns `None`. A run that stopped partway is
/// finished. Without an agent it drafts nothing, and does the rest.
///
/// # Errors
///
/// When the database fails.
pub async fn plan_organisation(
    db: &PgPool,
    agent: Option<&dyn PlanningAgent>,
    organisation_id: Uuid,
    today: Date,
) -> Result<Option<RunSummary>, sqlx::Error> {
    let Some(run_id) = sqlx::query_scalar!(
        "insert into planning_runs (organisation_id, ran_on) values ($1, $2)
         on conflict (organisation_id, ran_on) do update set started_at = now()
         where planning_runs.finished_at is null
         returning id",
        organisation_id,
        today
    )
    .fetch_optional(db)
    .await?
    else {
        return Ok(None);
    };
    let attention = attention::of_organisation(db, organisation_id, today).await?;
    let mut summary = RunSummary::default();
    for due in attention.deliverables_due.iter().filter(|due| due.overdue) {
        summary.tasks += task_for_overdue(db, due).await?;
    }
    summary.ad_budgets = pacing::propose_lower_budgets(db, organisation_id, today).await?;
    if let Some(agent) = agent {
        let studio = sqlx::query_scalar!(
            "select name from organisations where id = $1",
            organisation_id
        )
        .fetch_one(db)
        .await?;
        let waiting = attention
            .unanswered
            .iter()
            .map(|contact| (contact.party_id, Some(contact.since)))
            .chain(
                attention
                    .not_contacted
                    .iter()
                    .map(|lead| (lead.party_id, None)),
            );
        for (party_id, answers_through) in waiting {
            if !needs_draft(db, run_id, organisation_id, party_id, answers_through).await? {
                continue;
            }
            let contact = Contact {
                organisation_id,
                party_id,
                studio: &studio,
                today,
            };
            let Some(outcome) = contact.draft(db, agent).await? else {
                continue;
            };
            match outcome {
                Outcome::Drafted(_) => summary.drafted += 1,
                Outcome::NoChannel => summary.without_channel += 1,
                Outcome::Failed(_) => summary.failed += 1,
            }
            let (stored, detail) = outcome.stored();
            sqlx::query!(
                "insert into planning_run_contacts (run_id, party_id, outcome, detail,
                                                    answers_through)
                 values ($1, $2, $3, $4, $5)",
                run_id,
                party_id,
                stored,
                detail,
                answers_through
            )
            .execute(db)
            .await?;
        }
    }
    sqlx::query!(
        "update planning_runs set finished_at = now() where id = $1",
        run_id
    )
    .execute(db)
    .await?;
    Ok(Some(summary))
}

/// Makes the task to follow up an overdue deliverable in its contract's
/// campaign, unless an earlier run made it, even one deleted since;
/// returns how many it made.
async fn task_for_overdue(
    db: &PgPool,
    due: &attention::DeliverableDue,
) -> Result<usize, sqlx::Error> {
    let title = format!(
        "Follow up with {} on the overdue deliverable: {}",
        due.party_name, due.description
    );
    let made = sqlx::query!(
        "with marked as (
             update deliverables set overdue_task_made_at = now()
             where id = $1 and overdue_task_made_at is null
             returning contract_id
         )
         insert into tasks (organisation_id, campaign_id, title, due_on)
         select c.organisation_id, g.campaign_id, $2, $3
         from marked
         join contracts c on c.id = marked.contract_id
         join campaign_groups g on g.id = c.group_id",
        due.deliverable_id,
        title,
        due.due_on
    )
    .execute(db)
    .await?;
    Ok(usize::try_from(made.rows_affected()).expect("one insert makes at most one task"))
}

/// Whether the run should have the agent draft to the contact: not when
/// this run already handled them, when a draft to them waits unsent, or
/// when an earlier run drafted a message answering their last message (a
/// first message, for a contact who has not written).
async fn needs_draft(
    db: &PgPool,
    run_id: Uuid,
    organisation_id: Uuid,
    party_id: Uuid,
    answers_through: Option<OffsetDateTime>,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"select not exists (
                   select 1 from planning_run_contacts
                   where run_id = $1 and party_id = $3
               )
               and not exists (
                   select 1 from mail_drafts
                   where organisation_id = $2 and party_id = $3 and status <> 'sent'
               )
               and not exists (
                   select 1 from whisper_drafts
                   where organisation_id = $2 and party_id = $3 and status <> 'sent'
               )
               and not exists (
                   select 1 from planning_run_contacts rc
                   join planning_runs r on r.id = rc.run_id
                   where r.organisation_id = $2 and rc.party_id = $3
                     and rc.outcome in ('mail', 'whisper')
                     and rc.answers_through is not distinct from $4
               ) as "needed!""#,
        run_id,
        organisation_id,
        party_id,
        answers_through
    )
    .fetch_one(db)
    .await
}

/// A contact the run drafts a message to.
struct Contact<'a> {
    organisation_id: Uuid,
    party_id: Uuid,
    studio: &'a str,
    today: Date,
}

impl Contact<'_> {
    /// Has the agent draft the next message and keeps it as a draft
    /// awaiting approval. `None` when the contact was deleted meanwhile.
    async fn draft(
        &self,
        db: &PgPool,
        agent: &dyn PlanningAgent,
    ) -> Result<Option<Outcome>, sqlx::Error> {
        let party = match contacts::get(db, self.organisation_id, self.party_id).await {
            Ok(party) => party,
            Err(ContactsError::NotFound) => return Ok(None),
            Err(ContactsError::Database(error)) => return Err(error),
            Err(other) => unreachable!("reading a contact fails only as not found: {other}"),
        };
        let Some(route) = self.route(db).await? else {
            return Ok(Some(Outcome::NoChannel));
        };
        let conversation = channels::of_party(db, self.organisation_id, self.party_id).await?;
        let kind = match route {
            Route::Mail { .. } => DraftKind::Mail,
            Route::Whisper { .. } => DraftKind::Whisper,
        };
        let request = DraftRequest {
            studio: self.studio,
            contact: &party,
            conversation: &conversation,
            kind,
            today: self.today,
        };
        let draft = match agent.draft(request).await {
            Ok(draft) => draft,
            Err(error) => return Ok(Some(Outcome::Failed(error.to_string()))),
        };
        Ok(Some(match self.keep(db, route, draft).await? {
            Ok(()) => Outcome::Drafted(kind),
            Err(detail) => Outcome::Failed(detail),
        }))
    }

    /// Mail when a mailbox is connected and the contact has an address,
    /// otherwise a whisper when a Twitch account is connected and the
    /// contact has a login.
    async fn route(&self, db: &PgPool) -> Result<Option<Route>, sqlx::Error> {
        let mailbox = mail::mailboxes(db, self.organisation_id)
            .await?
            .into_iter()
            .find(|mailbox| !mailbox.needs_reconnect);
        let address = contacts::email_addresses(db, self.organisation_id, self.party_id)
            .await?
            .into_iter()
            .next();
        if let (Some(mailbox), Some(to)) = (mailbox, address) {
            return Ok(Some(Route::Mail {
                mailbox_id: mailbox.id,
                to,
            }));
        }
        let account = twitch::accounts(db, self.organisation_id)
            .await?
            .into_iter()
            .find(|account| !account.needs_reconnect);
        let login = contacts::handles(db, self.organisation_id, self.party_id, Channel::Twitch)
            .await?
            .into_iter()
            .next();
        Ok(match (account, login) {
            (Some(account), Some(to)) => Some(Route::Whisper {
                account_id: account.id,
                to,
            }),
            _ => None,
        })
    }

    /// Keeps the agent's draft as a draft awaiting approval, or says why
    /// it cannot be one.
    async fn keep(
        &self,
        db: &PgPool,
        route: Route,
        draft: AgentDraft,
    ) -> Result<Result<(), String>, sqlx::Error> {
        let body = match Body::parse(&draft.body) {
            Ok(body) => body,
            Err(invalid) => return Ok(Err(invalid.to_string())),
        };
        match route {
            Route::Mail { mailbox_id, to } => {
                let subject = draft
                    .subject
                    .expect("the agent drafts a mail with a subject");
                let (to, subject) = match (Name::parse(&to), Name::parse(&subject)) {
                    (Ok(to), Ok(subject)) => (to, subject),
                    (Err(invalid), _) | (_, Err(invalid)) => return Ok(Err(invalid.to_string())),
                };
                let input = MailDraftInput {
                    mailbox_id,
                    to,
                    subject,
                    body,
                };
                match drafts::create(db, self.organisation_id, self.party_id, None, &input).await {
                    Ok(()) => Ok(Ok(())),
                    Err(DraftsError::Database(error)) => Err(error),
                    Err(other) => Ok(Err(other.to_string())),
                }
            }
            Route::Whisper { account_id, to } => {
                let to = match Name::parse(&to) {
                    Ok(to) => to,
                    Err(invalid) => return Ok(Err(invalid.to_string())),
                };
                let input = WhisperDraftInput {
                    account_id,
                    to,
                    body,
                };
                match whispers::create(db, self.organisation_id, self.party_id, None, &input).await
                {
                    Ok(()) => Ok(Ok(())),
                    Err(WhispersError::Database(error)) => Err(error),
                    Err(other) => Ok(Err(other.to_string())),
                }
            }
        }
    }
}

/// Runs every organisation's planning for the day now, and then every
/// `period` after the previous round ended, for as long as the server
/// runs. An organisation is planned once a day, by UTC date.
pub async fn keep_planning_daily(
    db: PgPool,
    agent: Option<Arc<dyn PlanningAgent>>,
    period: Duration,
) {
    loop {
        let today = OffsetDateTime::now_utc().date();
        match sqlx::query_scalar!("select id from organisations order by id")
            .fetch_all(&db)
            .await
        {
            Ok(organisations) => {
                for organisation_id in organisations {
                    match plan_organisation(&db, agent.as_deref(), organisation_id, today).await {
                        Ok(Some(summary)) => tracing::info!(
                            %organisation_id,
                            drafted = summary.drafted,
                            without_channel = summary.without_channel,
                            failed = summary.failed,
                            tasks = summary.tasks,
                            ad_budgets = summary.ad_budgets,
                            "planning run done"
                        ),
                        Ok(None) => {}
                        Err(error) => {
                            tracing::error!(%organisation_id, %error, "planning run failed");
                        }
                    }
                }
            }
            Err(error) => tracing::error!(%error, "planning could not list the organisations"),
        }
        tokio::time::sleep(period).await;
    }
}
