//! What the apps of other servers' APIs list of Live TV: Jellyfin's apps
//! (jellyfin.md#live-tv). Their channel list, paged by offset, in Group
//! order (favorites first where asked), only of channels shown to the
//! profile; the program on now on a page of channels; and the guide asked
//! for by channels and a window of time, filtered by kind, for at most
//! [`APP_CHANNELS_AT_MOST`] channels at a time, or listed or searched on every
//! channel listed.
//!
//! Many of those apps load the whole channel list into their guide and
//! have no groups to choose from, so which channels they list is a setting
//! ([`AppChannels`]); and a channel's kind (sports, news, kids, movies),
//! which they offer as views, is its group's, read from its name.
//!
//! As everywhere else, hidden channels and groups, and groups the
//! profile's limits keep from it, are never read.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::names::number_key;
use crate::view::Seeing;
use crate::{Live, LiveError, RECENT_FOR};

/// The most channels a page of an app's channel list holds, and the most
/// channels a guide is read for at once.
pub const APP_CHANNELS_AT_MOST: u32 = 500;
/// The most channels one answer holds, in a list like any other of items:
/// Roku's app asks for its guide's channels in one.
pub const APP_LISTED_AT_MOST: u32 = 2_000;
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

/// A sort, and whether it's descending.
pub type Sorted<T> = (T, bool);

/// What an app sorts channels by. One with nothing to sort by is before any
/// with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelSort {
    /// Its number, then its name, as [`NameBounds::keep_channel`] has them.
    Number,
    Name,
    /// When the profile last watched it, as far back as Recently watched
    /// goes.
    Watched,
    /// The profile's Favorites after the rest.
    Favorite,
    /// When the server first had it.
    Created,
    /// A shuffle, the same for the same number.
    Random(u64),
}

/// What an app sorts programs by. One with nothing to sort by is before any
/// with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramSort {
    Start,
    /// Its title, as [`catalog::sort_title`] has it.
    Title,
    /// When it was first shown, or its year where the guide says no more.
    Released,
    Year,
    Length,
    Season,
    Episode,
}

impl ProgramSort {
    /// As the guide's query has it.
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Title => "title",
            Self::Released => "released",
            Self::Year => "year",
            Self::Length => "length",
            Self::Season => "season",
            Self::Episode => "episode",
        }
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
    /// At most [`APP_LISTED_AT_MOST`]; 0 only counts them.
    pub limit: u32,
    /// Only channels whose name has this in it, in lower case, or whose
    /// number it is.
    pub search: Option<String>,
    /// Only channels with a logo.
    pub with_logo: bool,
    /// All but these.
    pub except: Vec<Uuid>,
    /// Only channels these keep ([`NameBounds::keep_channel`]).
    pub names: NameBounds,
    /// Sorted by each of these in turn, in place of `favorites_first`; what's
    /// alike, and all of them with none, in Group order.
    pub sorts: Vec<Sorted<ChannelSort>>,
}

/// Where a sort name starts, and the names it's before or from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameBounds {
    pub starts_with: Option<String>,
    pub before: Option<String>,
    pub from: Option<String>,
}

impl NameBounds {
    /// Whether what sorts by `name` is within them, all as names are
    /// compared.
    pub fn keep(&self, name: &str) -> bool {
        self.starts_with.as_ref().is_none_or(|s| name.starts_with(s))
            && self.before.as_ref().is_none_or(|b| name < b.as_str())
            && self.from.as_ref().is_none_or(|f| name >= f.as_str())
    }

    /// Whether a channel of this number and name is within them, as asked,
    /// by its number first, then its name, as Jellyfin's sort names have a
    /// channel (`LiveTvChannel.CreateSortName`): 1 finds channels 1, 1.5
    /// and 12, and a letter comes after every channel with a number and
    /// starts none.
    pub fn keep_channel(&self, number: Option<&str>, name: &str) -> bool {
        let bound = |value: &str| wide(value).unwrap_or_else(|| catalog::alike(value));
        let number = number.unwrap_or_default();
        let place = place_of(number, name);
        self.starts_with
            .as_ref()
            .is_none_or(|starts| catalog::alike(&format!("{number}-{name}")).starts_with(&catalog::alike(starts)))
            && self.before.as_ref().is_none_or(|before| place < bound(before))
            && self.from.as_ref().is_none_or(|from| place >= bound(from))
    }
}

