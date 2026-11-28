//! What the apps of other servers' APIs list of Live TV: Jellyfin's apps
//! (jellyfin.md#live-tv). Their channel list, paged by offset, in Group
//! order (favorites first where asked), only of channels shown to the
//! profile; the program on now on a page of channels; and the guide asked
//! for by channels and a window of time, filtered by kind, for at most
//! [`APP_CHANNELS_AT_MOST`] channels at a time.
//!
//! Many of those apps load the whole channel list into their guide and
//! have no groups to choose from, so which channels they list is a setting
//! ([`AppChannels`]); and a channel's kind (sports, news, kids, movies),
//! which they offer as views, is its group's, read from its name.
//!
//! As everywhere else, hidden channels and groups, and groups the
//! profile's limits keep from it, are never read.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::view::Seeing;
use crate::{Live, LiveError};

/// The most channels a page of an app's channel list holds, and the most
/// channels a guide is read for at once.
pub const APP_CHANNELS_AT_MOST: u32 = 500;
/// The most programs one answer holds.
pub const APP_PROGRAMS_AT_MOST: u32 = 20_000;

/// Which channels Jellyfin's apps list (Settings → Live TV).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppChannels {
    /// Every channel the profile may watch.
    #[default]
    All,
    /// Only the profile's Favorites and the channels of its pinned groups;
    /// until it pins any, of the groups its administrators picked to start
    /// on.
    FavoritesAndPins,
}

impl AppChannels {
    pub(crate) fn named(name: &str) -> Self {
        match name {
            "favorites_and_pins" => Self::FavoritesAndPins,
            _ => Self::All,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::FavoritesAndPins => "favorites_and_pins",
        }
    }
}

/// A kind of channel or program, as apps offer views of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Sports,
    News,
    Kids,
    Movies,
}

/// Words of a group's name that make it a kind: whole words, or the start
/// of a word ("Sports", "Kids", "Films").
const GROUP_WORDS: &[(Kind, &[&str])] = &[
    (
        Kind::Sports,
        &[
            "sport",
            "football",
            "soccer",
            "nfl",
            "nba",
            "nhl",
            "mlb",
            "ufc",
            "ppv",
            "cricket",
            "rugby",
            "tennis",
            "golf",
            "boxing",
            "racing",
            "motorsport",
            "f1",
        ],
    ),
    (Kind::News, &["news"]),
    (Kind::Kids, &["kid", "child", "cartoon", "junior", "infantil", "kinder"]),
    (Kind::Movies, &["movie", "film", "cinema", "kino", "cine"]),
];

/// What a program's category says of its kind, as `LIKE` patterns: guides
/// write categories freely ("Movie / Drama", "Sports event", "Children").
const MOVIE_PATTERNS: &[&str] = &["%movie%", "%film%"];
const NEWS_PATTERNS: &[&str] = &["%news%"];
const KIDS_PATTERNS: &[&str] = &["%child%", "%kids%", "%animat%", "%cartoon%"];
const SPORTS_PATTERNS: &[&str] = &[
    "%sport%",
    "%football%",
    "%soccer%",
    "%baseball%",
    "%basketball%",
    "%hockey%",
    "%cricket%",
    "%rugby%",
    "%tennis%",
    "%golf%",
];

impl Kind {
    /// The kind of a group named `name`, by its words.
    pub fn of_group(name: &str) -> Option<Self> {
        let lower = name.to_lowercase();
        let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        GROUP_WORDS
            .iter()
            .find(|(_, stems)| words.iter().any(|w| stems.iter().any(|s| w.starts_with(s))))
            .map(|(kind, _)| *kind)
    }

    fn patterns(self) -> &'static [&'static str] {
        match self {
            Self::Sports => SPORTS_PATTERNS,
            Self::News => NEWS_PATTERNS,
            Self::Kids => KIDS_PATTERNS,
            Self::Movies => MOVIE_PATTERNS,
        }
    }

    /// Whether a program's categories say it's of this kind.
    fn of_categories(self, categories: &[String]) -> bool {
        categories.iter().any(|c| {
            let c = c.to_lowercase();
            self.patterns().iter().any(|p| c.contains(p.trim_matches('%')))
        })
    }
}

