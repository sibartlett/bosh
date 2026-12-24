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

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
    /// The kinds of a group named `name`, by its words: every kind that
    /// matches ("Kids Movies" is Kids and Movies), none for most groups.
    pub fn of_group(name: &str) -> Vec<Self> {
        let lower = catalog::alike(name);
        let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        GROUP_WORDS
            .iter()
            .filter(|(_, stems)| words.iter().any(|w| stems.iter().any(|s| w.starts_with(s))))
            .map(|(kind, _)| *kind)
            .collect()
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
    pub fn of_categories(self, categories: &[String]) -> bool {
        categories.iter().any(|c| {
            let c = c.to_lowercase();
            self.patterns().iter().any(|p| c.contains(p.trim_matches('%')))
        })
    }
}

/// How long the channels shown are held before they're read again, though
/// a rebuild of the channels forgets them at once.
const SHOWN_HELD_FOR_MS: i64 = 60_000;

/// The ids of the channels shown, as last read, and when; forgotten by
/// each rebuild of the channels (the only change to which are shown), and
/// read again after [`SHOWN_HELD_FOR_MS`] in any case.
#[derive(Default)]
pub(crate) struct ShownChannels {
    /// When they were read (ms since 1970), and their ids.
    held: Mutex<Option<(i64, Arc<HashSet<Uuid>>)>>,
    /// Raised by each rebuild, so a read begun before one isn't kept.
    generation: AtomicU64,
    /// One read at a time: those asking meanwhile wait for it.
    reading: tokio::sync::Mutex<()>,
}

impl ShownChannels {
    fn fresh(&self, now: i64) -> Option<Arc<HashSet<Uuid>>> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.as_ref()
            .filter(|(at, _)| (*at..at.saturating_add(SHOWN_HELD_FOR_MS)).contains(&now))
            .map(|(_, ids)| Arc::clone(ids))
    }

    /// Keeps `ids`, read when the generation was `read`, unless a rebuild
    /// came since.
    fn keep(&self, read: u64, ids: Arc<HashSet<Uuid>>, now: i64) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if self.generation.load(Ordering::SeqCst) == read {
            *held = Some((now, ids));
        }
    }

    /// Forgets the channels held: they've just been rebuilt.
    pub(crate) fn forget(&self) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        self.generation.fetch_add(1, Ordering::SeqCst);
        *held = None;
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
    /// Only channels with a logo.
    pub with_logo: bool,
    /// All but these.
    pub except: Vec<Uuid>,
}

/// A channel, as an app lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChannel {
    pub id: Uuid,
    /// Its name cleaned of its region (live.md#channels-and-feeds), with
    /// the region after it, "BBC 1 HD (UK)", when another channel has the
    /// name from another region: apps show no region of their own.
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
    /// As [`AppChannel::name`].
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
    /// The guide's series id, where it gives one: what a series rule made
    /// from it records by (live.md#recordings).
    pub series_id: Option<String>,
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

