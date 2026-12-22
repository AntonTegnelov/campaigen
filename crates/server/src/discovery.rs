//! Discovery: what a campaign group looks for in creators, and finding
//! creators who fit it.

pub mod helix;
pub mod sampling;
pub mod scanning;
pub mod suggestions;
pub mod videos;
pub mod youtube;
pub mod youtube_suggestions;

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;

use crate::text::Name;

/// The most categories and languages a group's criteria name.
pub const MAX_CRITERIA_ITEMS: usize = 20;

/// The hours in a week.
const HOURS_PER_WEEK: u32 = 168;

/// A Twitch category, which is usually a game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TwitchCategory {
    /// Twitch's id for the category.
    pub id: String,
    pub name: String,
}

/// What a group looks for when creators are discovered for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct DiscoveryCriteria {
    pub group_id: Uuid,
    pub group_name: String,
    pub campaign_id: Uuid,
    pub campaign_name: String,
    /// Ordered by name.
    pub categories: Vec<TwitchCategory>,
    /// Twitch's language codes, such as "en"; empty for any language.
    pub languages: Vec<String>,
    pub min_average_viewers: Option<u32>,
    pub max_average_viewers: Option<u32>,
    pub min_hours_per_week: Option<u32>,
    /// What YouTube is searched for, usually the game's name; in the order
    /// given.
    pub youtube_terms: Vec<String>,
    pub min_average_views: Option<u32>,
    pub max_average_views: Option<u32>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct DiscoveryCriteriaInput {
    pub categories: Vec<CategoryInput>,
    #[ts(as = "Vec<String>")]
    pub languages: Vec<Language>,
    pub min_average_viewers: Option<u32>,
    pub max_average_viewers: Option<u32>,
    pub min_hours_per_week: Option<u32>,
    #[ts(as = "Vec<String>")]
    pub youtube_terms: Vec<Name>,
    pub min_average_views: Option<u32>,
    pub max_average_views: Option<u32>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CategoryInput {
    #[ts(as = "String")]
    pub id: CategoryId,
    #[ts(as = "String")]
    pub name: Name,
}

/// A Twitch category id: digits.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct CategoryId(String);

impl TryFrom<String> for CategoryId {
    type Error = &'static str;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        if !raw.is_empty() && raw.len() <= 20 && raw.bytes().all(|byte| byte.is_ascii_digit()) {
            Ok(Self(raw))
        } else {
            Err("a Twitch category id is digits")
        }
    }
}

/// A Twitch language code: two lower-case letters, or "other".
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Language(String);

impl TryFrom<String> for Language {
    type Error = &'static str;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let code = raw.trim().to_lowercase();
        let two_letters = code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_lowercase());
        if two_letters || code == "other" {
            Ok(Self(code))
        } else {
            Err("a language is a two-letter code such as \"en\", or \"other\"")
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum DirectoryError {
    /// The server has no Twitch application to ask with.
    #[error("no Twitch application is configured on this server")]
    Unavailable,
    #[error("the platform could not be asked: {0}")]
    Failed(String),
}

pub type DirectoryFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DirectoryError>> + Send + 'a>>;

/// A stream that is live now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStream {
    /// Twitch's id for the channel, which stays when its login changes.
    pub channel_id: String,
    pub login: String,
    pub display_name: String,
    pub viewers: u32,
    pub language: String,
    pub category_id: String,
    pub category_name: String,
    pub title: String,
    /// Twitch's id for the broadcast, the same in every look at it.
    pub stream_id: String,
    pub started_at: OffsetDateTime,
}

/// A past broadcast Twitch keeps of a channel's stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub video_id: String,
    /// The stream it records.
    pub stream_id: Option<String>,
    pub url: String,
    pub created_at: OffsetDateTime,
}

/// One page of the live streams in a category, most watched first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamPage {
    pub streams: Vec<LiveStream>,
    /// Where the next page starts; none after the last page.
    pub next: Option<String>,
}

/// The most channels [`StreamDirectory::live_channels`] or
/// [`StreamDirectory::live_logins`] is asked about at once.
pub const MAX_CHANNELS_PER_ASK: usize = 100;

/// The streams on a streaming platform, as discovery reads them.
pub trait StreamDirectory: Send + Sync {
    /// The categories whose names match `query`, best match first.
    fn search_categories<'a>(&'a self, query: &'a str) -> DirectoryFuture<'a, Vec<TwitchCategory>>;

