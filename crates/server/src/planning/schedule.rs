//! The schedule Campaigen proposes for a campaign's releases: on which day
//! and at what time each is published. The rules are fixed, so the same
//! releases always get the same schedule; `docs/decisions.md` says where
//! they come from. Nothing moves until a member takes the proposal.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::macros::time;
use time::{Date, Duration, Time, Weekday};
use ts_rs::TS;
use uuid::Uuid;

use super::campaigns;
use super::days::{Days, PlanDate, days_column};
use super::releases::{self, Platform, Release, clock};
use super::tasks::Due;
use super::{PlanningError, campaign_day};

/// How many releases one platform gets on a day at most: as many as it has
/// [`times`].
const A_DAY: usize = 3;

/// How many days further away a day the platform is quiet on counts.
const QUIET_DAYS: u16 = 2;

/// When a platform's releases of a day are published, the best time first.
fn times(platform: Platform) -> [Time; A_DAY] {
    match platform {
        Platform::Youtube => [time!(16:00), time!(19:00), time!(12:00)],
        Platform::Tiktok => [time!(17:00), time!(20:00), time!(12:00)],
        Platform::Instagram => [time!(18:00), time!(12:00), time!(9:00)],
        Platform::X => [time!(14:00), time!(17:00), time!(12:00)],
    }
}

/// Whether fewer people are on the platform that day.
fn is_quiet(platform: Platform, day: Weekday) -> bool {
    matches!(platform, Platform::Instagram | Platform::X)
        && matches!(day, Weekday::Saturday | Weekday::Sunday)
}

/// A release that would get another day or time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ProposedPlacement {
    /// The release as it is now.
    pub release: Release,
    pub day: Days,
    /// The date that day falls on, when it is known.
    #[ts(type = "string | null")]
    pub on: Option<Date>,
    #[serde(with = "clock")]
    #[ts(type = "string")]
    pub at: Time,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ScheduleProposal {
    /// What changes, by day and time. Empty when every release is where it
    /// would be placed.
    pub changes: Vec<ProposedPlacement>,
    /// The releases without room in the campaign. They stay as they are.
    pub without_room: Vec<Release>,
}

/// The parts of a proposal a member takes.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct TakenSchedule {
    pub placements: Vec<Placement>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct Placement {
    pub release_id: Uuid,
    pub day: Days,
    #[serde(with = "clock")]
    #[ts(type = "string")]
    pub at: Time,
}

/// Proposes a schedule for the releases of a campaign that are neither
/// pinned nor published, on its days after `today`. What is due today stays.
pub async fn propose(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    today: Date,
) -> Result<ScheduleProposal, PlanningError> {
    let campaign = campaigns::get(db, organisation_id, campaign_id).await?;
    let starts_on = campaign.timing.starts_on();
    let last = campaign
        .timing
        .duration_days()
        .ok_or(PlanningError::WithoutLength)?;
    let first = match starts_on {
        Some(starts_on) if starts_on.date() <= today => PlanDate::new(today + Duration::DAY)
            .ok()
            .and_then(|tomorrow| campaign_day(starts_on.date(), tomorrow).ok())
            .ok_or(PlanningError::CampaignOver)?,
        _ => Days::MIN,
    };
    if first > last {
        return Err(PlanningError::CampaignOver);
    }
    let mut of_platform: BTreeMap<Platform, Vec<Release>> = BTreeMap::new();
    for release in releases::list(db, organisation_id, &[campaign_id]).await? {
        of_platform
            .entry(release.platform)
            .or_default()
            .push(release);
    }
    let mut proposal = ScheduleProposal {
        changes: Vec::new(),
        without_room: Vec::new(),
    };
    for (platform, releases) in of_platform {
        let window = Window {
            platform,
            starts_on,
            first,
            last,
        };
        let (movable, others): (Vec<Release>, Vec<Release>) =
            releases.into_iter().partition(|release| {
                !release.pinned && release.link.is_none() && release.due_on != Some(today)
            });
        let movable: Vec<Release> = movable
            .into_iter()
            .filter(|release| release.video.is_some())
            .collect();
        let fixed = others
            .iter()
            .filter_map(|release| {
                Some(Fixed {
                    day: day_of(release, starts_on)?,
                    at: release.at,
                    made_from: made_from(release),
                    strong: release.strong,
                })
            })
            .filter(|fixed| fixed.day <= last)
            .collect();
        let placed = place(&window, fixed, &movable);
        let without_room = movable
            .iter()
            .enumerate()
            .filter(|(index, _)| placed.iter().all(|(placed, _, _)| placed != index))
            .map(|(_, release)| release.clone());
        proposal.without_room.extend(without_room);
        for (index, day, at) in placed {
            let release = &movable[index];
            if day_of(release, starts_on) != Some(day) || release.at != Some(at) {
                proposal.changes.push(ProposedPlacement {
                    release: release.clone(),
                    day,
                    on: starts_on.map(|starts_on| starts_on.day(day)),
                    at,
                });
            }
        }
    }
    proposal
        .changes
        .sort_by_key(|change| (change.day, change.at));
    Ok(proposal)
}