/// Asking for a page of an app's channels.
#[derive(Debug, Clone, Default)]
pub struct AppChannelQuery {
    /// Only the profile's Favorites and pinned groups (the setting).
    pub chosen_only: bool,
    /// Only its Favorites (`Some(true)`), or only the rest (`Some(false)`).
    pub favorites: Option<bool>,
    /// Its Favorites first.
    pub favorites_first: bool,
    /// Only channels in groups of these kinds; empty for every kind.
    pub kinds: Vec<Kind>,
    pub offset: u32,
    /// At most [`APP_CHANNELS_AT_MOST`].
    pub limit: u32,
    /// Only channels whose name has this in it, in lower case, or whose
    /// number it is.
    pub search: Option<String>,
}

/// A channel, as an app lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChannel {
    pub id: Uuid,
    pub name: String,
    pub number: Option<String>,
    pub group: Option<Uuid>,
    pub favorite: bool,
    /// Every feed of it missing or offline.
    pub offline: bool,
    /// The logo's address, `None` without one: for a tag naming the logo,
    /// the same before and after it's fetched; never to be sent as it is
    /// (it can be the provider's).
    pub logo: Option<String>,
}

/// A page of an app's channels.
#[derive(Debug, Clone)]
pub struct AppChannelPage {
    pub items: Vec<AppChannel>,
    /// The channels in the list, all told.
    pub total: i64,
}

/// A program, as an app lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProgram {
    pub channel: Uuid,
    pub channel_name: String,
    pub channel_number: Option<String>,
    /// The channel's logo's version, as [`AppChannel::logo`].
    pub channel_logo: Option<String>,
    /// In ms since 1970.
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub year: Option<i64>,
    pub new: bool,
    pub live: bool,
    pub rating: Option<String>,
    /// Episodes of a series, from its numbers or ids, unless a movie.
    pub series: bool,
    pub movie: bool,
    pub news: bool,
    pub kids: bool,
    pub sports: bool,
    /// The catalog's work it's of (an episode or a movie), where matching
    /// found one.
    pub work: Option<Uuid>,
}

/// A page of programs.
#[derive(Debug, Clone)]
pub struct AppProgramPage {
    pub items: Vec<AppProgram>,
    pub total: i64,
}

/// Kinds a program must be (`Some(true)`), or not be (`Some(false)`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProgramKinds {
    pub movie: Option<bool>,
    pub series: Option<bool>,
    pub news: Option<bool>,
    pub kids: Option<bool>,
    pub sports: Option<bool>,
}

/// Asking for programs: of these channels, in a window of time.
#[derive(Debug, Clone, Default)]
pub struct ProgramQuery {
    /// The channels, at most [`APP_CHANNELS_AT_MOST`] (the rest are left
    /// out); those the profile doesn't see are left out too.
    pub channels: Vec<Uuid>,
    /// Bounds on its start and its end, in ms since 1970.
    pub min_start: Option<i64>,
    pub max_start: Option<i64>,
    pub min_end: Option<i64>,
    pub max_end: Option<i64>,
    /// On now, or not.
    pub airing: Option<bool>,
    /// Ended already, or not.
    pub aired: Option<bool>,
    pub kinds: ProgramKinds,
    /// In the channels' order, then by start; else by start, then in the
    /// channels' order.
    pub by_channel: bool,
    /// Not counted: the total is those up to this page's last, which
    /// spares counting a large guide for an app that doesn't ask.
    pub uncounted: bool,
    pub offset: u32,
    /// At most [`APP_PROGRAMS_AT_MOST`].
    pub limit: u32,
    /// Only programs whose title has this in it, in lower case.
    pub search: Option<String>,
}

/// Ids as SQLite's `hex()` writes them, as JSON, for `json_each`.
fn hex_json(ids: &[Uuid]) -> String {
    let hex: Vec<String> = ids.iter().map(|g| g.simple().to_string().to_uppercase()).collect();
    serde_json::to_string(&hex).unwrap_or_else(|_| "[]".into())
}

fn patterns_json(patterns: &[&str]) -> String {
    serde_json::to_string(patterns).unwrap_or_else(|_| "[]".into())
}

fn i64_of(n: u32) -> i64 {
    i64::from(n)
}