    /// A page of the live streams in a category, most watched first,
    /// starting where `after` says, in any of `languages` (any language when
    /// empty).
    fn live_in_category<'a>(
        &'a self,
        category_id: &'a str,
        languages: &'a [String],
        after: Option<&'a str>,
    ) -> DirectoryFuture<'a, StreamPage>;

    /// The live streams of those of the channels that are live, for at most
    /// [`MAX_CHANNELS_PER_ASK`] channels.
    fn live_channels<'a>(
        &'a self,
        channel_ids: &'a [String],
    ) -> DirectoryFuture<'a, Vec<LiveStream>>;

    /// The live streams of those of the channels with these logins that are
    /// live, for at most [`MAX_CHANNELS_PER_ASK`] logins.
    fn live_logins<'a>(&'a self, logins: &'a [String]) -> DirectoryFuture<'a, Vec<LiveStream>>;

    /// The latest past broadcasts the channel keeps, newest first.
    fn archives<'a>(&'a self, channel_id: &'a str) -> DirectoryFuture<'a, Vec<Archive>>;
}

/// The directory of a server without a Twitch application.
pub struct NoStreamDirectory;

impl StreamDirectory for NoStreamDirectory {
    fn search_categories<'a>(
        &'a self,
        _query: &'a str,
    ) -> DirectoryFuture<'a, Vec<TwitchCategory>> {
        Box::pin(async { Err(DirectoryError::Unavailable) })
    }

    fn live_in_category<'a>(
        &'a self,
        _category_id: &'a str,
        _languages: &'a [String],
        _after: Option<&'a str>,
    ) -> DirectoryFuture<'a, StreamPage> {
        Box::pin(async { Err(DirectoryError::Unavailable) })
    }

    fn live_channels<'a>(
        &'a self,
        _channel_ids: &'a [String],
    ) -> DirectoryFuture<'a, Vec<LiveStream>> {
        Box::pin(async { Err(DirectoryError::Unavailable) })
    }

    fn live_logins<'a>(&'a self, _logins: &'a [String]) -> DirectoryFuture<'a, Vec<LiveStream>> {
        Box::pin(async { Err(DirectoryError::Unavailable) })
    }

    fn archives<'a>(&'a self, _channel_id: &'a str) -> DirectoryFuture<'a, Vec<Archive>> {
        Box::pin(async { Err(DirectoryError::Unavailable) })
    }
}