/// The day of the campaign a release is due on.
fn day_of(release: &Release, starts_on: Option<PlanDate>) -> Option<Days> {
    match release.due {
        Due::Unscheduled => None,
        Due::CampaignDay { day } => Some(day),
        Due::Date { on } => campaign_day(starts_on?.date(), on).ok(),
    }
}

/// The days of a campaign a platform's releases are placed on.
struct Window {
    platform: Platform,
    starts_on: Option<PlanDate>,
    first: Days,
    last: Days,
}

impl Window {
    fn len(&self) -> usize {
        usize::from(self.last.get() - self.first.get()) + 1
    }

    fn day(&self, index: usize) -> Days {
        u16::try_from(index)
            .ok()
            .and_then(|index| self.first.checked_add(index))
            .expect("the index is of a day in the window")
    }

    fn is_quiet(&self, day: Days) -> bool {
        self.starts_on
            .is_some_and(|starts_on| is_quiet(self.platform, starts_on.day(day).weekday()))
    }
}

/// A release that stays where it is, in the window or before it.
struct Fixed {
    day: Days,
    at: Option<Time>,
    made_from: Option<Uuid>,
    strong: bool,
}

/// Places one platform's releases around those that stay: which of them, on
/// which day and at what time. Those without room are left out, the strong
/// ones last.
fn place(window: &Window, mut fixed: Vec<Fixed>, movable: &[Release]) -> Vec<(usize, Days, Time)> {
    fixed.sort_by_key(|fixed| (fixed.day, fixed.at));
    let days = free_days(window, &fixed, movable.len());
    let for_strong = strong_positions(&days, &fixed, movable);
    let mut left: Vec<usize> = (0..movable.len()).collect();
    let mut order: Vec<usize> = Vec::new();
    for (position, &day) in days.iter().enumerate() {
        let is_strong = for_strong.contains(&position);
        // What is published right before it and, if it stays, right after.
        let placed_before = order
            .last()
            .map(|&index| (days[position - 1], made_from(&movable[index])));
        let before = fixed
            .iter()
            .rev()
            .find(|fixed| fixed.day <= day)
            .map(|fixed| (fixed.day, fixed.made_from))
            .into_iter()
            .chain(placed_before)
            .max_by_key(|(on, _)| *on)
            .and_then(|(_, made_from)| made_from);
        let after = fixed
            .iter()
            .find(|fixed| fixed.day > day)
            .filter(|fixed| days.get(position + 1).is_none_or(|&next| fixed.day <= next))
            .and_then(|fixed| fixed.made_from);
        let next = left
            .iter()
            .copied()
            .filter(|&index| movable[index].strong == is_strong)
            .min_by_key(|&index| {
                let source = made_from(&movable[index]);
                let as_many = left
                    .iter()
                    .filter(|&&other| made_from(&movable[other]) == source)
                    .count();
                ([before, after].contains(&source), Reverse(as_many), index)
            })
            .expect("there are as many strong releases as days for them, and enough others");
        left.retain(|&index| index != next);
        order.push(next);
    }
    let at = times_on(window.platform, &days, &fixed);
    order
        .into_iter()
        .zip(days)
        .zip(at)
        .map(|((index, day), at)| (index, day, at))
        .collect()
}

