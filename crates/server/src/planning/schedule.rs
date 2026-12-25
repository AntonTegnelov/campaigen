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

/// When a platform's releases of a day are published, the first first.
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
    /// How many releases have no room in the campaign.
    pub without_room: usize,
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
/// pinned nor published, on its days after `today`.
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
        without_room: 0,
    };
    for (platform, releases) in of_platform {
        let window = Window {
            platform,
            starts_on,
            first,
            last,
        };
        let (movable, others): (Vec<Release>, Vec<Release>) = releases
            .into_iter()
            .partition(|release| !release.pinned && release.link.is_none());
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
                    made_from: release.video.as_ref().map(|video| video.made_from),
                })
            })
            .filter(|fixed| (first..=last).contains(&fixed.day))
            .collect();
        let placed = place(&window, fixed, &movable);
        proposal.without_room += movable.len() - placed.len();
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

/// A release that stays where it is.
struct Fixed {
    day: Days,
    at: Option<Time>,
    made_from: Option<Uuid>,
}

/// Places one platform's releases around those that stay: which of them, on
/// which day and at what time. Those without room are left out, the strong
/// ones last.
fn place(window: &Window, mut fixed: Vec<Fixed>, movable: &[Release]) -> Vec<(usize, Days, Time)> {
    fixed.sort_by_key(|fixed| (fixed.day, fixed.at));
    let days = free_days(window, &fixed, movable.len());
    let strong = movable.iter().filter(|release| release.strong).count();
    let for_strong = spread(strong.min(days.len()), days.len());
    let mut left: Vec<usize> = (0..movable.len()).collect();
    let mut placed: Vec<(usize, Days, Time)> = Vec::new();
    for (position, &day) in days.iter().enumerate() {
        let is_strong = for_strong.contains(&position);
        // What is published right before it and, if it stays, right after.
        let before = placed
            .last()
            .map(|&(index, placed_on, _)| (placed_on, made_from(&movable[index])));
        let neighbours = [
            fixed
                .iter()
                .rev()
                .find(|fixed| fixed.day <= day)
                .map(|fixed| (fixed.day, fixed.made_from))
                .into_iter()
                .chain(before)
                .max_by_key(|(placed_on, _)| *placed_on)
                .and_then(|(_, made_from)| made_from),
            fixed
                .iter()
                .find(|fixed| fixed.day > day)
                .filter(|fixed| days.get(position + 1).is_none_or(|&next| fixed.day <= next))
                .and_then(|fixed| fixed.made_from),
        ];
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
                (neighbours.contains(&source), Reverse(as_many), index)
            })
            .expect("there are as many strong releases as days for them, and enough others");
        left.retain(|&index| index != next);
        let taken: Vec<Time> = fixed
            .iter()
            .filter(|fixed| fixed.day == day)
            .filter_map(|fixed| fixed.at)
            .chain(
                placed
                    .iter()
                    .filter(|(_, placed_on, _)| *placed_on == day)
                    .map(|&(_, _, at)| at),
            )
            .collect();
        let at = times(window.platform)
            .into_iter()
            .find(|at| !taken.contains(at))
            .expect("a day gets no more releases than there are times");
        placed.push((next, day, at));
    }
    placed
}

fn made_from(release: &Release) -> Option<Uuid> {
    release.video.as_ref().map(|video| video.made_from)
}

/// The days for `wanted` more releases, in order: spread evenly together
/// with the fixed ones, one a day while there are days, and the first days
/// get the second ones.
fn free_days(window: &Window, fixed: &[Fixed], wanted: usize) -> Vec<Days> {
    let length = window.len();
    let mut load = vec![0_usize; length];
    for fixed in fixed {
        load[usize::from(fixed.day.get() - window.first.get())] += 1;
    }
    let room: usize = load
        .iter()
        .map(|&on_day| A_DAY.saturating_sub(on_day))
        .sum();
    let wanted = wanted.min(room);
    let total = wanted + fixed.len();
    let mut ideal: Vec<usize> = if total <= length {
        spread(total, length)
    } else {
        (0..total).map(|index| index % length).collect()
    };
    // A fixed release stands for the ideal day it is nearest to.
    for fixed in fixed {
        let at = usize::from(fixed.day.get() - window.first.get());
        let nearest = (0..ideal.len())
            .min_by_key(|&index| ideal[index].abs_diff(at))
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

/// Places releases as a member took them from a proposal: all of them, or
/// none when one was pinned, published or taken out meanwhile.
pub async fn take(
    db: &PgPool,
    organisation_id: Uuid,
    campaign_id: Uuid,
    taken: &TakenSchedule,
) -> Result<(), PlanningError> {
    let mut tx = db.begin().await?;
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
        assert_ne!(placed[0].2, placed[1].2);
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