/// The discovery criteria of a group; a group without any has empty ones.
///
/// # Errors
///
/// [`DiscoveryError::NotFound`] when the organisation has no such group.
///
/// # Panics
///
/// Never: the table keeps the counts from being negative.
pub async fn criteria(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
) -> Result<DiscoveryCriteria, DiscoveryError> {
    let mut tx = db.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let group = sqlx::query!(
        r#"select g.name as group_name, c.id as campaign_id, c.name as campaign_name,
                  d.languages as "languages?", d.min_average_viewers, d.max_average_viewers,
                  d.min_hours_per_week, d.youtube_terms as "youtube_terms?",
                  d.min_average_views, d.max_average_views
           from campaign_groups g
           join campaigns c on c.id = g.campaign_id
           left join discovery_criteria d on d.group_id = g.id
           where g.organisation_id = $1 and g.id = $2"#,
        organisation_id,
        group_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DiscoveryError::NotFound)?;
    let categories = sqlx::query_as!(
        TwitchCategory,
        "select category_id as id, name from discovery_categories where group_id = $1
         order by name, category_id",
        group_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let count = |stored: Option<i32>| {
        stored.map(|value| u32::try_from(value).expect("the table checks counts are not negative"))
    };
    Ok(DiscoveryCriteria {
        group_id,
        group_name: group.group_name,
        campaign_id: group.campaign_id,
        campaign_name: group.campaign_name,
        categories,
        languages: group.languages.unwrap_or_default(),
        min_average_viewers: count(group.min_average_viewers),
        max_average_viewers: count(group.max_average_viewers),
        min_hours_per_week: count(group.min_hours_per_week),
        youtube_terms: group.youtube_terms.unwrap_or_default(),
        min_average_views: count(group.min_average_views),
        max_average_views: count(group.max_average_views),
    })
}

/// Why the input cannot be a group's criteria, if it cannot.
fn invalid(input: &DiscoveryCriteriaInput) -> Option<String> {
    if [
        input.categories.len(),
        input.languages.len(),
        input.youtube_terms.len(),
    ]
    .into_iter()
    .any(|items| items > MAX_CRITERIA_ITEMS)
    {
        return Some(format!(
            "A group names at most {MAX_CRITERIA_ITEMS} categories, {MAX_CRITERIA_ITEMS} languages and {MAX_CRITERIA_ITEMS} YouTube search terms."
        ));
    }
    if let (Some(min), Some(max)) = (input.min_average_viewers, input.max_average_viewers)
        && min > max
    {
        return Some("The fewest average viewers is more than the most.".to_owned());
    }
    if let (Some(min), Some(max)) = (input.min_average_views, input.max_average_views)
        && min > max
    {
        return Some("The fewest average views is more than the most.".to_owned());
    }
    let too_many = [
        input.min_average_viewers,
        input.max_average_viewers,
        input.min_average_views,
        input.max_average_views,
    ]
    .into_iter()
    .flatten()
    .any(|count| i32::try_from(count).is_err());
    if too_many {
        return Some("That is more than any stream or video has.".to_owned());
    }
    if input
        .min_hours_per_week
        .is_some_and(|hours| hours > HOURS_PER_WEEK)
    {
        return Some(format!("A week has {HOURS_PER_WEEK} hours."));
    }
    None
}

/// Replaces a group's discovery criteria.
///
/// # Errors
///
/// [`DiscoveryError::Invalid`] when the input cannot be criteria, and
/// [`DiscoveryError::NotFound`] when the organisation has no such group.
///
/// # Panics
///
/// Never: the counts are checked to fit the table first.
pub async fn set_criteria(
    db: &PgPool,
    organisation_id: Uuid,
    group_id: Uuid,
    input: &DiscoveryCriteriaInput,
) -> Result<(), DiscoveryError> {
    if let Some(reason) = invalid(input) {
        return Err(DiscoveryError::Invalid(reason));
    }
    let mut languages: Vec<String> = input
        .languages
        .iter()
        .map(|language| language.0.clone())
        .collect();
    languages.sort();
    languages.dedup();
    let mut youtube_terms: Vec<String> = Vec::new();
    for term in &input.youtube_terms {
        let known = youtube_terms
            .iter()
            .any(|kept| kept.to_lowercase() == term.as_str().to_lowercase());
        if !known {
            youtube_terms.push(term.as_str().to_owned());
        }
    }
    let stored =
        |count: Option<u32>| count.map(|value| i32::try_from(value).expect("checked to fit above"));
    let mut tx = db.begin().await?;
    let kept = sqlx::query!(
        "insert into discovery_criteria (group_id, organisation_id, languages,
                                         min_average_viewers, max_average_viewers,
                                         min_hours_per_week, youtube_terms,
                                         min_average_views, max_average_views)
         select g.id, g.organisation_id, $3, $4, $5, $6, $7, $8, $9 from campaign_groups g
         where g.organisation_id = $1 and g.id = $2
         on conflict (group_id) do update set
             languages = excluded.languages,
             min_average_viewers = excluded.min_average_viewers,
             max_average_viewers = excluded.max_average_viewers,
             min_hours_per_week = excluded.min_hours_per_week,
             youtube_terms = excluded.youtube_terms,
             min_average_views = excluded.min_average_views,
             max_average_views = excluded.max_average_views",
        organisation_id,
        group_id,
        &languages,
        stored(input.min_average_viewers),
        stored(input.max_average_viewers),
        stored(input.min_hours_per_week),
        &youtube_terms,
        stored(input.min_average_views),
        stored(input.max_average_views)
    )
    .execute(&mut *tx)
    .await?;
    if kept.rows_affected() == 0 {
        return Err(DiscoveryError::NotFound);
    }
    sqlx::query!(
        "delete from discovery_categories where group_id = $1",
        group_id
    )
    .execute(&mut *tx)
    .await?;
    for category in &input.categories {
        sqlx::query!(
            "insert into discovery_categories (group_id, category_id, name) values ($1, $2, $3)
             on conflict (group_id, category_id) do update set name = excluded.name",
            group_id,
            category.id.0,
            category.name.as_str()
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