/// Which of the free days get a strong release: the first and the last,
/// unless a strong one that stays is before or after them, and the others
/// evenly between.
fn strong_positions(days: &[Days], fixed: &[Fixed], movable: &[Release]) -> Vec<usize> {
    let stays = |is_there: &dyn Fn(Days) -> bool| {
        usize::from(
            fixed
                .iter()
                .any(|fixed| fixed.strong && is_there(fixed.day)),
        )
    };
    let opened = stays(&|day| days.first().is_some_and(|&first| day <= first));
    let closed = stays(&|day| days.last().is_some_and(|&last| day > last));
    let strong = movable.iter().filter(|release| release.strong).count();
    let strong = strong.min(days.len());
    spread(opened + strong + closed, opened + days.len() + closed)
        .into_iter()
        .skip(opened)
        .take(strong)
        .map(|position| position - opened)
        .collect()
}

/// The times for releases on these days, which are in order: the best times
/// of each day that are not taken, the earliest first.
fn times_on(platform: Platform, days: &[Days], fixed: &[Fixed]) -> Vec<Time> {
    days.chunk_by(|day, next| day == next)
        .flat_map(|of_day| {
            let mut at: Vec<Time> = times(platform)
                .into_iter()
                .filter(|&at| {
                    fixed
                        .iter()
                        .all(|fixed| fixed.day != of_day[0] || fixed.at != Some(at))
                })
                .take(of_day.len())
                .collect();
            at.sort_unstable();
            at
        })
        .collect()
}

fn made_from(release: &Release) -> Option<Uuid> {
    release.video.as_ref().map(|video| video.made_from)
}

/// The days for `wanted` more releases, in order: spread evenly together
/// with the fixed ones, one a day while there are days, and the first days
/// get the second ones.
fn free_days(window: &Window, fixed: &[Fixed], wanted: usize) -> Vec<Days> {
    let length = window.len();
    let taken: Vec<usize> = fixed
        .iter()
        .filter(|fixed| fixed.day >= window.first)
        .map(|fixed| usize::from(fixed.day.get() - window.first.get()))
        .collect();
    let mut load = vec![0_usize; length];
    for &day in &taken {
        load[day] += 1;
    }
    let room: usize = load
        .iter()
        .map(|&on_day| A_DAY.saturating_sub(on_day))
        .sum();
    let wanted = wanted.min(room);
    let total = wanted + taken.len();
    let mut ideal: Vec<usize> = if total <= length {
        spread(total, length)
    } else {
        (0..total).map(|index| index % length).collect()
    };
    // A fixed release stands for the ideal day it is nearest to.
    for &day in &taken {
        let nearest = (0..ideal.len())
            .min_by_key(|&index| ideal[index].abs_diff(day))
            .expect("there is an ideal day for each fixed release");
        ideal.remove(nearest);
    }
    let mut days: Vec<Days> = ideal
        .into_iter()
        .map(|ideal| {
            let index = (0..length)
                .min_by_key(|&index| {
                    let quiet = if window.is_quiet(window.day(index)) {
                        usize::from(QUIET_DAYS)
                    } else {
                        0
                    };
                    (load[index], index.abs_diff(ideal) + quiet)
                })
                .expect("a campaign has a day");
            load[index] += 1;
            window.day(index)
        })
        .collect();
    days.sort_unstable();
    days
}

/// `count` of `length` places, as evenly apart as they can be, from the
/// first to the last. One alone is first.
fn spread(count: usize, length: usize) -> Vec<usize> {
    let gaps = count.saturating_sub(1).max(1);
    (0..count)
        .map(|index| (index * (length - 1) + gaps / 2) / gaps)
        .collect()
}

/// A campaign that got another first day since its schedule was made, which
/// puts releases on days their platform is quiet on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct OutdatedSchedule {
    pub campaign_id: Uuid,
    pub campaign_name: String,
}

