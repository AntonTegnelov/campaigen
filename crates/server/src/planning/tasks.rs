//! Tasks: the work to do for a brand or a campaign, each optionally due on
//! a date or a campaign day and assigned to a member.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use ts_rs::TS;
use uuid::Uuid;

use super::days::{Days, PlanDate, days_column, stored_days};
use super::{PlanningError, missing_reference_or_database};
use crate::accounts::{self, Member};
use crate::text::{Name, Note};

/// What a task belongs to: a brand, or a campaign and optionally one of its
/// phases and groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Attachment {
    Brand {
        brand_id: Uuid,
    },
    Campaign {
        campaign_id: Uuid,
        phase_id: Option<Uuid>,
        group_id: Option<Uuid>,
    },
}

/// When a task is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Due {
    Unscheduled,
    Date {
        #[ts(as = "String")]
        on: PlanDate,
    },
    /// A day of the task's campaign, day 1 being its first day. It falls on
    /// a date once the campaign has one.
    CampaignDay {
        day: Days,
    },
}

impl Due {
    /// The due date and due day columns, one of them set at most.
    pub(crate) fn columns(self) -> (Option<Date>, Option<i32>) {
        match self {
            Self::Unscheduled => (None, None),
            Self::Date { on } => (Some(on.date()), None),
            Self::CampaignDay { day } => (None, Some(days_column(day))),
        }
    }

    pub(crate) fn stored(due_on: Option<Date>, due_day: Option<i32>) -> Self {
        match (due_on, due_day) {
            (None, None) => Self::Unscheduled,
            (Some(on), None) => Self::Date {
                on: PlanDate::stored(on),
            },
            (None, Some(day)) => Self::CampaignDay {
                day: stored_days(day),
            },
            (Some(_), Some(_)) => unreachable!("a check constraint keeps one due column at most"),
        }
    }

