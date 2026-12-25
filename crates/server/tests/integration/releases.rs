//! Releases: an accepted video of a campaign planned for a platform, moved
//! and pinned on the timeline, and marked as published with its link.

use crate::cuts::Studio;
use crate::support::Response;
use axum::http::StatusCode;
use campaigen_server::attention;
use campaigen_server::planning::releases::Platform;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::macros::date;

/// A studio with an accepted short and the campaign Launch of its brand, ten
/// days from 2027-03-01.
struct Planned {
    studio: Studio,
    campaign: String,
    video: String,
}

impl Planned {
    async fn new(db: &PgPool) -> Self {
        let studio = Studio::new(db).await;
        let brands = studio.call("GET", "/brands", None).await.body;
        let campaign = json!({
            "brand_id": brands[0]["id"], "name": "Launch", "goal": "",
            "timing": { "kind": "dated", "starts_on": "2027-03-01", "duration_days": 10 }
        });
        let campaign = studio.call("POST", "/campaigns", Some(campaign)).await.body["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let planned = Self {
            studio,
            campaign,
            video: String::new(),
        };
        let video = planned.render("The spell", true).await;
        Self { video, ..planned }
    }

    /// The finished short of a new approved cut; returns its id.
    async fn render(&self, title: &str, accepted: bool) -> String {
        sqlx::query_scalar(
            "with u as (select id from users limit 1),
             cut as (insert into video_cuts (organisation_id, source_id, from_ms, to_ms, title,
                                             why, status, decided_by, decided_at)
                     select s.organisation_id, s.id, 0, 5000, $2, 'Why', 'approved', u.id, now()
                     from video_sources s, u where s.id = $1 returning id, organisation_id)
             insert into short_renders (organisation_id, cut_id, size_bytes, accepted_by,
                                        accepted_at)
             select cut.organisation_id, cut.id, 9, case when $3 then u.id end,
                    case when $3 then now() end
             from cut, u returning id::text",
        )
        .bind(self.studio.video)
        .bind(title)
        .bind(accepted)
        .fetch_one(&self.studio.db)
        .await
        .unwrap()
    }

    fn input(&self, platform: &str, due: &Value) -> Value {
        json!({
            "video_id": self.video, "platform": platform, "title": "One spell", "text": "#cards",
            "due": due, "at": "18:30", "strong": false
        })
    }

    async fn add(&self, input: Value) -> Response {
        let path = format!("/campaigns/{}/releases", self.campaign);
        self.studio.call("POST", &path, Some(input)).await
    }

    /// Plans the video for YouTube on a day of the campaign; returns the
    /// release's id.
    async fn on_day(&self, day: u16) -> String {
        let due = json!({ "kind": "campaign_day", "day": day });
        let added = self.add(self.input("youtube", &due)).await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
        added.body["releases"][0]["id"].as_str().unwrap().to_owned()
    }

    async fn put(&self, path: &str, body: Value) -> Response {
        self.studio.call("PUT", path, Some(body)).await
    }

    async fn publish(&self, id: &str, link: Value) -> Response {
        let path = format!("/releases/{id}/publication");
        self.put(&path, json!({ "link": link })).await
    }

    async fn move_to(&self, id: &str, on: &str) -> Response {
        let path = format!("/releases/{id}/due-on");
        self.put(&path, json!({ "on": on })).await
    }

    async fn start_campaign(&self, on: &str) -> Value {
        let path = format!("/campaigns/{}/start", self.campaign);
        self.put(&path, json!({ "starts_on": on })).await.body
    }
}

#[sqlx::test]
async fn an_accepted_video_is_planned_on_a_day_of_the_campaign(db: PgPool) {
    let planned = Planned::new(&db).await;

    planned.on_day(3).await;
    let path = format!("/campaigns/{}/releases", planned.campaign);
    let board = planned.studio.call("GET", &path, None).await.body;

    let release = &board["releases"][0];
    assert_eq!(release["due_on"], "2027-03-03");
    assert_eq!(release["at"], "18:30");
    assert_eq!(release["platform"], "youtube");
    assert_eq!(release["video"]["title"], "The spell");
    assert_eq!(board["videos"][0]["id"], planned.video);
}

