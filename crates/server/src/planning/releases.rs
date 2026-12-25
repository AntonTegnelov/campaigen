//! Releases: which finished video of a campaign is published on which
//! platform, on which day and at what time. A member publishes it and notes
//! where.

use serde::{Deserialize, Serialize};
use sqlx::error::ErrorKind;
use sqlx::{PgConnection, PgPool};
use time::{Date, OffsetDateTime, Time};
use ts_rs::TS;
use url::Url;
use uuid::Uuid;

use super::tasks::Due;
use super::{PlanningError, missing_reference_or_database};
use super::{campaigns, schedule};
use crate::db::violates;
use crate::text::{Name, Note};

time::serde::format_description!(pub(super) clock, Time, "[hour]:[minute]");

/// Where a video is published. Each takes upright videos; `YouTube` shows
/// one as a Short by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Platform {
    Youtube,
    Tiktok,
    Instagram,
    X,
}

impl Platform {
    const ALL: [Self; 4] = [Self::Youtube, Self::Tiktok, Self::Instagram, Self::X];

    /// The value stored in the database, matching the serialized name.
    fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Tiktok => "tiktok",
            Self::Instagram => "instagram",
            Self::X => "x",
        }
    }

    fn stored(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|platform| platform.as_str() == raw)
            .expect("the platform check constraint keeps stored values in the list")
    }
}

/// A finished video a member accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AcceptedVideo {
    pub id: Uuid,
    pub title: String,
    /// Whether it is wide in place of upright.
    pub wide: bool,
    /// The footage or the story it is made from. Videos that share it look
    /// alike.
    pub made_from: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Release {
    pub id: Uuid,
    pub campaign_id: Uuid,
    /// Null once the video was deleted.
    pub video: Option<AcceptedVideo>,
    pub platform: Platform,
    pub title: String,
    pub text: String,
    pub due: Due,
    /// The date it is due on, when it is known.
    #[ts(type = "string | null")]
    pub due_on: Option<Date>,
    /// On the clock where the members are, such as `18:30`.
    #[serde(with = "clock::option")]
    #[ts(type = "string | null")]
    pub at: Option<Time>,
    /// Whether the timeline keeps it where it is.
    pub pinned: bool,
    /// Where it was published, once it was.
    pub link: Option<String>,
    /// Whether it is one of those the campaign counts on most.
    pub strong: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ReleaseInput {
    pub video_id: Uuid,
    pub platform: Platform,
    #[ts(as = "String")]
    pub title: Name,
    #[ts(as = "String")]
    pub text: Note,
    pub due: Due,
    #[serde(with = "clock::option")]
    #[ts(type = "string | null")]
    pub at: Option<Time>,
    pub strong: bool,
}

/// Where a release was published; null when it was not after all.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct Publication {
    pub link: Option<String>,
}

/// The releases of a campaign and the videos it can release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ReleaseBoard {
    /// By when they are due, those without a day last.
    pub releases: Vec<Release>,
    /// The accepted videos of the campaign's brand, latest first.
    pub videos: Vec<AcceptedVideo>,
    /// Whether the campaign got another first day since its schedule was
    /// made, which puts releases on days their platform is quiet on.
    pub is_outdated: bool,
}

pub async fn board(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    today: Date,
) -> Result<ReleaseBoard, PlanningError> {
    let campaign = campaigns::get(db, organisation_id, campaign_id).await?;
    let videos = sqlx::query_as!(
        AcceptedVideo,
        r#"select id as "id!", title as "title!", wide as "wide!", made_from as "made_from!"
           from accepted_videos
           where organisation_id = $1 and brand_id = $2
           order by accepted_at desc, id"#,
        organisation_id,
        campaign.brand_id
    )
    .fetch_all(db)
    .await?;
    Ok(ReleaseBoard {
        releases: list(db, organisation_id, &[campaign_id]).await?,
        videos,
        is_outdated: schedule::outdated(db, organisation_id, today)
            .await?
            .iter()
            .any(|outdated| outdated.campaign_id == campaign_id),
    })
}