    /// The date it falls on, which for a campaign day is known once the
    /// campaign has a start date.
    pub(crate) fn falls_on(self, campaign_starts_on: Option<Date>) -> Option<Date> {
        match self {
            Self::Unscheduled => None,
            Self::Date { on } => Some(on.date()),
            Self::CampaignDay { day } => {
                campaign_starts_on.map(|starts_on| PlanDate::stored(starts_on).day(day))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Task {
    pub id: Uuid,
    pub title: String,
    pub notes: String,
    pub attachment: Attachment,
    /// The brand the task is for, directly or through its campaign.
    pub brand_name: String,
    pub campaign_name: Option<String>,
    pub phase_name: Option<String>,
    pub group_name: Option<String>,
    pub due: Due,
    /// The date the task is due on, when it is known.
    #[ts(type = "string | null")]
    pub due_on: Option<Date>,
    pub assignee: Option<Member>,
    pub done: bool,
    /// Whether the timeline keeps it where it is.
    pub pinned: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct TaskInput {
    pub attachment: Attachment,
    #[ts(as = "String")]
    pub title: Name,
    #[ts(as = "String")]
    pub notes: Note,
    pub due: Due,
    pub assignee_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct TaskDone {
    pub done: bool,
}

/// The organisation's tasks, with the members they can be assigned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct TaskBoard {
    /// Open tasks first, each part ordered by due date with undated tasks
    /// last, then by when they were added.
    pub tasks: Vec<Task>,
    pub members: Vec<Member>,
}

struct TaskRow {
    id: Uuid,
    title: String,
    notes: String,
    brand_id: Option<Uuid>,
    campaign_id: Option<Uuid>,
    phase_id: Option<Uuid>,
    group_id: Option<Uuid>,
    brand_name: String,
    campaign_name: Option<String>,
    campaign_starts_on: Option<Date>,
    phase_name: Option<String>,
    group_name: Option<String>,
    due_on: Option<Date>,
    due_day: Option<i32>,
    assignee_id: Option<Uuid>,
    assignee_email: Option<String>,
    done: bool,
    pinned: bool,
    created_at: OffsetDateTime,
}

impl TaskRow {
    fn into_task(self) -> (Task, OffsetDateTime) {
        let attachment = match (self.brand_id, self.campaign_id) {
            (Some(brand_id), None) => Attachment::Brand { brand_id },
            (None, Some(campaign_id)) => Attachment::Campaign {
                campaign_id,
                phase_id: self.phase_id,
                group_id: self.group_id,
            },
            _ => unreachable!("a check constraint keeps exactly one of brand and campaign set"),
        };
        let due = Due::stored(self.due_on, self.due_day);
        let due_on = due.falls_on(self.campaign_starts_on);
        let assignee = self
            .assignee_id
            .zip(self.assignee_email)
            .map(|(user_id, email)| Member { user_id, email });
        let task = Task {
            id: self.id,
            title: self.title,
            notes: self.notes,
            attachment,
            brand_name: self.brand_name,
            campaign_name: self.campaign_name,
            phase_name: self.phase_name,
            group_name: self.group_name,
            due,
            due_on,
            assignee,
            done: self.done,
            pinned: self.pinned,
        };
        (task, self.created_at)
    }
}

pub async fn board(db: &PgPool, organisation_id: Uuid) -> Result<TaskBoard, sqlx::Error> {
    Ok(TaskBoard {
        tasks: list(db, organisation_id).await?,
        members: accounts::members(db, organisation_id).await?,
    })
}

pub(super) async fn list(db: &PgPool, organisation_id: Uuid) -> Result<Vec<Task>, sqlx::Error> {
    let rows = sqlx::query_as!(
        TaskRow,
        r#"select t.id, t.title, t.notes, t.brand_id, t.campaign_id, t.phase_id, t.group_id,
                  b.name as brand_name, c.name as "campaign_name?",
                  c.starts_on as "campaign_starts_on?", p.name as "phase_name?",
                  g.name as "group_name?", t.due_on, t.due_day, t.assignee_id,
                  u.email as "assignee_email?", t.done_at is not null as "done!", t.pinned, t.created_at
           from tasks t
           left join campaigns c on c.id = t.campaign_id
           join brands b on b.id = coalesce(t.brand_id, c.brand_id)
           left join phases p on p.id = t.phase_id
           left join campaign_groups g on g.id = t.group_id
           left join users u on u.id = t.assignee_id
           where t.organisation_id = $1"#,
        organisation_id
    )
    .fetch_all(db)
    .await?;
    Ok(in_board_order(
        rows.into_iter().map(TaskRow::into_task).collect(),
    ))
}

fn in_board_order(mut tasks: Vec<(Task, OffsetDateTime)>) -> Vec<Task> {
    tasks.sort_by_key(|(task, created_at)| {
        (task.done, task.due_on.is_none(), task.due_on, *created_at)
    });
    tasks.into_iter().map(|(task, _)| task).collect()
}

/// The columns a task input is stored in, after checking the input.
struct TaskColumns {
    brand_id: Option<Uuid>,
    campaign_id: Option<Uuid>,
    phase_id: Option<Uuid>,
    group_id: Option<Uuid>,
    due_on: Option<Date>,
    due_day: Option<i32>,
}

fn columns(input: &TaskInput) -> Result<TaskColumns, PlanningError> {
    let (brand_id, campaign_id, phase_id, group_id) = match input.attachment {
        Attachment::Brand { brand_id } => (Some(brand_id), None, None, None),
        Attachment::Campaign {
            campaign_id,
            phase_id,
            group_id,
        } => (None, Some(campaign_id), phase_id, group_id),
    };
    if matches!(input.due, Due::CampaignDay { .. }) && campaign_id.is_none() {
        return Err(PlanningError::CampaignDayWithoutCampaign);
    }
    let (due_on, due_day) = input.due.columns();
    Ok(TaskColumns {
        brand_id,
        campaign_id,
        phase_id,
        group_id,
        due_on,
        due_day,
    })
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    input: &TaskInput,
) -> Result<(), PlanningError> {
    let columns = columns(input)?;
    sqlx::query!(
        "insert into tasks
             (organisation_id, brand_id, campaign_id, phase_id, group_id, title, notes,
              due_on, due_day, assignee_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        organisation_id,
        columns.brand_id,
        columns.campaign_id,
        columns.phase_id,
        columns.group_id,
        input.title.as_str(),
        input.notes.as_str(),
        columns.due_on,
        columns.due_day,
        input.assignee_id
    )
    .execute(db)
    .await
    .map_err(missing_reference_or_database)?;
    Ok(())
}

pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &TaskInput,
) -> Result<(), PlanningError> {
    let columns = columns(input)?;
    let updated = sqlx::query!(
        "update tasks
         set brand_id = $3, campaign_id = $4, phase_id = $5, group_id = $6, title = $7,
             notes = $8, due_on = $9, due_day = $10, assignee_id = $11
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        columns.brand_id,
        columns.campaign_id,
        columns.phase_id,
        columns.group_id,
        input.title.as_str(),
        input.notes.as_str(),
        columns.due_on,
        columns.due_day,
        input.assignee_id
    )
    .execute(db)
    .await
    .map_err(missing_reference_or_database)?;
    if updated.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    Ok(())
}

/// Marks a task done or open again. Marking a done task done keeps the
/// time it was first done.
pub async fn set_done(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    done: bool,
) -> Result<(), PlanningError> {
    let updated = sqlx::query!(
        "update tasks
         set done_at = case when $3 then coalesce(done_at, now()) end
         where organisation_id = $1 and id = $2",
        organisation_id,
        id,
        done
    )
    .execute(db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    Ok(())
}

pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<(), PlanningError> {
    let deleted = sqlx::query!(
        "delete from tasks where organisation_id = $1 and id = $2",
        organisation_id,
        id
    )
    .execute(db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    Ok(())
}