/// A channel's number as wide as any, so they compare as numbers do.
fn wide(number: &str) -> Option<String> {
    number_key(Some(number)).map(|key| format!("{key:013}"))
}

/// Where a channel of this number and name is among the others by both.
fn place_of(number: &str, name: &str) -> String {
    catalog::alike(&format!("{}-{name}", wide(number).as_deref().unwrap_or(number)))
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

/// A channel read, with what only sorts it.
struct Found {
    channel: AppChannel,
    created: i64,
    watched: Option<i64>,
}

fn sort_channels(channels: &mut [Found], sort: ChannelSort, descending: bool) {
    match sort {
        ChannelSort::Number => {
            sort_by_key(channels, descending, |c| {
                place_of(c.channel.number.as_deref().unwrap_or_default(), &c.channel.name)
            });
        }
        ChannelSort::Name => sort_by_key(channels, descending, |c| catalog::alike(&c.channel.name)),
        ChannelSort::Watched => sort_by_key(channels, descending, |c| c.watched),
        ChannelSort::Favorite => sort_by_key(channels, descending, |c| c.channel.favorite),
        ChannelSort::Created => sort_by_key(channels, descending, |c| c.created),
        ChannelSort::Random(seed) => sort_by_key(channels, descending, |c| {
            let mut hasher = DefaultHasher::new();
            (seed, c.channel.id).hash(&mut hasher);
            hasher.finish()
        }),
    }
}

/// Sorts by `key`, what's alike in the order it was in, either way.
fn sort_by_key<K: Ord>(channels: &mut [Found], descending: bool, key: impl Fn(&Found) -> K) {
    if descending {
        channels.sort_by_cached_key(|c| Reverse(key(c)));
    } else {
        channels.sort_by_cached_key(key);
    }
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

/// The channels programs are asked for of.
#[derive(Debug, Clone)]
pub enum ProgramChannels {
    /// These, at most [`APP_CHANNELS_AT_MOST`] (the rest are left out);
    /// those the profile doesn't see are left out too.
    Named(Vec<Uuid>),
    /// Every one the profile is listed, its Favorites first, then in Group
    /// order: for a list or a search of the whole lineup.
    Listed {
        /// As [`AppChannelQuery::chosen_only`].
        chosen_only: bool,
    },
}

impl Default for ProgramChannels {
    fn default() -> Self {
        Self::Named(Vec::new())
    }
}

/// Asking for programs: of these channels, in a window of time.
#[derive(Debug, Clone, Default)]
pub struct ProgramQuery {
    pub channels: ProgramChannels,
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
    /// At most [`APP_PROGRAMS_AT_MOST`]; 0 only counts them.
    pub limit: u32,
    /// Only programs whose title has this in it, in lower case.
    pub search: Option<String>,
    /// Only programs whose title, as [`catalog::sort_title`] has it, is
    /// within these.
    pub names: NameBounds,
    /// Sorted by the first two of these; what's alike, and all of them with
    /// none, as `by_channel` says.
    pub sorts: Vec<Sorted<ProgramSort>>,
}

/// The windows of start a guide page is read within, narrowest first, the
/// last the query's own: a query by start with no near end to it (as
/// Swiftfin's Programs tab asks, with none) is read for the next hours
/// first, then days, then all, so a page filled early doesn't sort the
/// whole guide of 500 channels, or of a whole lineup. A page in another
/// order, a search, or names starting with or before one (its few matches
/// seldom fill a page), and programs on now or over (which start before now)
/// are read at once.
fn start_windows(query: &ProgramQuery, now: i64) -> Vec<Option<i64>> {
    const SPANS_MS: [i64; 2] = [6 * 3_600_000, 2 * 86_400_000];
    let mut windows = Vec::with_capacity(SPANS_MS.len() + 1);
    let started = query.airing == Some(true) || query.aired == Some(true);
    let searched = query.search.is_some() || query.names.starts_with.is_some() || query.names.before.is_some();
    let by_start = match query.sorts.first() {
        Some(first) => *first == (ProgramSort::Start, false),
        None => !query.by_channel,
    };
    if by_start && !started && !searched {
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

/// Patterns for the guide's queries, which look for them in a program's
/// categories as they're kept, all in one JSON text: each is a word's part,
/// so it's in the text where it's in a category, and unpacking the
/// categories of every program took twice as long.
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

    /// Where only its Favorites and pinned groups are listed, those groups:
    /// the ones the web client starts on (its pins of groups it still sees,
    /// else the start-here groups).
    async fn chosen_groups(&self, seeing: &Seeing, chosen_only: bool) -> Result<Option<String>, LiveError> {
        Ok(if chosen_only { Some(catalog::ids_json(&self.start_for(seeing).await?.groups)) } else { None })
    }

    /// A page of the channels `seeing` sees, as an app lists them: by
    /// Group order, its Favorites first where asked, or by its sorts.
    pub async fn app_channels(&self, seeing: &Seeing, query: &AppChannelQuery) -> Result<AppChannelPage, LiveError> {
        let groups = seeing.groups_json();
        let kinds = if query.kinds.is_empty() {
            None
        } else {
            Some(catalog::ids_json(&self.groups_of_kinds(&query.kinds).await?))
        };
        let chosen = self.chosen_groups(seeing, query.chosen_only).await?;
        let (favorites, first) = (query.favorites, query.favorites_first);
        let except = catalog::ids_json(&query.except);
        let since = self.now() - RECENT_FOR;
        let limit = query.limit.min(APP_LISTED_AT_MOST);
        // By their names or sorted, the lineup is read whole (no limit), and
        // paged here.
        let whole = query.names != NameBounds::default() || !query.sorts.is_empty();
        let (read, skipped) = if whole { (-1, 0) } else { (i64_of(limit), i64_of(query.offset)) };
        let rows = sqlx::query!(
            r#"SELECT c.id AS "id: Uuid",
                      CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END AS "name!: String",
                      c.number, c.group_id AS "group_id: Uuid", c.offline,
                      c.logo_url AS "logo?: String",
                      EXISTS (SELECT 1 FROM live_favorites f WHERE f.profile_id = ?1 AND f.channel_id = c.id)
                          AS "favorite!: bool",
                      c.created,
                      (SELECT r.watched FROM live_recent r
                       WHERE r.profile_id = ?1 AND r.channel_id = c.id AND r.watched > ?12)
                          AS "watched?: i64"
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
            read,
            skipped,
            query.search,
            query.with_logo,
            except,
            since
        )
        .fetch_all(self.0.db.read())
        .await?;
        let mut found: Vec<Found> = rows
            .into_iter()
            .map(|c| Found {
                created: c.created,
                watched: c.watched,
                channel: AppChannel {
                    id: c.id,
                    name: c.name,
                    number: c.number,
                    group: c.group_id,
                    favorite: c.favorite,
                    offline: c.offline != 0,
                    logo: c.logo,
                },
            })
            .collect();
        if whole {
            found.retain(|c| query.names.keep_channel(c.channel.number.as_deref(), &c.channel.name));
            // By the last first: each keeps the order of what it finds alike.
            for (sort, descending) in query.sorts.iter().rev() {
                sort_channels(&mut found, *sort, *descending);
            }
            let total = i64::try_from(found.len()).unwrap_or(i64::MAX);
            let page = found.into_iter().skip(query.offset as usize).take(limit as usize);
            return Ok(AppChannelPage { items: page.map(|c| c.channel).collect(), total });
        }
        let items = found.into_iter().map(|c| c.channel).collect();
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
        // Those named, or else the lineup's, which the query itself reads.
        let (ids, chosen) = match &query.channels {
            ProgramChannels::Named(named) if named.is_empty() => {
                return Ok(AppProgramPage { items: Vec::new(), total: 0 });
            }
            ProgramChannels::Named(named) => {
                (Some(catalog::ids_json(named.iter().take(APP_CHANNELS_AT_MOST as usize))), None)
            }
            ProgramChannels::Listed { chosen_only } => (None, self.chosen_groups(seeing, *chosen_only).await?),
        };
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
        let limit = i64_of(query.limit.min(APP_PROGRAMS_AT_MOST));
        // One not asked for has no direction, so the query skips it.
        let mut sorts = query.sorts.iter().map(|(sort, descending)| (sort.as_str(), *descending));
        let (sort, descending) = sorts.next().unzip();
        let (then, then_descending) = sorts.next().unzip();
        let offset = i64_of(query.offset);
        let windows = start_windows(query, now);
        let mut rows = Vec::new();
        for (at, max_start) in windows.iter().copied().enumerate() {
            rows = sqlx::query!(
                r#"WITH asked (id, place) AS (
                      SELECT unhex(value), key FROM json_each(?1)
                      UNION ALL
                      -- Every channel listed, its Favorites first, where none is named.
                      SELECT l.id, l.rank + CASE WHEN f.channel_id IS NULL THEN 1000000000000 ELSE 0 END
                      FROM live_channels l
                      LEFT JOIN live_favorites f ON f.profile_id = ?23 AND f.channel_id = l.id
                      WHERE ?1 IS NULL AND l.shown = 1
                        AND (?24 IS NULL OR f.channel_id IS NOT NULL
                             OR l.group_id IN (SELECT unhex(value) FROM json_each(?24))))
               SELECT channel AS "channel!: Uuid", channel_name AS "channel_name!: String",
                      channel_number AS "channel_number?: String", channel_logo AS "channel_logo?: String",
                      start AS "start!: i64", stop AS "stop!: i64", title AS "title!: String",
                      subtitle AS "subtitle?: String", description AS "description?: String",
                      categories AS "categories!: String", season AS "season?: i64", episode AS "episode?: i64",
                      year AS "year?: i64", new AS "new!: bool", live AS "live!: bool", rating AS "rating?: String",
                      series_id AS "series_id?: String", episode_id AS "episode_id?: String", work AS "work?: Uuid"
               FROM (SELECT *, CASE ?28 WHEN 'start' THEN start WHEN 'title' THEN sort_title
                                        WHEN 'released' THEN released WHEN 'year' THEN year
                                        WHEN 'length' THEN length WHEN 'season' THEN season
                                        WHEN 'episode' THEN episode END AS one,
                               CASE ?30 WHEN 'start' THEN start WHEN 'title' THEN sort_title
                                        WHEN 'released' THEN released WHEN 'year' THEN year
                                        WHEN 'length' THEN length WHEN 'season' THEN season
                                        WHEN 'episode' THEN episode END AS two
               FROM (SELECT c.id AS channel, CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS channel_name, c.number AS channel_number, c.logo_url AS channel_logo,
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.new, p.live, p.rating, p.series_id, p.episode_id, p.work_id AS work,
                      COALESCE(p.original_air_date, CAST(p.year AS TEXT)) AS released, p.stop - p.start AS length, j.place,
                      -- As `catalog::sort_title` has it.
                      (SELECT CASE WHEN title GLOB 'the *' THEN ltrim(substr(title, 5))
                                   WHEN title GLOB 'a *' THEN ltrim(substr(title, 3))
                                   WHEN title GLOB 'an *' THEN ltrim(substr(title, 4))
                                   ELSE title END
                       FROM (SELECT trim(p.search_title) AS title)) AS sort_title
               FROM asked j
               CROSS JOIN live_channels c ON c.id = j.id
               CROSS JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR p.start >= ?3)
                 -- Bounded so, only the window is read of each channel's guide.
                 AND p.start <= COALESCE(?4, 9223372036854775807)
                 AND (?5 IS NULL OR p.stop >= ?5) AND (?6 IS NULL OR p.stop <= ?6)
                 AND (?7 IS NULL OR (p.start <= ?8 AND p.stop > ?8) = ?7)
                 AND (?9 IS NULL OR (p.stop <= ?8) = ?9)
                 AND (?10 IS NULL OR EXISTS (SELECT 1 FROM json_each(?11) WHERE p.categories LIKE value) = ?10)
                 AND (?12 IS NULL OR EXISTS (SELECT 1 FROM json_each(?13) WHERE p.categories LIKE value) = ?12)
                 AND (?14 IS NULL OR EXISTS (SELECT 1 FROM json_each(?15) WHERE p.categories LIKE value) = ?14)
                 AND (?16 IS NULL OR EXISTS (SELECT 1 FROM json_each(?17) WHERE p.categories LIKE value) = ?16)
                 AND (?18 IS NULL OR ((p.season IS NOT NULL OR p.episode IS NOT NULL OR p.series_id IS NOT NULL
                                       OR p.episode_id IS NOT NULL)
                                      AND NOT EXISTS (SELECT 1 FROM json_each(?11) WHERE p.categories LIKE value)) = ?18)
                 AND (?22 IS NULL OR instr(p.search_title, ?22) > 0)
                 -- What it starts with is in it: cheaper, and leaves few to sort below.
                 AND (?25 IS NULL OR instr(p.search_title, ?25) > 0))
               WHERE COALESCE(?25, ?26, ?27) IS NULL
                  OR ((?25 IS NULL OR substr(sort_title, 1, length(?25)) = ?25)
                      AND (?26 IS NULL OR sort_title < ?26) AND (?27 IS NULL OR sort_title >= ?27)))
               ORDER BY CASE WHEN ?29 = 0 THEN one END, CASE WHEN ?29 = 1 THEN one END DESC,
                        CASE WHEN ?31 = 0 THEN two END, CASE WHEN ?31 = 1 THEN two END DESC,
                        CASE WHEN ?19 = 1 THEN place ELSE 0 END, start, place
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
                query.search,
                seeing.profile,
                chosen,
                query.names.starts_with,
                query.names.before,
                query.names.from,
                sort,
                descending,
                then,
                then_descending
            )
            .fetch_all(self.0.db.read())
            .await?;
            // A full page within a window is the page: what starts later
            // comes after it.
            if i64::try_from(rows.len()).unwrap_or(i64::MAX) >= limit || at + 1 == windows.len() {
                break;
            }
        }
        // A page that isn't full ends the list, which needs no counting.
        let read = i64::try_from(rows.len()).unwrap_or(i64::MAX);
        let ends = read < limit && (read > 0 || offset == 0);
        let total = if query.uncounted || ends {
            None
        } else {
            Some(
                sqlx::query_scalar!(
                    r#"WITH asked (id) AS (
                      SELECT unhex(value) FROM json_each(?1)
                      UNION ALL
                      -- Every channel listed, where none is named.
                      SELECT l.id FROM live_channels l
                      LEFT JOIN live_favorites f ON f.profile_id = ?20 AND f.channel_id = l.id
                      WHERE ?1 IS NULL AND l.shown = 1
                        AND (?21 IS NULL OR f.channel_id IS NOT NULL
                             OR l.group_id IN (SELECT unhex(value) FROM json_each(?21))))
               SELECT COUNT(*) AS "n!: i64"
               FROM asked j
               CROSS JOIN live_channels c ON c.id = j.id
               CROSS JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR p.start >= ?3) AND (?4 IS NULL OR p.start <= ?4)
                 AND (?5 IS NULL OR p.stop >= ?5) AND (?6 IS NULL OR p.stop <= ?6)
                 AND (?7 IS NULL OR (p.start <= ?8 AND p.stop > ?8) = ?7)
                 AND (?9 IS NULL OR (p.stop <= ?8) = ?9)
                 AND (?10 IS NULL OR EXISTS (SELECT 1 FROM json_each(?11) WHERE p.categories LIKE value) = ?10)
                 AND (?12 IS NULL OR EXISTS (SELECT 1 FROM json_each(?13) WHERE p.categories LIKE value) = ?12)
                 AND (?14 IS NULL OR EXISTS (SELECT 1 FROM json_each(?15) WHERE p.categories LIKE value) = ?14)
                 AND (?16 IS NULL OR EXISTS (SELECT 1 FROM json_each(?17) WHERE p.categories LIKE value) = ?16)
                 AND (?18 IS NULL OR ((p.season IS NOT NULL OR p.episode IS NOT NULL OR p.series_id IS NOT NULL
                                       OR p.episode_id IS NOT NULL)
                                      AND NOT EXISTS (SELECT 1 FROM json_each(?11) WHERE p.categories LIKE value)) = ?18)
                 AND (?19 IS NULL OR instr(p.search_title, ?19) > 0)
                 -- What it starts with is in it: cheaper, and leaves few to sort below.
                 AND (?22 IS NULL OR instr(p.search_title, ?22) > 0)
                 AND (COALESCE(?22, ?23, ?24) IS NULL
                      OR (SELECT (?22 IS NULL OR substr(name, 1, length(?22)) = ?22)
                                 AND (?23 IS NULL OR name < ?23) AND (?24 IS NULL OR name >= ?24)
                          -- As `catalog::sort_title` has it.
                          FROM (SELECT CASE WHEN title GLOB 'the *' THEN ltrim(substr(title, 5))
                                            WHEN title GLOB 'a *' THEN ltrim(substr(title, 3))
                                            WHEN title GLOB 'an *' THEN ltrim(substr(title, 4))
                                            ELSE title END AS name
                                FROM (SELECT trim(p.search_title) AS title))))"#,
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
                    query.search,
                    seeing.profile,
                    chosen,
                    query.names.starts_with,
                    query.names.before,
                    query.names.from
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
                    new: r.new,
                    live: r.live,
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
    fn a_channels_place_is_its_number_then_its_name() {
        let starts = |v: &str| NameBounds { starts_with: Some(v.into()), ..NameBounds::default() };
        let before = |v: &str| NameBounds { before: Some(v.into()), ..NameBounds::default() };
        let from = |v: &str| NameBounds { from: Some(v.into()), ..NameBounds::default() };
        for (names, number, kept) in [
            (starts("7"), Some("7"), true),
            (starts("7"), Some("7.1"), true),
            (starts("7"), Some("71"), true),
            (starts("7"), Some("17"), false),
            (starts("7.1"), Some("7.1"), true),
            (starts("b"), Some("7"), false),
            // By the number, not by its digits.
            (before("20"), Some("7"), true),
            (before("20"), Some("20"), false),
            (from("20"), Some("7"), false),
            (from("20"), Some("20"), true),
            (from("7.1"), Some("7"), false),
            (from("20"), Some("100"), true),
            (before("A"), Some("100"), true),
            (from("A"), Some("100"), false),
            // With no number, before every one with one, as in Jellyfin.
            (starts("b"), None, false),
            (before("1"), None, true),
            (from("1"), None, false),
            (NameBounds::default(), None, true),
        ] {
            assert_eq!(names.keep_channel(number, "BBC One"), kept, "{names:?}: {number:?}");
        }
    }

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
        let named = |names: NameBounds| start_windows(&ProgramQuery { names, ..ProgramQuery::default() }, now).len();
        assert_eq!(named(NameBounds { starts_with: Some("b".into()), ..NameBounds::default() }), 1);
        assert_eq!(named(NameBounds { before: Some("a".into()), ..NameBounds::default() }), 1, "the few digits start");
        assert_eq!(named(NameBounds { from: Some("a".into()), ..NameBounds::default() }), 3, "most of the guide");
        let airing = ProgramQuery { airing: Some(true), ..ProgramQuery::default() };
        assert_eq!(start_windows(&airing, now), [None]);
        let sorted = |sorts: &[Sorted<ProgramSort>]| {
            start_windows(&ProgramQuery { sorts: sorts.to_vec(), ..ProgramQuery::default() }, now).len()
        };
        assert_eq!(sorted(&[(ProgramSort::Start, false), (ProgramSort::Title, true)]), 3, "by when they start");
        assert_eq!(sorted(&[(ProgramSort::Start, true)]), 1, "from the last to start");
        assert_eq!(sorted(&[(ProgramSort::Title, false)]), 1, "by title");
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