/// The releases of some campaigns, by when they are due, those without a day
/// last.
pub(super) async fn list(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_ids: &[Uuid],
) -> Result<Vec<Release>, sqlx::Error> {
    let mut releases: Vec<(Release, OffsetDateTime)> = sqlx::query!(
        r#"select r.id, r.campaign_id, r.platform, r.title, r.text, r.due_on, r.due_day,
                  r.at as "at: Time", r.pinned, r.link, r.created_at, c.starts_on,
                  v.id as "video_id?", v.title as "video_title?", v.wide as "wide?",
                  v.made_from as "made_from?", r.strong
           from releases r
           join campaigns c on c.id = r.campaign_id
           left join accepted_videos v on v.id = r.video_id
           where r.organisation_id = $1 and r.campaign_id = any($2)"#,
        organisation_id,
        campaign_ids
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|row| {
        let due = Due::stored(row.due_on, row.due_day);
        let video = row
            .video_id
            .zip(row.video_title)
            .zip(row.wide.zip(row.made_from));
        let release = Release {
            id: row.id,
            campaign_id: row.campaign_id,
            video: video.map(|((id, title), (wide, made_from))| AcceptedVideo {
                id,
                title,
                wide,
                made_from,
            }),
            platform: Platform::stored(&row.platform),
            title: row.title,
            text: row.text,
            due,
            due_on: due.falls_on(row.starts_on),
            at: row.at,
            pinned: row.pinned,
            link: row.link,
            strong: row.strong,
        };
        (release, row.created_at)
    })
    .collect();
    releases.sort_by_key(|(release, created_at)| {
        // The day of a campaign counts where its date is not known.
        let (_, day) = release.due.columns();
        let day = day.filter(|_| release.due_on.is_none());
        let is_unscheduled = matches!(release.due, Due::Unscheduled);
        (is_unscheduled, release.due_on, day, release.at, *created_at)
    });
    Ok(releases.into_iter().map(|(release, _)| release).collect())
}

/// A release a member is to publish today, or should have before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ReleaseDue {
    pub release_id: Uuid,
    pub campaign_id: Uuid,
    pub campaign_name: String,
    pub platform: Platform,
    pub title: String,
    #[ts(type = "string")]
    pub due_on: Date,
    #[serde(with = "clock::option")]
    #[ts(type = "string | null")]
    pub at: Option<Time>,
    pub overdue: bool,
}

/// The releases that are not published and due on `today` or before,
/// earliest first.
pub async fn due(
    db: &PgPool,
    organisation_id: Uuid,
    today: Date,
) -> Result<Vec<ReleaseDue>, sqlx::Error> {
    let due = sqlx::query!(
        r#"select r.id, r.campaign_id, c.name, r.platform, r.title, r.at as "at: Time",
                  coalesce(r.due_on, c.starts_on + (r.due_day - 1)) as "due_on!"
           from releases r join campaigns c on c.id = r.campaign_id
           where r.organisation_id = $1 and r.link is null
             and coalesce(r.due_on, c.starts_on + (r.due_day - 1)) <= $2
           order by 7, r.at, r.id"#,
        organisation_id,
        today
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|row| ReleaseDue {
        release_id: row.id,
        campaign_id: row.campaign_id,
        campaign_name: row.name,
        platform: Platform::stored(&row.platform),
        title: row.title,
        due_on: row.due_on,
        at: row.at,
        overdue: row.due_on < today,
    })
    .collect();
    Ok(due)
}

pub async fn create(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    input: &ReleaseInput,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
    check_video(&mut tx, organisation_id, campaign_id, input.video_id).await?;
    let (due_on, due_day) = input.due.columns();
    sqlx::query!(
        "insert into releases
             (organisation_id, campaign_id, video_id, platform, title, text, due_on, due_day, at,
              strong)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        organisation_id,
        campaign_id,
        input.video_id,
        input.platform.as_str(),
        input.title.as_str(),
        input.text.as_str(),
        due_on,
        due_day,
        input.at as Option<Time>,
        input.strong
    )
    .execute(&mut *tx)
    .await
    .map_err(released_twice_or_reference)?;
    tx.commit().await?;
    Ok(())
}