impl Live {
    /// The groups of `kinds`, shown, by their names.
    async fn groups_of_kinds(&self, kinds: &[Kind]) -> Result<Vec<Uuid>, LiveError> {
        let rows = sqlx::query!(r#"SELECT id AS "id: Uuid", name FROM live_groups WHERE hidden = 0"#)
            .fetch_all(self.0.db.read())
            .await?;
        Ok(rows
            .into_iter()
            .filter(|g| Kind::of_group(&g.name).is_some_and(|k| kinds.contains(&k)))
            .map(|g| g.id)
            .collect())
    }

    /// A page of the channels `seeing` sees, as an app lists them: by
    /// Group order, its Favorites first where asked.
    pub async fn app_channels(&self, seeing: &Seeing, query: &AppChannelQuery) -> Result<AppChannelPage, LiveError> {
        let groups = seeing.groups_json();
        let kinds =
            if query.kinds.is_empty() { None } else { Some(hex_json(&self.groups_of_kinds(&query.kinds).await?)) };
        // Chosen only: Favorites, and the groups the web client starts on
        // (its pins of groups it still sees, else the start-here groups).
        let chosen = if query.chosen_only { Some(hex_json(&self.start_for(seeing).await?.groups)) } else { None };
        let (favorites, first) = (query.favorites, query.favorites_first);
        let limit = i64_of(query.limit.clamp(1, APP_CHANNELS_AT_MOST));
        let offset = i64_of(query.offset);
        let rows = sqlx::query!(
            r#"SELECT c.id AS "id: Uuid", c.name, c.number, c.group_id AS "group_id: Uuid", c.offline,
                      c.logo_url AS "logo?: String",
                      EXISTS (SELECT 1 FROM live_favorites f WHERE f.profile_id = ?1 AND f.channel_id = c.id)
                          AS "favorite!: bool"
               FROM live_channels c
               WHERE c.shown = 1
                 AND (?2 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?2)))
                 AND (?3 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?3)))
                 AND (?4 IS NULL OR (c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)) = ?4)
                 AND (?5 IS NULL
                      OR c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)
                      OR hex(c.group_id) IN (SELECT value FROM json_each(?5)))
                 AND (?9 IS NULL OR instr(lower(c.name), ?9) > 0 OR c.number = ?9)
               ORDER BY CASE WHEN ?6 = 1
                             AND c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)
                        THEN 0 ELSE 1 END, c.rank
               LIMIT ?7 OFFSET ?8"#,
            seeing.profile,
            groups,
            kinds,
            favorites,
            chosen,
            first,
            limit,
            offset,
            query.search
        )
        .fetch_all(self.0.db.read())
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM live_channels c
               WHERE c.shown = 1
                 AND (?2 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?2)))
                 AND (?3 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?3)))
                 AND (?4 IS NULL OR (c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)) = ?4)
                 AND (?5 IS NULL
                      OR c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)
                      OR hex(c.group_id) IN (SELECT value FROM json_each(?5)))
                 AND (?6 IS NULL OR instr(lower(c.name), ?6) > 0 OR c.number = ?6)"#,
            seeing.profile,
            groups,
            kinds,
            favorites,
            chosen,
            query.search
        )
        .fetch_one(self.0.db.read())
        .await?;
        let items = rows
            .into_iter()
            .map(|c| AppChannel {
                id: c.id,
                name: c.name,
                number: c.number,
                group: c.group_id,
                favorite: c.favorite,
                offline: c.offline != 0,
                logo: c.logo,
            })
            .collect();
        Ok(AppChannelPage { items, total })
    }

    /// Channel `id`, if `seeing` sees it.
    pub async fn app_channel(&self, seeing: &Seeing, id: Uuid) -> Result<Option<AppChannel>, LiveError> {
        let row = sqlx::query!(
            r#"SELECT c.id AS "id: Uuid", c.name, c.number, c.group_id AS "group_id: Uuid", c.offline, c.shown,
                      c.logo_url AS "logo?: String",
                      EXISTS (SELECT 1 FROM live_favorites f WHERE f.profile_id = ?2 AND f.channel_id = c.id)
                          AS "favorite!: bool"
               FROM live_channels c WHERE c.id = ?1"#,
            id,
            seeing.profile
        )
        .fetch_optional(self.0.db.read())
        .await?;
        Ok(row.filter(|c| c.shown != 0 && seeing.sees(c.group_id)).map(|c| AppChannel {
            id: c.id,
            name: c.name,
            number: c.number,
            group: c.group_id,
            favorite: c.favorite,
            offline: c.offline != 0,
            logo: c.logo,
        }))
    }

    /// Whether `id` is a channel shown, seen by a profile or not.
    pub async fn is_channel(&self, id: Uuid) -> Result<bool, LiveError> {
        let found =
            sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM live_channels WHERE id = ?1 AND shown = 1"#, id)
                .fetch_optional(self.0.db.read())
                .await?;
        Ok(found.is_some())
    }

    /// The program on each of `channels` at `at` (ms since 1970), by
    /// channel; channels without one are left out.
    pub async fn programs_at(&self, channels: &[Uuid], at: i64) -> Result<HashMap<Uuid, AppProgram>, LiveError> {
        if channels.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = hex_json(channels);
        let rows = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", c.name AS channel_name, c.number AS channel_number,
                      c.logo_url AS "channel_logo?: String",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.new, p.live, p.rating, p.series_id, p.episode_id, p.work_id AS "work: Uuid"
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id IN (SELECT unhex(value) FROM json_each(?1)) AND p.start <= ?2 AND p.stop > ?2
               ORDER BY p.start"#,
            ids,
            at
        )
        .fetch_all(self.0.db.read())
        .await?;
        let mut out = HashMap::new();
        for r in rows {
            let categories: Vec<String> = serde_json::from_str(&r.categories).unwrap_or_default();
            let numbered = r.season.is_some() || r.episode.is_some() || r.series_id.is_some() || r.episode_id.is_some();
            let program = program(Row {
                channel: r.channel,
                channel_name: r.channel_name,
                channel_number: r.channel_number,
                channel_logo: r.channel_logo,
                start: r.start,
                stop: r.stop,
                title: r.title,
                subtitle: r.subtitle,
                description: r.description,
                categories,
                season: r.season,
                episode: r.episode,
                year: r.year,
                new: r.new != 0,
                live: r.live != 0,
                rating: r.rating,
                numbered,
                work: r.work,
            });
            // The latest to start, where a guide's programs overlap.
            out.insert(program.channel, program);
        }
        Ok(out)
    }

    /// Programs of the channels `seeing` sees, by `query`.
    pub async fn app_programs(&self, seeing: &Seeing, query: &ProgramQuery) -> Result<AppProgramPage, LiveError> {
        let channels: Vec<Uuid> = query.channels.iter().copied().take(APP_CHANNELS_AT_MOST as usize).collect();
        if channels.is_empty() {
            return Ok(AppProgramPage { items: Vec::new(), total: 0 });
        }
        let ids = hex_json(&channels);
        let groups = seeing.groups_json();
        let now = self.now();
        let (airing, aired) = (query.airing, query.aired);
        let kinds = query.kinds;
        let (movies, news, kids, sports) = (
            patterns_json(MOVIE_PATTERNS),
            patterns_json(NEWS_PATTERNS),
            patterns_json(KIDS_PATTERNS),
            patterns_json(SPORTS_PATTERNS),
        );
        let by_channel = query.by_channel;
        let limit = i64_of(query.limit.clamp(1, APP_PROGRAMS_AT_MOST));
        let offset = i64_of(query.offset);
        let rows = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", c.name AS channel_name, c.number AS channel_number,
                      c.logo_url AS "channel_logo?: String",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.new, p.live, p.rating, p.series_id, p.episode_id, p.work_id AS "work: Uuid"
               FROM json_each(?1) j
               JOIN live_channels c ON c.id = unhex(j.value)
               JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1
                 AND (?2 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?2)))
                 AND (?3 IS NULL OR p.start >= ?3) AND (?4 IS NULL OR p.start <= ?4)
                 AND (?5 IS NULL OR p.stop >= ?5) AND (?6 IS NULL OR p.stop <= ?6)
                 AND (?7 IS NULL OR (p.start <= ?8 AND p.stop > ?8) = ?7)
                 AND (?9 IS NULL OR (p.stop <= ?8) = ?9)
                 AND (?10 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?11) b
                                             WHERE lower(a.value) LIKE b.value) = ?10)
                 AND (?12 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?13) b
                                             WHERE lower(a.value) LIKE b.value) = ?12)
                 AND (?14 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?15) b
                                             WHERE lower(a.value) LIKE b.value) = ?14)
                 AND (?16 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?17) b
                                             WHERE lower(a.value) LIKE b.value) = ?16)
                 AND (?18 IS NULL OR ((p.season IS NOT NULL OR p.episode IS NOT NULL OR p.series_id IS NOT NULL
                                       OR p.episode_id IS NOT NULL)
                                      AND NOT EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?11) b
                                                      WHERE lower(a.value) LIKE b.value)) = ?18)
                 AND (?22 IS NULL OR instr(lower(p.title), ?22) > 0)
               ORDER BY CASE WHEN ?19 = 1 THEN j.key ELSE 0 END, p.start, j.key
               LIMIT ?20 OFFSET ?21"#,
            ids,
            groups,
            query.min_start,
            query.max_start,
            query.min_end,
            query.max_end,
            airing,
            now,
            aired,
            kinds.movie,
            movies,
            kinds.news,
            news,
            kinds.kids,
            kids,
            kinds.sports,
            sports,
            kinds.series,
            by_channel,
            limit,
            offset,
            query.search
        )
        .fetch_all(self.0.db.read())
        .await?;
        let total = if query.uncounted {
            None
        } else {
            Some(
                sqlx::query_scalar!(
                    r#"SELECT COUNT(*) AS "n!: i64"
               FROM json_each(?1) j
               JOIN live_channels c ON c.id = unhex(j.value)
               JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1
                 AND (?2 IS NULL OR hex(c.group_id) IN (SELECT value FROM json_each(?2)))
                 AND (?3 IS NULL OR p.start >= ?3) AND (?4 IS NULL OR p.start <= ?4)
                 AND (?5 IS NULL OR p.stop >= ?5) AND (?6 IS NULL OR p.stop <= ?6)
                 AND (?7 IS NULL OR (p.start <= ?8 AND p.stop > ?8) = ?7)
                 AND (?9 IS NULL OR (p.stop <= ?8) = ?9)
                 AND (?10 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?11) b
                                             WHERE lower(a.value) LIKE b.value) = ?10)
                 AND (?12 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?13) b
                                             WHERE lower(a.value) LIKE b.value) = ?12)
                 AND (?14 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?15) b
                                             WHERE lower(a.value) LIKE b.value) = ?14)
                 AND (?16 IS NULL OR EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?17) b
                                             WHERE lower(a.value) LIKE b.value) = ?16)
                 AND (?18 IS NULL OR ((p.season IS NOT NULL OR p.episode IS NOT NULL OR p.series_id IS NOT NULL
                                       OR p.episode_id IS NOT NULL)
                                      AND NOT EXISTS (SELECT 1 FROM json_each(p.categories) a, json_each(?11) b
                                                      WHERE lower(a.value) LIKE b.value)) = ?18)
                 AND (?19 IS NULL OR instr(lower(p.title), ?19) > 0)"#,
                    ids,
                    groups,
                    query.min_start,
                    query.max_start,
                    query.min_end,
                    query.max_end,
                    airing,
                    now,
                    aired,
                    kinds.movie,
                    movies,
                    kinds.news,
                    news,
                    kinds.kids,
                    kids,
                    kinds.sports,
                    sports,
                    kinds.series,
                    query.search
                )
                .fetch_one(self.0.db.read())
                .await?,
            )
        };
        let items: Vec<AppProgram> = rows
            .into_iter()
            .map(|r| {
                let categories: Vec<String> = serde_json::from_str(&r.categories).unwrap_or_default();
                let numbered =
                    r.season.is_some() || r.episode.is_some() || r.series_id.is_some() || r.episode_id.is_some();
                program(Row {
                    channel: r.channel,
                    channel_name: r.channel_name,
                    channel_number: r.channel_number,
                    channel_logo: r.channel_logo,
                    start: r.start,
                    stop: r.stop,
                    title: r.title,
                    subtitle: r.subtitle,
                    description: r.description,
                    categories,
                    season: r.season,
                    episode: r.episode,
                    year: r.year,
                    new: r.new != 0,
                    live: r.live != 0,
                    rating: r.rating,
                    numbered,
                    work: r.work,
                })
            })
            .collect();
        let total = total.unwrap_or_else(|| i64_of(query.offset) + i64::try_from(items.len()).unwrap_or(i64::MAX));
        Ok(AppProgramPage { items, total })
    }

    /// The program on `channel` starting at `start`, if `seeing` sees the
    /// channel.
    pub async fn app_program(
        &self,
        seeing: &Seeing,
        channel: Uuid,
        start: i64,
    ) -> Result<Option<AppProgram>, LiveError> {
        let row = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", c.name AS channel_name, c.number AS channel_number,
                      c.logo_url AS "channel_logo?: String", c.shown,
                      c.group_id AS "group_id: Uuid",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.new, p.live, p.rating, p.series_id, p.episode_id, p.work_id AS "work: Uuid"
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id = ?1 AND p.start = ?2"#,
            channel,
            start
        )
        .fetch_optional(self.0.db.read())
        .await?;
        Ok(row.filter(|r| r.shown != 0 && seeing.sees(r.group_id)).map(|r| {
            let categories: Vec<String> = serde_json::from_str(&r.categories).unwrap_or_default();
            let numbered = r.season.is_some() || r.episode.is_some() || r.series_id.is_some() || r.episode_id.is_some();
            program(Row {
                channel: r.channel,
                channel_name: r.channel_name,
                channel_number: r.channel_number,
                channel_logo: r.channel_logo,
                start: r.start,
                stop: r.stop,
                title: r.title,
                subtitle: r.subtitle,
                description: r.description,
                categories,
                season: r.season,
                episode: r.episode,
                year: r.year,
                new: r.new != 0,
                live: r.live != 0,
                rating: r.rating,
                numbered,
                work: r.work,
            })
        }))
    }
}

