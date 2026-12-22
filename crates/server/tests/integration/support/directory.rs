//! A stream directory with a scripted Twitch: its categories, and the
//! streams live now.

use std::sync::Mutex;

use axum::http::StatusCode;

use campaigen_server::discovery::{
    Archive, DirectoryError, DirectoryFuture, LiveStream, StreamDirectory, StreamPage,
    TwitchCategory,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::macros::datetime;

use super::{Member, Providers, Response};

/// The streams per page; small, so tests reach several pages.
pub const PAGE_SIZE: usize = 2;

#[derive(Default)]
pub struct FakeDirectory {
    pub categories: Vec<TwitchCategory>,
    /// Who is live now, in any order.
    pub live: Mutex<Vec<LiveStream>>,
    /// The past broadcasts each channel keeps, by channel id.
    pub archives: Mutex<Vec<(String, Archive)>>,
    /// Whether asking for past broadcasts fails.
    pub archives_fail: Mutex<bool>,
    /// Every ask, as "category <id> <languages> <after>", "channels <ids>",
    /// "logins <logins>" or "archives <channel>".
    pub asks: Mutex<Vec<String>>,
}

/// A stream with only what the tests set apart; a channel has one
/// broadcast, which started on 10 March 2027 at noon.
pub fn stream(channel: &str, category: &str, viewers: u32, language: &str) -> LiveStream {
    LiveStream {
        channel_id: channel.to_owned(),
        login: format!("{channel}_login"),
        display_name: channel.to_uppercase(),
        viewers,
        language: language.to_owned(),
        category_id: category.to_owned(),
        category_name: format!("Category {category}"),
        title: format!("{channel} plays"),
        stream_id: format!("{channel}-broadcast"),
        started_at: datetime!(2027-03-10 12:00 UTC),
    }
}

impl FakeDirectory {
    pub fn with_categories(names: &[(&str, &str)]) -> Self {
        Self {
            categories: names
                .iter()
                .map(|(id, name)| TwitchCategory {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                })
                .collect(),
            ..Self::default()
        }
    }

    pub fn set_live(&self, streams: Vec<LiveStream>) {
        *self.live.lock().unwrap() = streams;
    }

    pub fn asks(&self) -> Vec<String> {
        self.asks.lock().unwrap().clone()
    }
}

impl StreamDirectory for FakeDirectory {
    fn search_categories<'a>(&'a self, query: &'a str) -> DirectoryFuture<'a, Vec<TwitchCategory>> {
        let found = self
            .categories
            .iter()
            .filter(|category| category.name.to_lowercase().contains(&query.to_lowercase()))
            .cloned()
            .collect();
        Box::pin(async move { Ok::<_, DirectoryError>(found) })
    }

    fn live_in_category<'a>(
        &'a self,
        category_id: &'a str,
        languages: &'a [String],
        after: Option<&'a str>,
    ) -> DirectoryFuture<'a, StreamPage> {
        self.asks.lock().unwrap().push(format!(
            "category {category_id} {} {}",
            languages.join(","),
            after.unwrap_or("-")
        ));
        let mut matching: Vec<LiveStream> = self
            .live
            .lock()
            .unwrap()
            .iter()
            .filter(|stream| {
                stream.category_id == category_id
                    && (languages.is_empty() || languages.contains(&stream.language))
            })
            .cloned()
            .collect();
        matching.sort_by_key(|stream| std::cmp::Reverse(stream.viewers));
        let start: usize = after.map_or(0, |cursor| cursor.parse().unwrap());
        let end = (start + PAGE_SIZE).min(matching.len());
        let page = StreamPage {
            streams: matching[start.min(end)..end].to_vec(),
            next: (end < matching.len()).then(|| end.to_string()),
        };
        Box::pin(async move { Ok(page) })
    }

    fn live_channels<'a>(
        &'a self,
        channel_ids: &'a [String],
    ) -> DirectoryFuture<'a, Vec<LiveStream>> {
        self.asks
            .lock()
            .unwrap()
            .push(format!("channels {}", channel_ids.join(",")));
        let live = self
            .live
            .lock()
            .unwrap()
            .iter()
            .filter(|stream| channel_ids.contains(&stream.channel_id))
            .cloned()
            .collect();
        Box::pin(async move { Ok(live) })
    }

    fn live_logins<'a>(&'a self, logins: &'a [String]) -> DirectoryFuture<'a, Vec<LiveStream>> {
        self.asks
            .lock()
            .unwrap()
            .push(format!("logins {}", logins.join(",")));
        let live = self
            .live
            .lock()
            .unwrap()
            .iter()
            .filter(|stream| logins.contains(&stream.login))
            .cloned()
            .collect();
        Box::pin(async move { Ok(live) })
    }

    fn archives<'a>(&'a self, channel_id: &'a str) -> DirectoryFuture<'a, Vec<Archive>> {
        self.asks
            .lock()
            .unwrap()
            .push(format!("archives {channel_id}"));
        let answer = if *self.archives_fail.lock().unwrap() {
            Err(DirectoryError::Failed("Twitch is down".to_owned()))
        } else {
            Ok(self
                .archives
                .lock()
                .unwrap()
                .iter()
                .filter(|(channel, _)| channel == channel_id)
                .map(|(_, archive)| archive.clone())
                .collect())
        };
        Box::pin(async move { answer })
    }
}

/// A studio with one campaign, whose groups look for streams with the
/// given criteria.
pub struct Studio {
    pub member: Member,
    /// The path of the studio's organisation.
    pub organisation: String,
    /// The groups' ids, in the order of their criteria.
    pub groups: Vec<String>,
}

fn id_of(response: &Response) -> String {
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.body);
    response.body["id"].as_str().unwrap().to_owned()
}

pub async fn studio_with_groups(db: &PgPool, criteria: &[Value]) -> Studio {
    studio_with_providers(db, criteria, Providers::default()).await
}

/// Like [`studio_with_groups`], with the server reaching the given systems.
pub async fn studio_with_providers(
    db: &PgPool,
    criteria: &[Value],
    providers: Providers,
) -> Studio {
    let member = Member::with_providers(db, &["Parabel Game Studio"], providers).await;
    let parabel = member.organisation("Parabel Game Studio").await;
    let brand = member
        .call(
            "POST",
            &format!("{parabel}/brands"),
            Some(json!({ "name": "Aeriasong" })),
        )
        .await;
    let campaign = member
        .call(
            "POST",
            &format!("{parabel}/campaigns"),
            Some(json!({
                "brand_id": id_of(&brand),
                "name": "Launch",
                "goal": "",
                "timing": { "kind": "undated" }
            })),
        )
        .await;
    let campaign = id_of(&campaign);
    let mut groups = Vec::new();
    for (index, input) in criteria.iter().enumerate() {
        let detail = member
            .call(
                "POST",
                &format!("{parabel}/campaigns/{campaign}/groups"),
                Some(json!({ "name": format!("Group {index}"), "criteria": "" })),
            )
            .await;
        let group = detail.body["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == format!("Group {index}"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let response = member
            .call(
                "PUT",
                &format!("{parabel}/groups/{group}/discovery"),
                Some(input.clone()),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        groups.push(group);
    }
    Studio {
        member,
        organisation: parabel,
        groups,
    }
}