/// Changes a release that is not published yet; returns its campaign.
pub async fn update(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    input: &ReleaseInput,
) -> Result<Uuid, PlanningError> {
    let mut tx = db.begin().await?;
    let release = sqlx::query!(
        "select campaign_id, link from releases
         where organisation_id = $1 and id = $2 for update",
        organisation_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    if release.link.is_some() {
        return Err(PlanningError::Published);
    }
    check_video(
        &mut tx,
        organisation_id,
        release.campaign_id,
        input.video_id,
    )
    .await?;
    let (due_on, due_day) = input.due.columns();
    sqlx::query!(
        "update releases
         set video_id = $2, platform = $3, title = $4, text = $5, due_on = $6, due_day = $7,
             at = $8, strong = $9
         where id = $1",
        id,
        input.video_id,
        input.platform.as_str(),
        input.title.as_str(),
        input.text.as_str(),
        due_on,
        due_day,
        input.at as Option<Time>,
        input.strong
    )
    .execute(&mut *tx)
    .await
    .map_err(released_twice_or_reference)?;
    tx.commit().await?;
    Ok(release.campaign_id)
}

/// Checks that a video is an accepted one of the campaign's brand, and keeps
/// its acceptance from being taken back until the transaction ends.
async fn check_video(
    tx: &mut PgConnection,
    organisation_id: Uuid,
    campaign_id: Uuid,
    video_id: Uuid,
) -> Result<(), PlanningError> {
    sqlx::query_scalar!(
        "select id from short_renders where organisation_id = $1 and id = $2 for share",
        organisation_id,
        video_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let is_accepted = sqlx::query_scalar!(
        r#"select exists (select 1 from accepted_videos v
                          where v.id = $3 and v.brand_id = c.brand_id) as "is_accepted!"
           from campaigns c where c.organisation_id = $1 and c.id = $2"#,
        organisation_id,
        campaign_id,
        video_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    if is_accepted {
        Ok(())
    } else {
        Err(PlanningError::NotAccepted)
    }
}

fn released_twice_or_reference(error: sqlx::Error) -> PlanningError {
    if violates(&error, &ErrorKind::UniqueViolation) {
        PlanningError::ReleasedTwice
    } else {
        missing_reference_or_database(error)
    }
}

/// Notes where a release was published, or that it was not; returns its
/// campaign. One without a known date was due on the day it is published, so
/// that a date its campaign gets later does not move it.
pub async fn publish(
    db: &PgPool,
    organisation_id: Uuid,
    id: Uuid,
    publication: &Publication,
) -> Result<Uuid, PlanningError> {
    let link = publication.link.as_deref().map(parse_link).transpose()?;
    let mut tx = db.begin().await?;
    if link.is_some() {
        sqlx::query!(
            "update releases r set due_on = current_date, due_day = null
             from campaigns c
             where r.organisation_id = $1 and r.id = $2 and c.id = r.campaign_id
               and r.due_on is null and (r.due_day is null or c.starts_on is null)",
            organisation_id,
            id
        )
        .execute(&mut *tx)
        .await?;
    }
    let campaign_id = sqlx::query_scalar!(
        "update releases
         set link = $3,
             published_at = case when $3::text is null then null
                                 else coalesce(published_at, now()) end
         where organisation_id = $1 and id = $2
         returning campaign_id",
        organisation_id,
        id,
        link.as_ref().map(Url::as_str)
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlanningError::NotFound)?;
    tx.commit().await?;
    Ok(campaign_id)
}

/// A link to a page: anything else would run or open something when a member
/// follows it.
fn parse_link(raw: &str) -> Result<Url, PlanningError> {
    Url::parse(raw.trim())
        .ok()
        .filter(|link| matches!(link.scheme(), "https" | "http"))
        .ok_or(PlanningError::InvalidLink)
}

/// Returns the campaign it was of.
pub async fn delete(db: &PgPool, organisation_id: Uuid, id: Uuid) -> Result<Uuid, PlanningError> {
    sqlx::query_scalar!(
        "delete from releases where organisation_id = $1 and id = $2 returning campaign_id",
        organisation_id,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(PlanningError::NotFound)
}