/// The windows of start a guide page is read within, narrowest first, the
/// last the query's own: a query by start with no near end to it (as
/// Swiftfin's Programs tab asks, with none) is read for the next hours
/// first, then days, then all, so a page filled early doesn't sort the
/// whole guide of 500 channels. A page in the channels' order, a search
/// (its few matches seldom fill a page), and programs on now or over
/// (which start before now) are read at once.
fn start_windows(query: &ProgramQuery, now: i64) -> Vec<Option<i64>> {
    const SPANS_MS: [i64; 2] = [6 * 3_600_000, 2 * 86_400_000];
    let mut windows = Vec::with_capacity(SPANS_MS.len() + 1);
    let started = query.airing == Some(true) || query.aired == Some(true);
    if !query.by_channel && !started && query.search.is_none() {
        let from = query.min_start.map_or(now, |m| m.max(now));
        // Those ending by then start before it.
        let max = match (query.max_start, query.max_end) {
            (Some(start), Some(end)) => Some(start.min(end)),
            (start, end) => start.or(end),
        };
        for span in SPANS_MS {
            let bound = from.saturating_add(span);
            if max.is_none_or(|max| bound < max) {
                windows.push(Some(bound));
            }
        }
    }
    windows.push(query.max_start);
    windows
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
            .filter(|g| Kind::of_group(&g.name).iter().any(|k| kinds.contains(k)))
            .map(|g| g.id)
            .collect())
    }

    /// A page of the channels `seeing` sees, as an app lists them: by
    /// Group order, its Favorites first where asked.
    pub async fn app_channels(&self, seeing: &Seeing, query: &AppChannelQuery) -> Result<AppChannelPage, LiveError> {
        let groups = seeing.groups_json();
        let kinds = if query.kinds.is_empty() {
            None
        } else {
            Some(catalog::ids_json(&self.groups_of_kinds(&query.kinds).await?))
        };
        // Chosen only: Favorites, and the groups the web client starts on
        // (its pins of groups it still sees, else the start-here groups).
        let chosen =
            if query.chosen_only { Some(catalog::ids_json(&self.start_for(seeing).await?.groups)) } else { None };
        let (favorites, first) = (query.favorites, query.favorites_first);
        let except = catalog::ids_json(&query.except);
        let limit = i64_of(query.limit.clamp(1, APP_CHANNELS_AT_MOST));
        let offset = i64_of(query.offset);
        let rows = sqlx::query!(
            r#"SELECT c.id AS "id: Uuid",
                      CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END AS "name!: String",
                      c.number, c.group_id AS "group_id: Uuid", c.offline,
                      c.logo_url AS "logo?: String",
                      EXISTS (SELECT 1 FROM live_favorites f WHERE f.profile_id = ?1 AND f.channel_id = c.id)
                          AS "favorite!: bool"
               FROM live_channels c
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?3)))
                 AND (?4 IS NULL OR (c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)) = ?4)
                 AND (?5 IS NULL
                      OR c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)
                      OR c.group_id IN (SELECT unhex(value) FROM json_each(?5)))
                 AND (?9 IS NULL OR instr(c.search_name, ?9) > 0 OR c.number = ?9)
                 AND (?10 = 0 OR c.logo_url IS NOT NULL)
                 AND c.id NOT IN (SELECT unhex(value) FROM json_each(?11))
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
            query.search,
            query.with_logo,
            except
        )
        .fetch_all(self.0.db.read())
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM live_channels c
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?3)))
                 AND (?4 IS NULL OR (c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)) = ?4)
                 AND (?5 IS NULL
                      OR c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1)
                      OR c.group_id IN (SELECT unhex(value) FROM json_each(?5)))
                 AND (?6 IS NULL OR instr(c.search_name, ?6) > 0 OR c.number = ?6)
                 AND (?7 = 0 OR c.logo_url IS NOT NULL)
                 AND c.id NOT IN (SELECT unhex(value) FROM json_each(?8))"#,
            seeing.profile,
            groups,
            kinds,
            favorites,
            chosen,
            query.search,
            query.with_logo,
            except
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
            r#"SELECT c.id AS "id: Uuid",
                      CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END AS "name!: String",
                      c.number, c.group_id AS "group_id: Uuid", c.offline, c.shown,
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
    /// Held in memory ([`ShownChannels`]), so asking costs a read only
    /// now and then: the Jellyfin-compatible API asks of every film's
    /// picture and play.
    pub async fn is_channel(&self, id: Uuid) -> Result<bool, LiveError> {
        let shown = &self.0.shown;
        let now = self.now();
        if let Some(ids) = shown.fresh(now) {
            return Ok(ids.contains(&id));
        }
        let _one = shown.reading.lock().await;
        let now = self.now();
        if let Some(ids) = shown.fresh(now) {
            return Ok(ids.contains(&id));
        }
        let read = shown.generation.load(Ordering::SeqCst);
        let rows = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM live_channels WHERE shown = 1"#)
            .fetch_all(self.0.db.read())
            .await?;
        let ids: Arc<HashSet<Uuid>> = Arc::new(rows.into_iter().collect());
        shown.keep(read, Arc::clone(&ids), now);
        Ok(ids.contains(&id))
    }

    /// The program on each of `channels` at `at` (ms since 1970), by
    /// channel; channels without one are left out.
    pub async fn programs_at(&self, channels: &[Uuid], at: i64) -> Result<HashMap<Uuid, AppProgram>, LiveError> {
        if channels.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = catalog::ids_json(channels);
        let rows = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS "channel_name!: String", c.number AS channel_number,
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
                series_id: r.series_id.filter(|s| !s.is_empty()),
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
        let ids = catalog::ids_json(&channels);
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
        let windows = start_windows(query, now);
        let mut rows = Vec::new();
        for (at, max_start) in windows.iter().copied().enumerate() {
            rows = sqlx::query!(
                r#"SELECT c.id AS "channel: Uuid", CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS "channel_name!: String", c.number AS channel_number,
                      c.logo_url AS "channel_logo?: String",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.new, p.live, p.rating, p.series_id, p.episode_id, p.work_id AS "work: Uuid"
               FROM json_each(?1) j
               JOIN live_channels c ON c.id = unhex(j.value)
               JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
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
                 AND (?22 IS NULL OR instr(p.search_title, ?22) > 0)
               ORDER BY CASE WHEN ?19 = 1 THEN j.key ELSE 0 END, p.start, j.key
               LIMIT ?20 OFFSET ?21"#,
                ids,
                groups,
                query.min_start,
                max_start,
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
            // A full page within a window is the page: what starts later
            // comes after it.
            if i64::try_from(rows.len()).unwrap_or(i64::MAX) >= limit || at + 1 == windows.len() {
                break;
            }
        }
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
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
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
                 AND (?19 IS NULL OR instr(p.search_title, ?19) > 0)"#,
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
                    series_id: r.series_id.filter(|s| !s.is_empty()),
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
            r#"SELECT c.id AS "channel: Uuid", CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS "channel_name!: String", c.number AS channel_number,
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
                series_id: r.series_id.filter(|s| !s.is_empty()),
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
    series_id: Option<String>,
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
        series_id: r.series_id,
        work: r.work,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_groups_kind_is_read_from_its_name() {
        assert_eq!(Kind::of_group("Sport"), [Kind::Sports]);
        assert_eq!(Kind::of_group("Sports HD"), [Kind::Sports]);
        assert_eq!(Kind::of_group("NFL Game Pass"), [Kind::Sports]);
        assert_eq!(Kind::of_group("News"), [Kind::News]);
        assert_eq!(Kind::of_group("Kids"), [Kind::Kids]);
        assert_eq!(Kind::of_group("Children's"), [Kind::Kids]);
        assert_eq!(Kind::of_group("Movies"), [Kind::Movies]);
        assert_eq!(Kind::of_group("Films 4K"), [Kind::Movies]);
        assert!(Kind::of_group("Entertainment").is_empty());
        assert!(Kind::of_group("Documentaries").is_empty());
        assert!(Kind::of_group("").is_empty());
        // Every kind a group's name has.
        assert_eq!(Kind::of_group("Kids Movies"), [Kind::Kids, Kind::Movies]);
        assert_eq!(Kind::of_group("Sports News"), [Kind::Sports, Kind::News]);
    }

    #[test]
    fn a_guide_page_by_start_is_read_in_widening_windows() {
        const HOUR: i64 = 3_600_000;
        let now = 1_000 * HOUR;
        let query = ProgramQuery::default();
        assert_eq!(start_windows(&query, now), [Some(now + 6 * HOUR), Some(now + 48 * HOUR), None]);
        // From where it asks to start, if later.
        let later = ProgramQuery { min_start: Some(now + HOUR), ..ProgramQuery::default() };
        assert_eq!(start_windows(&later, now), [Some(now + 7 * HOUR), Some(now + 49 * HOUR), None]);
        // Within its own end.
        let ending = ProgramQuery { max_start: Some(now + 12 * HOUR), ..ProgramQuery::default() };
        assert_eq!(start_windows(&ending, now), [Some(now + 6 * HOUR), Some(now + 12 * HOUR)]);
        let near = ProgramQuery { max_start: Some(now + HOUR), ..ProgramQuery::default() };
        assert_eq!(start_windows(&near, now), [Some(now + HOUR)]);
        let ended = ProgramQuery { max_end: Some(now + 12 * HOUR), ..ProgramQuery::default() };
        assert_eq!(start_windows(&ended, now), [Some(now + 6 * HOUR), None]);
        // In the channels' order, searched, on now or over: at once.
        let by_channel = ProgramQuery { by_channel: true, ..ProgramQuery::default() };
        assert_eq!(start_windows(&by_channel, now), [None]);
        let searched = ProgramQuery { search: Some("news".into()), ..ProgramQuery::default() };
        assert_eq!(start_windows(&searched, now), [None]);
        let airing = ProgramQuery { airing: Some(true), ..ProgramQuery::default() };
        assert_eq!(start_windows(&airing, now), [None]);
        let aired = ProgramQuery { aired: Some(true), ..ProgramQuery::default() };
        assert_eq!(start_windows(&aired, now), [None]);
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