/// The campaigns of an organisation with an outdated schedule, by their
/// first day: another schedule would take a release off a quiet day.
pub async fn outdated(
    db: &PgPool,
    organisation_id: Uuid,
    today: Date,
) -> Result<Vec<OutdatedSchedule>, sqlx::Error> {
    let campaigns = sqlx::query_as!(
        OutdatedSchedule,
        "select id as campaign_id, name as campaign_name from campaigns
         where organisation_id = $1 and scheduled_at is not null and starts_on is not null
           and starts_on is distinct from scheduled_start
         order by starts_on, id",
        organisation_id
    )
    .fetch_all(db)
    .await?;
    let mut outdated = Vec::new();
    for campaign in campaigns {
        match propose(db, organisation_id, campaign.campaign_id, today).await {
            Ok(proposal) => {
                if proposal.changes.iter().any(leaves_quiet_day) {
                    outdated.push(campaign);
                }
            }
            Err(PlanningError::Database(error)) => return Err(error),
            // Nothing can be proposed: it is over, has no length, or was
            // deleted meanwhile.
            Err(_) => {}
        }
    }
    Ok(outdated)
}

fn leaves_quiet_day(change: &ProposedPlacement) -> bool {
    let is_quiet_on =
        |on: Option<Date>| on.is_some_and(|on| is_quiet(change.release.platform, on.weekday()));
    is_quiet_on(change.release.due_on) && !is_quiet_on(change.on)
}

