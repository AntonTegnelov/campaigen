//! A stream directory with a scripted Twitch: its categories, and the
//! streams live now.

use std::sync::Mutex;

use campaigen_server::discovery::{
    DirectoryError, DirectoryFuture, LiveStream, StreamDirectory, StreamPage, TwitchCategory,
};

/// The streams per page; small, so tests reach several pages.
pub const PAGE_SIZE: usize = 2;

#[derive(Default)]
pub struct FakeDirectory {
    pub categories: Vec<TwitchCategory>,
    /// Who is live now, in any order.
    pub live: Mutex<Vec<LiveStream>>,
    /// Every ask, as "category <id> <languages> <after>" or
    /// "channels <ids>".
    pub asks: Mutex<Vec<String>>,
}

/// A stream with only what the tests set apart.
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
}