#[sqlx::test]
async fn releases_are_in_the_order_they_are_due_and_those_without_a_day_last(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned
        .add(planned.input("x", &json!({ "kind": "unscheduled" })))
        .await;
    let on = json!({ "kind": "date", "on": "2027-03-05" });
    planned.add(planned.input("instagram", &on)).await;
    let day = json!({ "kind": "campaign_day", "day": 5 });
    let mut early = planned.input("tiktok", &day);
    early["at"] = json!("09:00");
    planned.add(early).await;

    let day = json!({ "kind": "campaign_day", "day": 2 });
    let board = planned.add(planned.input("youtube", &day)).await.body;

    let platforms: Vec<&str> = board["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|release| release["platform"].as_str().unwrap())
        .collect();
    assert_eq!(platforms, ["youtube", "tiktok", "instagram", "x"]);
}

#[sqlx::test]
async fn only_an_accepted_video_of_the_brand_is_released_and_once_on_a_platform(db: PgPool) {
    let planned = Planned::new(&db).await;
    let unscheduled = json!({ "kind": "unscheduled" });
    let release = |video: &str| {
        let mut input = planned.input("youtube", &unscheduled);
        input["video_id"] = json!(video);
        input
    };
    let unaccepted = planned.render("Not yet", false).await;
    let brand = json!({ "name": "Other game" });
    let other = planned.studio.call("POST", "/brands", Some(brand)).await;
    let campaign = json!({ "brand_id": other.body["id"], "name": "Other", "goal": "",
                           "timing": { "kind": "undated" } });
    let other = planned
        .studio
        .call("POST", "/campaigns", Some(campaign))
        .await;
    let other = format!("/campaigns/{}/releases", other.body["id"].as_str().unwrap());

    let first = planned.add(release(&planned.video)).await;
    let twice = planned.add(release(&planned.video)).await;
    let unaccepted = planned.add(release(&unaccepted)).await;
    let of_another_brand = planned
        .studio
        .call("POST", &other, Some(release(&planned.video)))
        .await;

    assert_eq!(first.status, StatusCode::CREATED);
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(unaccepted.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(of_another_brand.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_release_is_moved_on_the_timeline_unless_it_is_pinned_or_published(db: PgPool) {
    let planned = Planned::new(&db).await;
    let id = planned.on_day(3).await;
    let pinned = format!("/releases/{id}/pinned");

    let moved = planned.move_to(&id, "2027-03-06").await;
    let outside = planned.move_to(&id, "2027-02-20").await;
    planned.put(&pinned, json!({ "pinned": true })).await;
    let while_pinned = planned.move_to(&id, "2027-03-07").await;
    planned.put(&pinned, json!({ "pinned": false })).await;
    planned
        .publish(&id, json!("https://youtu.be/dQw4w9WgXcQ"))
        .await;
    let while_published = planned.move_to(&id, "2027-03-07").await;

    let release = &moved.body["releases"][0];
    assert_eq!(release["due"], json!({ "kind": "campaign_day", "day": 6 }));
    assert_eq!(outside.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(while_pinned.status, StatusCode::CONFLICT);
    assert_eq!(while_published.status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn releases_move_with_their_campaign_unless_pinned_or_published(db: PgPool) {
    let planned = Planned::new(&db).await;
    let mut ids = Vec::new();
    for platform in ["youtube", "tiktok", "x"] {
        let day = json!({ "kind": "campaign_day", "day": 2 });
        let board = planned.add(planned.input(platform, &day)).await.body;
        let releases = board["releases"].as_array().unwrap();
        ids.push(releases.last().unwrap()["id"].as_str().unwrap().to_owned());
    }
    let pinned = format!("/releases/{}/pinned", ids[1]);
    planned.put(&pinned, json!({ "pinned": true })).await;
    planned.publish(&ids[2], json!("https://x.com/a/1")).await;

    let timeline = planned.start_campaign("2027-04-01").await;

    let due: Vec<(&str, &str)> = timeline["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|release| {
            let platform = release["platform"].as_str().unwrap();
            (platform, release["due_on"].as_str().unwrap())
        })
        .collect();
    assert_eq!(
        due,
        [
            ("tiktok", "2027-03-02"),
            ("x", "2027-03-02"),
            ("youtube", "2027-04-02")
        ]
    );
}

#[sqlx::test]
async fn a_release_published_before_its_campaign_has_a_date_was_due_that_day(db: PgPool) {
    let planned = Planned::new(&db).await;
    sqlx::query("update campaigns set starts_on = null")
        .execute(&db)
        .await
        .unwrap();
    let id = planned.on_day(2).await;

    let published = planned.publish(&id, json!("https://youtu.be/abc")).await;
    let timeline = planned.start_campaign("2199-04-01").await;

    let today = &published.body["releases"][0]["due_on"];
    assert!(today.is_string());
    assert_eq!(&timeline["releases"][0]["due_on"], today);
}

#[sqlx::test]
async fn a_published_release_has_a_web_link_and_stays_as_it_is(db: PgPool) {
    let planned = Planned::new(&db).await;
    let id = planned.on_day(1).await;
    let path = format!("/releases/{id}");
    let input = planned.input("tiktok", &json!({ "kind": "unscheduled" }));

    let script = planned.publish(&id, json!("javascript:alert(1)")).await;
    let published = planned.publish(&id, json!(" https://youtu.be/abc ")).await;
    let changed = planned.put(&path, input.clone()).await;
    planned.publish(&id, Value::Null).await;
    let taken_back = planned.put(&path, input).await;

    assert_eq!(script.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        published.body["releases"][0]["link"],
        "https://youtu.be/abc"
    );
    assert_eq!(changed.status, StatusCode::CONFLICT);
    assert_eq!(taken_back.body["releases"][0]["platform"], "tiktok");
}

#[sqlx::test]
async fn a_video_stays_accepted_while_a_campaign_releases_it(db: PgPool) {
    let planned = Planned::new(&db).await;
    let id = planned.on_day(1).await;
    let acceptance = format!("/video-shorts/{}/acceptance", planned.video);
    let take_back = json!({ "accepted": false });

    let while_planned = planned.put(&acceptance, take_back.clone()).await;
    let path = format!("/releases/{id}");
    let left = planned.studio.call("DELETE", &path, None).await.body;
    let afterwards = planned.put(&acceptance, take_back).await;

    assert_eq!(while_planned.status, StatusCode::CONFLICT);
    assert_eq!(left["releases"], json!([]));
    assert_eq!(afterwards.status, StatusCode::OK, "{}", afterwards.body);
}

#[sqlx::test]
async fn a_release_outlives_its_video(db: PgPool) {
    let planned = Planned::new(&db).await;
    let id = planned.on_day(1).await;
    planned.publish(&id, json!("https://youtu.be/abc")).await;

    sqlx::query("delete from video_cuts")
        .execute(&db)
        .await
        .unwrap();
    let path = format!("/campaigns/{}/releases", planned.campaign);
    let hidden = planned.studio.call("GET", &path, None).await.body;
    sqlx::query("delete from short_renders")
        .execute(&db)
        .await
        .unwrap();
    let deleted = planned.studio.call("GET", &path, None).await.body;

    for board in [hidden, deleted] {
        assert_eq!(board["releases"][0]["video"], Value::Null);
        assert_eq!(board["releases"][0]["link"], "https://youtu.be/abc");
    }
}

#[sqlx::test]
async fn members_of_another_organisation_do_not_reach_a_release(db: PgPool) {
    let planned = Planned::new(&db).await;
    let id = planned.on_day(1).await;
    let stranger = crate::support::Member::of(&db, &["Norclin"]).await;
    let norclin = stranger.organisation("Norclin").await;

    let publication = format!("{norclin}/releases/{id}/publication");
    let link = json!({ "link": "https://example.com" });
    let published = stranger.call("PUT", &publication, Some(link)).await;
    let board = format!("{norclin}/campaigns/{}/releases", planned.campaign);
    let board = stranger.call("GET", &board, None).await;

    assert_eq!(published.status, StatusCode::NOT_FOUND);
    assert_eq!(board.status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_proposed_schedule_moves_only_what_a_member_takes_and_has_not_pinned(db: PgPool) {
    let planned = Planned::new(&db).await;
    // Far ahead: a schedule uses only the days after today.
    planned.start_campaign("2190-03-01").await;
    let pinned = planned.on_day(4).await;
    let pin = format!("/releases/{pinned}/pinned");
    planned.put(&pin, json!({ "pinned": true })).await;
    for title in ["The map", "The deck"] {
        let mut input = planned.input("youtube", &json!({ "kind": "unscheduled" }));
        input["video_id"] = json!(planned.render(title, true).await);
        input["title"] = json!(title);
        input["strong"] = json!(title == "The deck");
        planned.add(input).await;
    }
    let proposal = format!("/campaigns/{}/schedule-proposal", planned.campaign);

    let proposed = planned.studio.call("GET", &proposal, None).await.body;
    let changes = proposed["changes"].as_array().unwrap();
    let placements: Vec<Value> = changes
        .iter()
        .map(|change| {
            json!({ "release_id": change["release"]["id"], "day": change["day"],
                    "at": change["at"] })
        })
        .collect();
    let schedule = format!("/campaigns/{}/schedule", planned.campaign);
    let one = json!({ "placements": placements[..1] });
    let taken = planned.studio.call("POST", &schedule, Some(one)).await;
    let left = planned.studio.call("GET", &proposal, None).await.body;
    let moves_pinned = json!({ "placements": [
        placements[1], { "release_id": pinned, "day": 1, "at": "12:00" }
    ]});
    let refused = planned
        .studio
        .call("POST", &schedule, Some(moves_pinned))
        .await;
    let afterwards = planned.studio.call("GET", &proposal, None).await.body;

    let days: Vec<(&str, &str)> = changes
        .iter()
        .map(|change| {
            let title = change["release"]["title"].as_str().unwrap();
            (title, change["on"].as_str().unwrap())
        })
        .collect();
    assert_eq!(
        days,
        [("The deck", "2190-03-01"), ("The map", "2190-03-10")]
    );
    assert_eq!(taken.body["releases"][0]["title"], "The deck");
    assert_eq!(taken.body["releases"][0]["at"], "16:00");
    assert_eq!(left["changes"].as_array().unwrap().len(), 1);
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(afterwards, left);
}

#[sqlx::test]
async fn a_schedule_needs_a_length_and_days_that_are_left(db: PgPool) {
    let planned = Planned::new(&db).await;
    planned.on_day(1).await;
    let path = format!("/campaigns/{}/schedule-proposal", planned.campaign);

    planned.start_campaign("2020-01-01").await;
    let over = planned.studio.call("GET", &path, None).await;
    sqlx::query("update campaigns set starts_on = null, duration_days = null")
        .execute(&db)
        .await
        .unwrap();
    let without_length = planned.studio.call("GET", &path, None).await;

    assert_eq!(over.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(without_length.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn a_campaign_that_gets_its_date_has_another_schedule_proposed(db: PgPool) {
    let planned = Planned::new(&db).await;
    sqlx::query("update campaigns set starts_on = null")
        .execute(&db)
        .await
        .unwrap();
    for title in ["The map", "The deck"] {
        let mut input = planned.input("x", &json!({ "kind": "unscheduled" }));
        input["video_id"] = json!(planned.render(title, true).await);
        planned.add(input).await;
    }
    let campaign = format!("/campaigns/{}", planned.campaign);
    let schedule = format!("{campaign}/schedule");
    let releases = format!("{campaign}/releases");
    let get = async |path: &str| planned.studio.call("GET", path, None).await.body;
    let proposal = get(&format!("{campaign}/schedule-proposal")).await;
    let placements: Vec<Value> = proposal["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            json!({ "release_id": change["release"]["id"], "day": change["day"],
                    "at": change["at"] })
        })
        .collect();
    let take = async |placements: &[Value]| {
        let taken = json!({ "placements": placements });
        planned
            .studio
            .call("POST", &schedule, Some(taken))
            .await
            .body
    };

    let undated = take(&placements).await;
    // A Wednesday: the tenth and last day is a Friday. A release added since
    // would move the others, which has nothing to do with the first day.
    planned.start_campaign("2190-03-03").await;
    let mut later = planned.input("x", &json!({ "kind": "unscheduled" }));
    later["video_id"] = json!(planned.render("The boss", true).await);
    planned.add(later).await;
    let on_weekdays = get(&releases).await;
    // A Thursday, so the last day is a Saturday, which is quiet on X.
    planned.start_campaign("2190-03-04").await;
    let ending_on_a_weekend = get(&releases).await;
    let inbox = get("/attention").await;
    let kept = take(&[]).await;

    assert_eq!(undated["is_outdated"], false);
    assert_eq!(on_weekdays["is_outdated"], false);
    assert_eq!(ending_on_a_weekend["is_outdated"], true);
    assert_eq!(inbox["outdated_schedules"][0]["campaign_name"], "Launch");
    assert_eq!(kept["is_outdated"], false);
    assert_eq!(kept["releases"], ending_on_a_weekend["releases"]);
}

#[sqlx::test]
async fn a_release_is_in_the_inbox_from_its_day_until_it_is_published(db: PgPool) {
    let planned = Planned::new(&db).await;
    let today = date!(2027 - 03 - 03);
    let missed = json!({ "kind": "campaign_day", "day": 2 });
    planned.add(planned.input("tiktok", &missed)).await;
    let due_today = json!({ "kind": "date", "on": "2027-03-03" });
    planned.add(planned.input("x", &due_today)).await;
    let tomorrow = json!({ "kind": "campaign_day", "day": 4 });
    planned.add(planned.input("instagram", &tomorrow)).await;
    let done = planned.on_day(1).await;
    planned.publish(&done, json!("https://youtu.be/abc")).await;
    let organisation_id = planned
        .studio
        .parabel
        .rsplit('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let attention = attention::of_organisation(&db, organisation_id, today)
        .await
        .unwrap();

    let due: Vec<(Platform, bool)> = attention
        .releases_due
        .iter()
        .map(|release| (release.platform, release.overdue))
        .collect();
    assert_eq!(due, [(Platform::Tiktok, true), (Platform::X, false)]);
}