/// A program's row, read.
struct Row {
    channel: Uuid,
    channel_name: String,
    channel_number: Option<String>,
    channel_logo: Option<String>,
    start: i64,
    stop: i64,
    title: String,
    subtitle: Option<String>,
    description: Option<String>,
    categories: Vec<String>,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    new: bool,
    live: bool,
    rating: Option<String>,
    /// It has a series' or an episode's numbers or ids.
    numbered: bool,
    work: Option<Uuid>,
}

fn program(r: Row) -> AppProgram {
    let movie = Kind::Movies.of_categories(&r.categories);
    AppProgram {
        series: r.numbered && !movie,
        movie,
        news: Kind::News.of_categories(&r.categories),
        kids: Kind::Kids.of_categories(&r.categories),
        sports: Kind::Sports.of_categories(&r.categories),
        channel: r.channel,
        channel_name: r.channel_name,
        channel_number: r.channel_number,
        channel_logo: r.channel_logo,
        start: r.start,
        stop: r.stop,
        title: r.title,
        subtitle: r.subtitle,
        description: r.description,
        categories: r.categories,
        season: r.season,
        episode: r.episode,
        year: r.year,
        new: r.new,
        live: r.live,
        rating: r.rating,
        work: r.work,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_groups_kind_is_read_from_its_name() {
        assert_eq!(Kind::of_group("Sport"), Some(Kind::Sports));
        assert_eq!(Kind::of_group("Sports HD"), Some(Kind::Sports));
        assert_eq!(Kind::of_group("NFL Game Pass"), Some(Kind::Sports));
        assert_eq!(Kind::of_group("News"), Some(Kind::News));
        assert_eq!(Kind::of_group("Kids"), Some(Kind::Kids));
        assert_eq!(Kind::of_group("Children's"), Some(Kind::Kids));
        assert_eq!(Kind::of_group("Movies"), Some(Kind::Movies));
        assert_eq!(Kind::of_group("Films 4K"), Some(Kind::Movies));
        assert_eq!(Kind::of_group("Entertainment"), None);
        assert_eq!(Kind::of_group("Documentaries"), None);
        assert_eq!(Kind::of_group(""), None);
    }

    #[test]
    fn a_programs_kind_is_read_from_its_categories() {
        let of = |c: &[&str]| c.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(Kind::Movies.of_categories(&of(&["Movie / Drama"])));
        assert!(Kind::Sports.of_categories(&of(&["Sports event"])));
        assert!(Kind::Kids.of_categories(&of(&["Children"])));
        assert!(Kind::News.of_categories(&of(&["News"])));
        assert!(!Kind::News.of_categories(&of(&["Drama"])));
    }

    #[test]
    fn the_setting_is_read_and_written_by_name() {
        for setting in [AppChannels::All, AppChannels::FavoritesAndPins] {
            assert_eq!(AppChannels::named(setting.as_str()), setting);
        }
        assert_eq!(AppChannels::named("something else"), AppChannels::All);
    }
}