/// Places releases as a member took them from a proposal: all of them, or
/// none when one was pinned, published or taken out meanwhile. Taking none
/// keeps the schedule as it is.
pub async fn take(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    taken: &TakenSchedule,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
    let scheduled = sqlx::query!(
        "update campaigns set scheduled_at = now(), scheduled_start = starts_on
         where organisation_id = $1 and id = $2",
        organisation_id,
        campaign_id
    )
    .execute(&mut *tx)
    .await?;
    if scheduled.rows_affected() == 0 {
        return Err(PlanningError::NotFound);
    }
    for placement in &taken.placements {
        let placed = sqlx::query!(
            "update releases set due_on = null, due_day = $4, at = $5
             where organisation_id = $1 and campaign_id = $2 and id = $3
               and not pinned and link is null",
            organisation_id,
            campaign_id,
            placement.release_id,
            days_column(placement.day),
            placement.at as Time
        )
        .execute(&mut *tx)
        .await?;
        if placed.rows_affected() == 0 {
            return Err(PlanningError::ChangedMeanwhile);
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::planning::releases::AcceptedVideo;

    fn days(day: u16) -> Days {
        Days::new(day).unwrap()
    }

    /// Two weeks from a Monday.
    fn window(platform: Platform, length: u16) -> Window {
        Window {
            platform,
            starts_on: Some(PlanDate::new(date!(2027 - 03 - 01)).unwrap()),
            first: Days::MIN,
            last: days(length),
        }
    }

    fn release(source: u128, strong: bool) -> Release {
        Release {
            id: Uuid::new_v4(),
            campaign_id: Uuid::nil(),
            video: Some(AcceptedVideo {
                id: Uuid::new_v4(),
                title: String::new(),
                wide: false,
                made_from: Uuid::from_u128(source),
            }),
            platform: Platform::Youtube,
            title: String::new(),
            text: String::new(),
            due: Due::Unscheduled,
            due_on: None,
            at: None,
            pinned: false,
            link: None,
            strong,
        }
    }

    fn fixed(day: u16, source: u128) -> Fixed {
        Fixed {
            day: days(day),
            at: Some(time!(16:00)),
            made_from: Some(Uuid::from_u128(source)),
            strong: false,
        }
    }

    fn placed_days(placed: &[(usize, Days, Time)]) -> Vec<u16> {
        placed.iter().map(|(_, day, _)| day.get()).collect()
    }

    #[test]
    fn releases_are_spread_from_the_first_to_the_last_day() {
        let releases: Vec<Release> = (0..4).map(|source| release(source, false)).collect();

        let placed = place(&window(Platform::Youtube, 14), Vec::new(), &releases);

        assert_eq!(placed_days(&placed), [1, 5, 10, 14]);
    }

    #[test]
    fn a_campaign_opens_and_closes_with_its_strong_videos() {
        let mut releases: Vec<Release> = (0..5).map(|source| release(source, false)).collect();
        releases[2].strong = true;
        releases[4].strong = true;

        let placed = place(&window(Platform::Youtube, 14), Vec::new(), &releases);

        let order: Vec<usize> = placed.iter().map(|&(index, _, _)| index).collect();
        assert_eq!(order, [2, 0, 1, 3, 4]);
    }

    #[test]
    fn a_campaign_that_opened_with_a_strong_video_keeps_one_for_its_close() {
        let mut releases: Vec<Release> = (0..3).map(|source| release(source, false)).collect();
        releases[0].strong = true;
        let mut window = window(Platform::Youtube, 14);
        window.first = days(3);
        let opening = Fixed {
            strong: true,
            ..fixed(1, 1)
        };

        let placed = place(&window, vec![opening], &releases);

        // The one from the same footage as the opening does not follow it.
        let order: Vec<usize> = placed.iter().map(|&(index, _, _)| index).collect();
        assert_eq!(order, [2, 1, 0]);
        assert_eq!(placed_days(&placed), [3, 9, 14]);
    }

    #[test]
    fn the_releases_of_a_day_are_published_in_the_order_they_are_placed_in() {
        let mut releases: Vec<Release> = (0..3).map(|source| release(source, false)).collect();
        releases[1].strong = true;

        let placed = place(&window(Platform::Instagram, 1), Vec::new(), &releases);

        assert_eq!(placed[0].0, 1);
        assert!(placed.is_sorted_by_key(|&(_, _, at)| at));
    }

    #[test]
    fn videos_from_the_same_footage_do_not_follow_one_another() {
        let releases: Vec<Release> = [1, 1, 1, 2, 3]
            .into_iter()
            .map(|source| release(source, false))
            .collect();

        let placed = place(&window(Platform::Youtube, 14), Vec::new(), &releases);

        let sources: Vec<Option<Uuid>> = placed
            .iter()
            .map(|&(index, _, _)| made_from(&releases[index]))
            .collect();
        assert!(sources.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn what_stays_keeps_its_day_and_others_keep_away_from_it() {
        let releases = [release(1, false), release(2, false), release(3, false)];

        let placed = place(&window(Platform::Youtube, 14), vec![fixed(6, 1)], &releases);

        // Four releases would be on days 1, 5, 10 and 14; the fixed one
        // stands for day 5, and has none of its own footage beside it.
        assert_eq!(placed_days(&placed), [1, 10, 14]);
        assert_eq!(placed[2].0, 0);
    }

    #[test]
    fn the_first_days_get_a_second_release_when_there_are_too_few_days() {
        let releases: Vec<Release> = (0..5).map(|source| release(source, false)).collect();

        let placed = place(&window(Platform::Youtube, 3), Vec::new(), &releases);

        assert_eq!(placed_days(&placed), [1, 1, 2, 2, 3]);
        let times: Vec<Time> = placed.iter().map(|&(_, _, at)| at).collect();
        // In the order they were placed in.
        assert_eq!(times[..2], [time!(16:00), time!(19:00)]);
        assert_eq!(times[4], time!(16:00));
    }

    #[test]
    fn what_has_no_room_is_left_out_and_is_not_a_strong_one() {
        let mut releases: Vec<Release> = (0..8).map(|source| release(source, false)).collect();
        releases[7].strong = true;

        let placed = place(&window(Platform::Youtube, 2), vec![fixed(1, 9)], &releases);

        assert_eq!(placed_days(&placed), [1, 1, 2, 2, 2]);
        assert!(placed.iter().any(|&(index, _, _)| index == 7));
    }

    #[test]
    fn a_quiet_weekend_is_kept_away_from_where_a_weekday_is_near() {
        // Of ten days from a Monday, the sixth is a Saturday.
        let releases: Vec<Release> = (0..3).map(|source| release(source, false)).collect();

        let on_x = place(&window(Platform::X, 11), Vec::new(), &releases);
        let on_youtube = place(&window(Platform::Youtube, 11), Vec::new(), &releases);

        assert_eq!(placed_days(&on_x), [1, 5, 11]);
        assert_eq!(placed_days(&on_youtube), [1, 6, 11]);
    }
}
