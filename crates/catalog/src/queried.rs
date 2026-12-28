//! Works as a query asks for them, across the libraries a profile sees or
//! some of them: of the kinds asked for, kept to those with any of the
//! genres, labels, years, age ratings, people, studios, audio or subtitle
//! languages asked for, by name, and sorted and paged, all in the query,
//! with access checked in it too (catalog.md#access). The filters there
//! are to choose from in the same scope, and works like a work
//! (catalog.md#more-like-this).
//!
//! Movies, shows and episodes with a copy here, and the seasons of a list
//! that holds their shows ([`Catalog::works_within`]): other seasons, and
//! episodes that aren't here, are a show's to list ([`crate::EpisodesOf`]).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{Sqlite, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, TypeInfo, ValueRef};
use unicode_normalization::char::is_combining_mark;
use uuid::Uuid;

use crate::ids_json;
use crate::{Access, Catalog, CatalogError};

/// The most works one query answers with.
pub const QUERIED_AT_MOST: u32 = 100_000;
/// The most further sorts a query takes ([`WorksQuery::then`]).
pub const THEN_AT_MOST: usize = 3;
/// The most works like a work.
pub const LIKE_AT_MOST: u32 = 60;

/// What works are sorted by. Ties go by a query's further sorts
/// ([`WorksQuery::then`]), then sort title, then id.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorksSort {
    /// By sort title; an episode, by its show's, then its place in it.
    #[default]
    Name,
    Year,
    /// Its release or first air date, else its year.
    Released,
    /// When a show's newest episode here that's out was released; others,
    /// and a show with none dated, have none.
    LatestEpisode,
    /// When it arrived in a library seen: a show's newest episode.
    Added,
    /// The providers' audience rating.
    AudienceRating,
    /// The critics' rating.
    CriticRating,
    /// Its longest copy's length, of those in the libraries asked for, else
    /// its expected runtime.
    Runtime,
    /// How many times the profile watched it (a show or a season, its
    /// episodes).
    TimesWatched,
    /// When the profile last watched or played it (a show or a season, any
    /// episode).
    LastPlayed,
    /// The count or date (100 ns ticks) an app reads, including direct
    /// imports. Without an import, folders sort by their visible episodes.
    ItemPlayCount,
    ItemDatePlayed,
    /// Watched first, ascending: those not watched (a show or a season,
    /// until every episode here is).
    Watched,
    /// Its age rating's age, unrated first.
    AgeRating,
    /// Its age rating's age (the age a limit reads it as), unrated last
    /// either way: a smart rule's "content rating".
    RatingAge,
    /// Its first studio by name.
    Studio,
    /// Shows and seasons after movies and episodes, ascending, as Jellyfin's `IsFolder`
    /// has them (folders last).
    Folders,
    /// In the profile's My List.
    Listed,
    /// An episode's season, then its number.
    Place,
    /// By how near one of its names is to [`WorksQuery::search`]: the whole
    /// name, its start, a word of it onwards (every word but the last
    /// whole), then the rest; and at each, movies and shows before seasons
    /// and episodes (catalog.md#search). A double file's episode by its
    /// second's names too. All alike without a search; a season, whose names
    /// aren't in the index, is found only as its title is written, and comes
    /// last: [`crate::found_by`] and [`crate::nearest_key`] are for those.
    Nearest,
    /// In no order: by id, for the caller to shuffle, never paged.
    Random,
}

impl WorksSort {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Year => "year",
            Self::Released => "released",
            Self::LatestEpisode => "latest_episode",
            Self::Added => "added",
            Self::AudienceRating => "audience",
            Self::CriticRating => "critic",
            Self::Runtime => "runtime",
            Self::TimesWatched => "times",
            Self::LastPlayed => "played_at",
            Self::ItemPlayCount => "item_count",
            Self::ItemDatePlayed => "item_date",
            Self::Watched => "watched",
            Self::AgeRating => "age",
            Self::RatingAge => "rating_age",
            Self::Studio => "studio",
            Self::Folders => "folders",
            Self::Listed => "listed",
            Self::Place => "place",
            Self::Nearest => "nearest",
            Self::Random => "random",
        }
    }
}

/// A value a list is sorted by, as SQLite holds it: what a page's place
/// keeps, so the next page starts after it (api.md#listings). A real is
/// kept by its bits, so it reads back exactly.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SortKey {
    #[serde(rename = "n")]
    Null,
    #[serde(rename = "i")]
    Int(i64),
    #[serde(rename = "r")]
    Real(u64),
    #[serde(rename = "t")]
    Text(String),
}

impl SortKey {
    pub fn real(value: f64) -> Self {
        Self::Real(value.to_bits())
    }

    /// The order SQLite sorts values in: none first, then numbers, then
    /// text (by its bytes).
    pub fn sql_cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let rank = |key: &Self| match key {
            Self::Null => 0,
            Self::Int(_) | Self::Real(_) => 1,
            Self::Text(_) => 2,
        };
        let number = |key: &Self| match key {
            Self::Int(n) => *n as f64,
            Self::Real(bits) => f64::from_bits(*bits),
            _ => 0.0,
        };
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => a.as_bytes().cmp(b.as_bytes()),
            (a, b) if rank(a) == 1 && rank(b) == 1 => number(a).partial_cmp(&number(b)).unwrap_or(Ordering::Equal),
            (a, b) => rank(a).cmp(&rank(b)),
        }
    }

    /// The parts a query binds it as: which it is, and its value as each.
    pub(crate) fn binds(key: Option<&Self>) -> (Option<&'static str>, Option<i64>, Option<f64>, Option<String>) {
        match key {
            None => (None, None, None, None),
            Some(Self::Null) => (Some("n"), None, None, None),
            Some(Self::Int(n)) => (Some("i"), Some(*n), None, None),
            Some(Self::Real(bits)) => (Some("r"), None, Some(f64::from_bits(*bits)), None),
            Some(Self::Text(text)) => (Some("t"), None, None, Some(text.clone())),
        }
    }
}

impl sqlx::Type<Sqlite> for SortKey {
    fn type_info() -> SqliteTypeInfo {
        <String as sqlx::Type<Sqlite>>::type_info()
    }

    fn compatible(_: &SqliteTypeInfo) -> bool {
        true
    }
}

impl<'r> Decode<'r, Sqlite> for SortKey {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        if value.is_null() {
            return Ok(Self::Null);
        }
        let kind = value.type_info().name().to_owned();
        Ok(match kind.as_str() {
            "INTEGER" | "BOOLEAN" => Self::Int(<i64 as Decode<Sqlite>>::decode(value)?),
            "REAL" => Self::real(<f64 as Decode<Sqlite>>::decode(value)?),
            _ => Self::Text(<String as Decode<Sqlite>>::decode(value)?),
        })
    }
}

/// Where a page of works starts: after the work with this sort key, sort
/// title and id, in the query's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorksAfter {
    pub key: SortKey,
    pub sort_title: String,
    pub id: Uuid,
}

/// What a query keeps. Each list keeps works with any of its values, and
/// an empty list keeps everything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorksQuery {
    /// `movie`, `show`, `season` and `episode`; others are left out.
    pub kinds: Vec<String>,
    /// Only works in these libraries; `None` for every one seen.
    pub libraries: Option<Vec<Uuid>>,
    /// Credited in it (a show's own credits, an episode's own): someone of
    /// each group.
    pub people: Vec<Vec<Uuid>>,
    /// Of these studios, these genres, with these labels: on it, or on an
    /// episode's show. Studios and genres are in groups, each kept to
    /// works with one of its names, so a genre asked for twice (by name
    /// and by id) keeps what has both.
    pub studios: Vec<Vec<String>>,
    pub genres: Vec<Vec<String>>,
    pub labels: Vec<String>,
    /// Public sidecar tags. A query matches any requested tag or label.
    pub tags: Vec<String>,
    pub years: Vec<i64>,
    /// Age ratings as written (`PG-13`): an episode's own, else its show's.
    pub ratings: Vec<String>,
    /// Languages of its tracks, as its files tag them, in a copy in a
    /// library seen: a show's, any episode's. Of its subtitle files too, as
    /// their names give them. Compared as written (`en` isn't `eng`), in
    /// lower case; one without a region finds every region's (`pt`,
    /// `pt-BR`), and one of a group's by its first two parts, the hyphen
    /// after them (`zh-yue-`): [`crate::language::every_code`] gives them.
    pub audio_languages: Vec<String>,
    pub subtitle_languages: Vec<String>,
    /// By sort title, in lower case: starting with, before, and from.
    pub name_starts_with: Option<String>,
    pub name_before: Option<String>,
    pub name_from: Option<String>,
    /// Never these.
    pub except: Vec<Uuid>,
    /// Only these, when it's some: works asked for by id, which the
    /// filters then keep or leave out.
    pub only: Option<Vec<Uuid>>,
    /// Episodes with no copy here too, as a list may hold one whose file is
    /// gone.
    pub without_copies: bool,
    /// In its title, sort title or original title, in lower case; or each
    /// of its words starting a word of one of its names, as search finds
    /// them (any case, any accents).
    pub search: Option<String>,
    /// The profile whose watch state the sorts by it read.
    pub profile: Option<Uuid>,
    pub sort: WorksSort,
    pub descending: bool,
    /// What those alike by `sort` are sorted by, in turn, each with whether
    /// it's descending: the first [`THEN_AT_MOST`] of them, never
    /// [`WorksSort::Random`]. Not with `after`, whose place has one key.
    pub then: Vec<(WorksSort, bool)>,
    pub offset: u32,
    /// At most this many; [`QUERIED_AT_MOST`] at most.
    pub limit: u32,
    /// Only those after this one, in the order asked (keyset paging, never
    /// with [`WorksSort::Random`]).
    pub after: Option<WorksAfter>,
    /// Only the first this many in the order asked, the rest as if not
    /// found (a rule's limit): `total` counts no more.
    pub at_most: Option<u32>,
    /// When shows and seasons came, as the profile sees them in `libraries`,
    /// of those a rule read already ([`Catalog::shows_arrived`]); the rest
    /// are read when they're sorted by it.
    pub arrived: HashMap<Uuid, Option<i64>>,
}

/// A work a query found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queried {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    /// A library seen that it's in, of those asked for.
    pub library: Option<Uuid>,
    /// What it's sorted by, for a page's place ([`WorksAfter`]).
    pub key: SortKey,
}

impl Queried {
    /// Where a page that ends with it ends.
    pub fn place(&self) -> WorksAfter {
        WorksAfter { key: self.key.clone(), sort_title: self.sort_title.clone(), id: self.id }
    }
}

/// A page of what a query found, and how many it found in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueriedPage {
    pub items: Vec<Queried>,
    pub total: i64,
}

/// What a query's works can be filtered by, each by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryFilters {
    pub genres: Vec<String>,
    pub labels: Vec<String>,
    /// Public sidecar tags. A query matches any requested tag or label.
    pub tags: Vec<String>,
    pub years: Vec<i64>,
    pub ratings: Vec<String>,
    pub audio_languages: Vec<String>,
    pub subtitle_languages: Vec<String>,
}

/// A list bound to a query: NULL for none, which keeps everything.
fn list_json<T: Clone + Into<serde_json::Value>>(values: &[T]) -> Option<String> {
    (!values.is_empty()).then(|| serde_json::Value::from(values.to_vec()).to_string())
}

impl Catalog {
    /// Where each of `works` (movies, shows, seasons and episodes `access`
    /// sees, in `libraries` when it's some, an episode with no copy too) is in `sort`, either way, for `profile`, as listings
    /// sort them: its key (a show's watch counts by its episodes the
    /// profile sees), then its sort title and id. Others are left out.
    pub async fn sort_keys(
        &self,
        access: &Access,
        profile: Uuid,
        works: &[Uuid],
        (sort, descending): (WorksSort, bool),
        libraries: Option<Vec<Uuid>>,
    ) -> Result<HashMap<Uuid, WorksAfter>, CatalogError> {
        let mut keys = HashMap::with_capacity(works.len());
        for chunk in works.chunks(QUERIED_AT_MOST as usize) {
            let query = WorksQuery {
                kinds: ["movie", "show", "season", "episode"].map(str::to_owned).to_vec(),
                libraries: libraries.clone(),
                only: Some(chunk.to_vec()),
                without_copies: true,
                profile: Some(profile),
                sort,
                // A key can be the direction's: unrated content ratings
                // come last either way.
                descending,
                limit: u32::try_from(chunk.len()).unwrap_or(QUERIED_AT_MOST),
                ..WorksQuery::default()
            };
            keys.extend(self.query_works(access, &query).await?.items.into_iter().map(|w| (w.id, w.place())));
        }
        Ok(keys)
    }

    /// When each show and season `query` may find came, as `access` sees
    /// them ([`Catalog::shows_arrived`]), bound to it; none when it isn't
    /// sorted by that, or when their own rows say.
    async fn arrived_seen(&self, access: &Access, query: &WorksQuery) -> Result<Option<String>, CatalogError> {
        let by_arrival = query.sort == WorksSort::Added || query.then.iter().any(|(s, _)| *s == WorksSort::Added);
        let kinds: Vec<&String> = query.kinds.iter().filter(|k| matches!(k.as_str(), "show" | "season")).collect();
        if access.rules().is_empty() || !by_arrival || kinds.is_empty() {
            return Ok(None);
        }
        let mut works = if let Some(only) = &query.only {
            only.clone()
        } else {
            let kinds = serde_json::json!(kinds).to_string();
            sqlx::query_scalar!(
                r#"SELECT w.id AS "id!: Uuid" FROM works w WHERE w.kind IN (SELECT value FROM json_each(?1))"#,
                kinds
            )
            .fetch_all(self.db.read())
            .await?
        };
        let mut arrived = query.arrived.clone();
        works.retain(|work| !arrived.contains_key(work));
        if !works.is_empty() {
            arrived.extend(self.shows_arrived(access, &works, query.libraries.as_deref()).await?);
        }
        let dates = arrived.into_iter().map(|(work, added)| (work.simple().to_string(), added.into()));
        Ok(Some(serde_json::Value::Object(dates.collect()).to_string()))
    }

    /// The works `query` keeps that `access` sees, sorted and paged; with
    /// [`WorksSort::Random`], all of them (up to [`QUERIED_AT_MOST`]) by
    /// id, for the caller to shuffle.
    pub async fn query_works(&self, access: &Access, query: &WorksQuery) -> Result<QueriedPage, CatalogError> {
        // Kept to none, as an emptied rule's is: nothing need be read.
        if query.only.as_ref().is_some_and(Vec::is_empty) {
            return Ok(QueriedPage::default());
        }
        let kinds = serde_json::Value::from(query.kinds.clone()).to_string();
        let scope = query.libraries.as_deref().map(ids_json);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // Where the copies a title's run time is of are: both of those.
        let copies_in = access.and(&Access::new(query.libraries.clone(), Vec::new())).libraries_json();
        let people = (!query.people.is_empty()).then(|| {
            serde_json::Value::Array(
                query
                    .people
                    .iter()
                    .map(|group| group.iter().map(|id| id.simple().to_string()).collect::<Vec<_>>().into())
                    .collect(),
            )
            .to_string()
        });
        let studios = list_json(&query.studios);
        let genres = list_json(&query.genres);
        let labels = list_json(&query.labels);
        let tags = list_json(&query.tags);
        let years = list_json(&query.years);
        let ratings = list_json(&query.ratings);
        let audio = list_json(&query.audio_languages);
        let subtitles = list_json(&query.subtitle_languages);
        let except = (!query.except.is_empty()).then(|| ids_json(&query.except));
        let only = query.only.as_deref().map(ids_json);
        // Each word of the search starting a word of a name, by FTS5; with no
        // word (punctuation alone), an empty phrase, which matches nothing.
        let words = query.search.as_deref().map(crate::search::fold).unwrap_or_default();
        let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\"\""));
        let none = quoted("");
        let matching = if words.is_empty() {
            none.clone()
        } else {
            words.iter().map(|w| format!("{}*", quoted(w))).collect::<Vec<_>>().join(" ")
        };
        // To rank names, the words as one phrase: the whole name, its start,
        // or anywhere in it. The last word may be cut short but for the whole.
        let nearest = query.sort == WorksSort::Nearest || query.then.iter().any(|(s, _)| *s == WorksSort::Nearest);
        let words_typed = words.join(" ");
        let mut phrases = vec![if nearest { quoted(&words_typed) } else { none }];
        // Names kept in fullwidth letters are matched in them too.
        if nearest && query.search.as_deref().is_some_and(crate::search::has_fullwidth) {
            phrases.push(quoted(&crate::search::to_fullwidth(&words_typed)));
        }
        let any = |of: &dyn Fn(&String) -> String| phrases.iter().map(of).collect::<Vec<_>>().join(" OR ");
        let (whole, begun, onwards) =
            (any(&|p| format!("^{p}")), any(&|p| format!("^{p}*")), any(&|p| format!("{p}*")));
        // A name of as many words: how many it has, as FTS5 keeps it, which
        // splits one at its marks (the vowel signs of Hindi or Thai).
        let parts = words.iter().flat_map(|w| w.split(is_combining_mark)).filter(|part| !part.is_empty()).count();
        let as_many = u8::try_from(parts).ok().filter(|n| *n < 128).map(|n| vec![n]);
        let random = query.sort == WorksSort::Random;
        let mut sort = query.sort.code();
        let descending = query.descending;
        let mut then: Vec<(&str, bool)> = query.then.iter().take(THEN_AT_MOST).map(|(s, d)| (s.code(), *d)).collect();
        // Movies and shows alike are by name last anyway: only its way counts.
        let by_name = !query.kinds.iter().any(|k| matches!(k.as_str(), "season" | "episode"));
        let last = then.pop_if(|(sort, _)| by_name && *sort == WorksSort::Name.code());
        let name_descends = last.is_some_and(|(_, descending)| descending);
        // A search's usual order is one sort, not two, which on a large
        // library takes half as long again.
        if query.sort == WorksSort::Nearest && !query.descending && then == [(WorksSort::Name.code(), false)] {
            sort = "nearest_name";
            then.clear();
        }
        let then = (!then.is_empty()).then(|| serde_json::json!(then).to_string());
        // A show's episodes aired by today, for its watch state.
        let today = self.context.today();
        let (offset, limit) = if random {
            (0, i64::from(QUERIED_AT_MOST))
        } else {
            (i64::from(query.offset), i64::from(query.limit.min(QUERIED_AT_MOST)))
        };
        // A rule's own order is never shuffled here: a shuffle is paged by
        // the caller.
        let after = query.after.as_ref().filter(|_| !random);
        let (after_kind, after_int, after_real, after_text) = SortKey::binds(after.map(|a| &a.key));
        let (after_title, after_id) = (after.map(|a| a.sort_title.clone()), after.map(|a| a.id));
        let at_most = query.at_most.map(i64::from);
        let arrived = self.arrived_seen(access, query).await?;
        let run = |offset: i64, limit: i64, after_kind: Option<&'static str>| {
            sqlx::query!(
                r#"WITH sorts AS MATERIALIZED (
                 -- What it's sorted by, in turn.
                 SELECT 0 AS n, ?19 AS sort, ?20 AS descending
                 UNION ALL SELECT key + 1, json_extract(value, '$[0]'), json_extract(value, '$[1]') FROM json_each(?34)),
watched_by AS MATERIALIZED (
                 -- A row when any of them is by watching.
                 SELECT 1 FROM sorts WHERE sort IN ('times', 'played_at', 'item_count', 'item_date', 'watched') AND ?18 IS NOT NULL LIMIT 1),
watch_shows AS (
                 -- The shows a watch sort reads, in the libraries asked for.
                 SELECT sh.id FROM watched_by CROSS JOIN works sh
                 WHERE sh.kind = 'show'
                   AND 'show' IN (SELECT value FROM json_each(?1))
                   AND (?25 IS NULL OR sh.id IN (SELECT unhex(value) FROM json_each(?25)))
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = sh.id
                               AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                               AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?18 AND k.show_id = x.id
      AND (k.libraries IS ?3 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?3 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?3)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?4 AND k.worked_out_on <= ?24
      AND (k.fresh_until IS NULL OR k.fresh_until > ?24)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?24) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MIN(c.part_of IS NULL) OR EXISTS (
               SELECT 1 FROM copies o WHERE o.work_id = w.id
                 AND o.part_of IS NULL
                 AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                 AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                      AND (?3 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                      FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                      WHERE p.copy_id = o.id))
             FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?18 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?18
    WHERE x.episodes IS NULL
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
      AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))),
watch_live AS (
    -- Count both groups in one pass. When any numbered episode counts,
    -- even a NULL last watch comes from that group alone.
    SELECT show_id,
           CASE WHEN MAX(regular) THEN SUM(regular) ELSE SUM(counted) END AS episodes,
           CASE WHEN MAX(regular) THEN SUM(regular AND watched) ELSE SUM(counted AND watched) END AS episodes_watched,
           CASE WHEN MAX(regular) THEN SUM(regular AND file) ELSE SUM(counted AND file) END AS files,
           CASE WHEN MAX(regular) THEN SUM(regular AND file AND watched)
                ELSE SUM(counted AND file AND watched) END AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           CASE WHEN MAX(regular) THEN SUM(CASE WHEN regular AND file THEN times_watched ELSE 0 END)
                ELSE SUM(CASE WHEN counted AND file THEN times_watched ELSE 0 END) END AS times_watched,
           CASE WHEN MAX(regular) THEN MAX(last_watched) FILTER (WHERE regular)
                ELSE MAX(last_watched) FILTER (WHERE counted) END AS last_watched,
           CASE WHEN MAX(regular) THEN MAX(played) FILTER (WHERE regular)
                ELSE MAX(played) FILTER (WHERE counted) END AS last_played,
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM (SELECT *, counted AND numbered AS regular
          FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes))
    GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_lookup WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0),
season_watch AS MATERIALIZED (
                 -- Each season's, by its episodes here that are seen (a double file's by its first).
                 SELECT w.parent_id AS season_id, SUM(IFNULL(st.times_watched, 0)) AS times_watched,
                        NULLIF(MAX(max(IFNULL(st.last_watched, 0),
                                       IFNULL((SELECT MAX(pr.updated) FROM progress pr
                                               WHERE pr.profile_id = +?18 AND pr.work_id = w.id), 0))), 0) AS played_at,
                        MIN(IFNULL(st.watched, 0)) AS watched
                 FROM watched_by CROSS JOIN works n
                 -- By its parent: without the database's statistics, an index on the kind looks as
                 -- good to SQLite, and every episode there is would be read for each season.
                 CROSS JOIN works w ON w.parent_id = n.id AND +w.kind = 'episode'
                 LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?18
                 WHERE n.kind = 'season' AND 'season' IN (SELECT value FROM json_each(?1))
                   AND (?25 IS NULL OR n.id IN (SELECT unhex(value) FROM json_each(?25)))
                   AND (SELECT MIN(c.part_of IS NULL) OR EXISTS (
                       SELECT 1 FROM copies o WHERE o.work_id = w.id
                         AND o.part_of IS NULL
                         AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                              AND (?3 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                              WHERE p.copy_id = o.id))
                     FROM copies c WHERE c.work_id = w.id)
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                               AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                   AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                 GROUP BY w.parent_id),
                 named AS MATERIALIZED (
                 -- How near the names the search finds by their words are: whole, begun by it, from a word on.
                 SELECT sn.id, MIN(t.tier) AS tier FROM (
                     SELECT f.rowid AS name, 0 AS tier FROM search_words f JOIN search_words_docsize d ON d.id = f.rowid
                     WHERE f.search_words MATCH ?36 AND d.sz = +?39
                     UNION ALL SELECT rowid, 1 FROM search_words WHERE search_words MATCH ?37
                     UNION ALL SELECT rowid, 2 FROM search_words WHERE search_words MATCH ?38) t
                 JOIN search_names sn ON sn.rowid = t.name
                 WHERE sn.kind = 'work' GROUP BY sn.id),
                 by_second AS MATERIALIZED (
                 -- A double file's episode by its second's names too.
                 SELECT id, MIN(tier) AS tier FROM (
                     SELECT a.work_id AS id, x.tier FROM copies b
                     CROSS JOIN named x ON x.id = b.work_id
                     -- Seen after the name matched: the hidden ones are read once one has.
                     CROSS JOIN visible_copies v ON v.id = b.id CROSS JOIN copies a ON a.id = b.part_of
                     WHERE b.part_of IS NOT NULL AND a.work_id <> x.id
                       -- In a library asked for, and seen. `tier` is there so
                       -- that only one found is looked at.
                       AND ((?3 IS NULL AND ?2 IS NULL) OR EXISTS (
                           SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                           WHERE p.copy_id = b.id AND x.tier >= 0
                             AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                             AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))))
                       -- In a file the profile may see.
                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = b.part_of OR y.part_of = IFNULL(b.part_of, b.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))))
                 GROUP BY id),
                 arrived AS MATERIALIZED (
                 -- When shows and seasons came, for a profile that may not see every episode.
                 SELECT unhex(key) AS id, value AS added FROM json_each(?41)),
                 found AS MATERIALIZED (
                 -- A row for each sort.
                 SELECT s.n, w.id, w.kind, w.title, w.sort_title, w.year,
                          CASE s.sort
                       WHEN 'year' THEN w.year
                       WHEN 'released' THEN COALESCE(w.date, CAST(w.year AS TEXT))
                       WHEN 'latest_episode' THEN (
                           SELECT MAX(e.date) FROM works e INDEXED BY works_by_root_date
                           WHERE w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode' AND e.date <= ?24
                             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id AND v.copies > 0
                                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                         AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                             AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))))
                       WHEN 'added' THEN CASE WHEN ?41 IS NOT NULL AND w.kind IN ('show', 'season')
                         THEN (SELECT ar.added FROM arrived ar WHERE ar.id = w.id)
                         ELSE (SELECT MAX(v.added) FROM library_works v WHERE v.work_id = w.id
                                 AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))) END
                       WHEN 'audience' THEN w.audience_rating
                       WHEN 'critic' THEN w.critic_rating
                       WHEN 'runtime' THEN COALESCE((SELECT MAX(c.duration) FROM visible_copies c WHERE c.work_id = w.id
                                                              AND (?40 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                                                  JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                                                                  AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?40))))
                                                                  AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))),
                                                    w.runtime)
                       -- A show's by its watch state (catalog.md#a-shows-watch-state), a season's by its episodes';
                       -- others, their own.
                       -- An import overrides both native fields, even when its date is absent.
                       -- Keep the native keys below in milliseconds for smart rules and cursors.
                       WHEN 'item_count' THEN COALESCE(
                         (SELECT COALESCE(st.item_play_count, st.times_watched) FROM work_states st
                          WHERE st.profile_id = +?18 AND st.work_id = w.id
                            AND (w.kind NOT IN ('show', 'season') OR st.item_play_count IS NOT NULL)),
                         ws.times_watched, sw.times_watched, 0)
                       WHEN 'item_date' THEN (
                         SELECT CASE WHEN st.item_play_count IS NOT NULL THEN st.item_date_ticks
                           WHEN w.kind = 'show' THEN NULLIF(max(IFNULL(ws.last_watched, 0), IFNULL(ws.last_played, 0)), 0) * 10000
                           WHEN w.kind = 'season' THEN sw.played_at * 10000
                           WHEN st.watched AND st.last_watched IS NULL THEN NULL
                           ELSE (SELECT MAX(at) FROM (
                             SELECT st.last_watched AS at UNION ALL
                             SELECT MAX(pr.updated) FROM progress pr WHERE pr.profile_id = +?18 AND pr.work_id = w.id
                           )) * 10000 END
                         FROM (SELECT 1) LEFT JOIN work_states st ON st.profile_id = +?18 AND st.work_id = w.id)
                       WHEN 'times' THEN CASE WHEN w.kind = 'show'
                         THEN IFNULL(ws.times_watched, 0)
                         WHEN w.kind = 'season' THEN IFNULL(sw.times_watched, 0)
                         ELSE (SELECT IFNULL(SUM(st.times_watched), 0) FROM work_states st
                               WHERE st.profile_id = +?18 AND st.work_id = w.id) END
                       WHEN 'played_at' THEN CASE WHEN w.kind = 'show'
                         THEN NULLIF(max(IFNULL(ws.last_watched, 0), IFNULL(ws.last_played, 0)), 0)
                         WHEN w.kind = 'season' THEN sw.played_at
                         ELSE NULLIF(max((SELECT IFNULL(MAX(st.last_watched), 0) FROM work_states st
                                          WHERE st.profile_id = +?18 AND st.work_id = w.id),
                                         (SELECT IFNULL(MAX(pr.updated), 0) FROM progress pr
                                          WHERE pr.profile_id = +?18 AND pr.work_id = w.id)), 0) END
                       WHEN 'watched' THEN CASE WHEN w.kind = 'show'
                         THEN IFNULL(ws.files > 0 AND ws.files_watched >= ws.files, 0)
                         WHEN w.kind = 'season' THEN IFNULL(sw.watched, 0)
                         ELSE (SELECT IFNULL(MAX(st.watched), 0) FROM work_states st
                               WHERE st.profile_id = +?18 AND st.work_id = w.id) END
                       WHEN 'age' THEN COALESCE(w.min_age, -1)
                       WHEN 'rating_age' THEN COALESCE(w.min_age, CASE WHEN s.descending THEN -1 ELSE 1000 END)
                       WHEN 'studio' THEN (SELECT MIN(t.value) FROM work_tags t WHERE t.work_id IN (w.id, w.root_id)
                                           AND t.kind = 'studio')
                       WHEN 'folders' THEN w.kind IN ('show', 'season')
                       WHEN 'listed' THEN IFNULL((SELECT st.listed IS NOT NULL FROM work_states st
                                                  WHERE st.profile_id = +?18 AND st.work_id = w.id), 0)
                       WHEN 'place' THEN CASE WHEN w.kind = 'season' THEN w."index" * 1000000
                         ELSE (SELECT s."index" FROM works s WHERE s.id = w.parent_id) * 1000000
                              + IFNULL(w."index", 0) END
                       WHEN 'nearest' THEN min(IFNULL(nm.tier, 3), IFNULL(bs.tier, 3)) * 2 + (w.kind IN ('season', 'episode'))
                       WHEN 'random' THEN NULL
                       -- By name, alone or of what's as near.
                       ELSE CASE WHEN s.sort = 'nearest_name' THEN min(IFNULL(nm.tier, 3), IFNULL(bs.tier, 3)) * 2 + (w.kind IN ('season', 'episode')) ELSE '' END
                         || CASE WHEN w.kind = 'episode' THEN (
                           -- An episode by its show, then its place in the show's run, specials after.
                           SELECT lower(r.sort_title) || char(0) || hex(r.id) || char(0)
                                  || printf('%05d%05d', CASE WHEN IFNULL(s."index", 0) = 0 THEN 99999 ELSE s."index" END,
                                            IFNULL(w."index", 99999)) || IFNULL(w.date, '')
                           FROM works r, works s WHERE r.id = w.root_id AND s.id = w.parent_id)
                         WHEN w.kind = 'season' THEN (
                           -- A season by its show, then its number: Specials first, as a library lists them.
                           SELECT lower(r.sort_title) || char(0) || hex(r.id) || char(0)
                                  || printf('%05d', IFNULL(w."index", 0))
                           FROM works r WHERE r.id = w.root_id)
                         ELSE lower(w.sort_title) END
                     END AS sort_key
                   FROM works w CROSS JOIN sorts s LEFT JOIN named nm ON nm.id = w.id
                        LEFT JOIN by_second bs ON bs.id = w.id
                        -- Once here, not in each sort: the query names nearly as many
                        -- tables, a CTE's again each time it's read, as SQLite allows (1,000).
                        LEFT JOIN watch ws ON ws.show_id = w.id LEFT JOIN season_watch sw ON sw.season_id = w.id
                   WHERE w.kind IN (SELECT value FROM json_each(?1)) AND w.kind IN ('movie', 'show', 'season', 'episode')
                     -- An episode with a copy of its own: a double file's second is its first's.
                     AND (?33 OR w.kind <> 'episode' OR (SELECT MIN(c.part_of IS NULL) OR EXISTS (
                         SELECT 1 FROM copies o WHERE o.work_id = w.id
                           AND o.part_of IS NULL
                           AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                           AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                                AND (?3 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                                FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                                WHERE p.copy_id = o.id))
                       FROM copies c WHERE c.work_id = w.id))
                     AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                 AND (?33 OR w.kind <> 'episode' OR v.copies > 0)
                                 AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                     AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                     -- A double file's episode by its people, its second's too.
                     AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?5) g WHERE NOT EXISTS (
                          SELECT 1 FROM credits c
                          WHERE (c.work_id = w.id
                                 OR (w.kind = 'episode' AND c.work_id IN (SELECT b.work_id FROM copies a
                                                                          JOIN visible_copies b ON b.part_of = a.id
                                                                          WHERE a.work_id = w.id
                                                                            -- In a library asked for, and seen.
                                                                            AND ((?3 IS NULL AND ?2 IS NULL) OR EXISTS (
                                                                                SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                                                                                WHERE p.copy_id = b.id
                                                                                  AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                                                                  AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))))
                                                                            -- In a file the profile may see.
                                                                            AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = b.part_of OR y.part_of = IFNULL(b.part_of, b.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))))))
                          AND c.person_id IN (SELECT unhex(value) FROM json_each(g.value)))))
                     AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) g WHERE NOT EXISTS (
                          SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.root_id) AND t.kind = 'studio'
                          AND t.value IN (SELECT value FROM json_each(g.value)))))
                     AND (?7 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?7) g WHERE NOT EXISTS (
                          SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.root_id) AND t.kind = 'genre'
                          AND t.value IN (SELECT value FROM json_each(g.value)))))
                     AND ((?8 IS NULL AND ?42 IS NULL) OR EXISTS (
                          SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.root_id)
                          AND ((t.kind = 'label' AND t.value IN (SELECT value FROM json_each(?8)))
                            OR (t.kind = 'tag' AND t.value IN (SELECT value FROM json_each(?42))))))
                     AND (?9 IS NULL OR w.year IN (SELECT value FROM json_each(?9)))
                     AND (?10 IS NULL OR COALESCE(w.content_rating, (SELECT s.content_rating FROM works s
                                                                     WHERE s.id = w.root_id))
                                         IN (SELECT value FROM json_each(?10)))
                     AND (?11 IS NULL
                          OR EXISTS (SELECT 1 FROM visible_copies c JOIN copy_parts p ON p.copy_id = c.id
                                     JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                                     JOIN file_tracks ft ON ft.file_id = f.id
                                     WHERE c.work_id = w.id AND ft.kind = 'audio'
                                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                       -- `pt` finds `pt-BR` (or `pt_BR`), which finds no other region's; and `yue`, `zh-yue`.
                                       AND (IFNULL(ft.language, '') = '' AND 'und' IN (SELECT value FROM json_each(?11))
                                            OR lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?11))
                                            OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1))
                                                IN (SELECT value FROM json_each(?11))
                                            OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-')
                                                + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-')))
                                                IN (SELECT value FROM json_each(?11)))
                                       AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                       AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                          OR (w.kind = 'show' AND EXISTS (
                                     SELECT 1 FROM works cw JOIN visible_copies c ON c.work_id = cw.id
                                     JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
                                     JOIN locations l ON l.id = f.location_id JOIN file_tracks ft ON ft.file_id = f.id
                                     WHERE cw.root_id = w.id AND cw.kind = 'episode' AND ft.kind = 'audio'
                                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                       -- `pt` finds `pt-BR` (or `pt_BR`), which finds no other region's; and `yue`, `zh-yue`.
                                       AND (IFNULL(ft.language, '') = '' AND 'und' IN (SELECT value FROM json_each(?11))
                                            OR lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?11))
                                            OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1))
                                                IN (SELECT value FROM json_each(?11))
                                            OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-')
                                                + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-')))
                                                IN (SELECT value FROM json_each(?11)))
                                       AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = cw.id
    AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                                       AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                       AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2))))))
                     AND (?12 IS NULL
                          OR EXISTS (SELECT 1 FROM visible_copies c JOIN copy_parts p ON p.copy_id = c.id
                                     JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                                     WHERE c.work_id = w.id
                                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                       AND (EXISTS (SELECT 1 FROM file_tracks ft WHERE ft.file_id = f.id
                                                    AND ft.kind = 'subtitle'
                                                    AND (lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?12))
                                                         OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1))
                                                             IN (SELECT value FROM json_each(?12))
                                                         OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-')
                                                             + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-')))
                                                             IN (SELECT value FROM json_each(?12))))
                                            -- Or a file beside it, by the same.
                                            OR EXISTS (
                                                SELECT 1 FROM json_each(f.sidecars) b
                                                WHERE json_extract(b.value, '$.kind') = 'subtitle'
                                                  AND (lower(json_extract(b.value, '$.language'))
                                                           IN (SELECT value FROM json_each(?12))
                                                       OR lower(substr(json_extract(b.value, '$.language'), 1,
                                                              instr(json_extract(b.value, '$.language') || '-', '-') - 1))
                                                           IN (SELECT value FROM json_each(?12))
                                                       OR length(json_extract(b.value, '$.language')) > 3 AND lower(substr(json_extract(b.value, '$.language') || '-', 1, instr(json_extract(b.value, '$.language') || '-', '-')
                                                           + instr(substr(json_extract(b.value, '$.language') || '-',
                                                              instr(json_extract(b.value, '$.language') || '-', '-') + 1), '-')))
                                                           IN (SELECT value FROM json_each(?12)))))
                                       AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                       AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                          OR (w.kind = 'show' AND EXISTS (
                                     SELECT 1 FROM works cw JOIN visible_copies c ON c.work_id = cw.id
                                     JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
                                     JOIN locations l ON l.id = f.location_id
                                     WHERE cw.root_id = w.id AND cw.kind = 'episode'
                                       AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                       AND (EXISTS (SELECT 1 FROM file_tracks ft WHERE ft.file_id = f.id
                                                    AND ft.kind = 'subtitle'
                                                    AND (lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?12))
                                                         OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1))
                                                             IN (SELECT value FROM json_each(?12))
                                                         OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-')
                                                             + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-')))
                                                             IN (SELECT value FROM json_each(?12))))
                                            -- Or a file beside it, by the same.
                                            OR EXISTS (
                                                SELECT 1 FROM json_each(f.sidecars) b
                                                WHERE json_extract(b.value, '$.kind') = 'subtitle'
                                                  AND (lower(json_extract(b.value, '$.language'))
                                                           IN (SELECT value FROM json_each(?12))
                                                       OR lower(substr(json_extract(b.value, '$.language'), 1,
                                                              instr(json_extract(b.value, '$.language') || '-', '-') - 1))
                                                           IN (SELECT value FROM json_each(?12))
                                                       OR length(json_extract(b.value, '$.language')) > 3 AND lower(substr(json_extract(b.value, '$.language') || '-', 1, instr(json_extract(b.value, '$.language') || '-', '-')
                                                           + instr(substr(json_extract(b.value, '$.language') || '-',
                                                              instr(json_extract(b.value, '$.language') || '-', '-') + 1), '-')))
                                                           IN (SELECT value FROM json_each(?12)))))
                                       AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = cw.id
    AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                                       AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                       AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2))))))
                     AND (?13 IS NULL OR substr(lower(w.sort_title), 1, length(?13)) = ?13)
                     AND (?14 IS NULL OR lower(w.sort_title) < ?14)
                     AND (?15 IS NULL OR lower(w.sort_title) >= ?15)
                     AND (?16 IS NULL OR w.id NOT IN (SELECT unhex(value) FROM json_each(?16)))
                     AND (?25 IS NULL OR w.id IN (SELECT unhex(value) FROM json_each(?25)))
                     AND (?17 IS NULL OR instr(lower(w.title), ?17) > 0 OR instr(lower(w.sort_title), ?17) > 0
                          OR instr(lower(IFNULL(w.original_title, '')), ?17) > 0
                          OR w.id IN (SELECT sn.id FROM search_words f JOIN search_names sn ON sn.rowid = f.rowid
                                      WHERE search_words MATCH ?23 AND sn.kind = 'work')
                          -- A double file's episode by its second's names too.
                          OR (w.kind = 'episode' AND EXISTS (
                              SELECT 1 FROM copies a JOIN visible_copies b ON b.part_of = a.id JOIN works x ON x.id = b.work_id
                              WHERE a.work_id = w.id AND x.id <> w.id
                                -- In a library asked for, and seen. `x` is there so that
                                -- only one found is looked at.
                                AND ((?3 IS NULL AND ?2 IS NULL) OR EXISTS (
                                    SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                                    WHERE p.copy_id = b.id AND x.id = b.work_id
                                      AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                                      AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))))
                                -- In a file the profile may see.
                                AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = b.part_of OR y.part_of = IFNULL(b.part_of, b.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                AND (instr(lower(x.title), ?17) > 0 OR instr(lower(IFNULL(x.original_title, '')), ?17) > 0
                                     OR x.id IN (SELECT sn.id FROM search_words f JOIN search_names sn
                                                 ON sn.rowid = f.rowid
                                                 WHERE search_words MATCH ?23 AND sn.kind = 'work')))))
                   ), then_by AS MATERIALIZED (
                 -- Each work's place by the sorts after the first, those alike sharing one.
                 SELECT id, RANK() OVER (ORDER BY up_1, down_1 DESC, up_2, down_2 DESC, up_3, down_3 DESC) AS place
                 FROM (SELECT id, MAX(CASE WHEN n = 1 AND NOT descending THEN sort_key END) AS up_1,
                              MAX(CASE WHEN n = 1 AND descending THEN sort_key END) AS down_1,
                              MAX(CASE WHEN n = 2 AND NOT descending THEN sort_key END) AS up_2,
                              MAX(CASE WHEN n = 2 AND descending THEN sort_key END) AS down_2,
                              MAX(CASE WHEN n = 3 AND NOT descending THEN sort_key END) AS up_3,
                              MAX(CASE WHEN n = 3 AND descending THEN sort_key END) AS down_3
                       FROM found JOIN sorts USING (n) WHERE n > 0 GROUP BY id)
               ), ranked AS (
                 SELECT f.id, f.kind, f.title, f.sort_title, f.year, f.sort_key, COUNT(*) OVER () AS total,
                        ROW_NUMBER() OVER (ORDER BY CASE WHEN ?20 = 0 THEN f.sort_key END ASC,
                                                    CASE WHEN ?20 = 1 THEN f.sort_key END DESC,
                                                    CASE WHEN ?19 = 'random' THEN f.id END, a.place,
                                                    CASE WHEN ?35 THEN f.sort_title END DESC,
                                                    f.sort_title, f.id) AS n
                 FROM found f LEFT JOIN then_by a ON a.id = f.id
                 WHERE f.n = 0
               ), page AS MATERIALIZED (
               SELECT *, MIN(total, IFNULL(?27, total)) AS counted FROM ranked
               WHERE (?27 IS NULL OR n <= ?27)
                 -- After a page's place, in the order asked: no key (NULL) first ascending, last descending.
                 AND (?26 IS NULL OR CASE WHEN ?20 = 0 THEN
                        CASE WHEN ?26 = 'n' THEN sort_key IS NOT NULL OR (sort_title, id) > (?31, ?32)
                        ELSE sort_key IS NOT NULL AND (sort_key > CASE ?26 WHEN 'i' THEN ?28 WHEN 'r' THEN ?29 ELSE ?30 END
                             OR (sort_key = CASE ?26 WHEN 'i' THEN ?28 WHEN 'r' THEN ?29 ELSE ?30 END
                                 AND (sort_title, id) > (?31, ?32))) END
                      ELSE
                        CASE WHEN ?26 = 'n' THEN sort_key IS NULL AND (sort_title, id) > (?31, ?32)
                        ELSE sort_key IS NULL OR sort_key < CASE ?26 WHEN 'i' THEN ?28 WHEN 'r' THEN ?29 ELSE ?30 END
                             OR (sort_key = CASE ?26 WHEN 'i' THEN ?28 WHEN 'r' THEN ?29 ELSE ?30 END
                                 AND (sort_title, id) > (?31, ?32)) END
                      END)
               ORDER BY n
               LIMIT +?21 OFFSET ?22)
               SELECT id AS "id!: Uuid", kind AS "kind!: String", title AS "title!: String",
                      sort_title AS "sort_title!: String", year AS "year?: i64",
                      -- Read for the page alone.
                      (SELECT v.library_id FROM library_works v WHERE v.work_id = page.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                         AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                       ORDER BY v.library_id LIMIT 1) AS "library?: Uuid",
                      sort_key AS "key!: SortKey", counted AS "total!: i64"
               FROM page ORDER BY n"#,
                kinds,
                scope,
                libraries,
                rules,
                people,
                studios,
                genres,
                labels,
                years,
                ratings,
                audio,
                subtitles,
                query.name_starts_with,
                query.name_before,
                query.name_from,
                except,
                query.search,
                query.profile,
                sort,
                descending,
                limit,
                offset,
                matching,
                today,
                only,
                after_kind,
                at_most,
                after_int,
                after_real,
                after_text,
                after_title,
                after_id,
                query.without_copies,
                then,
                name_descends,
                whole,
                begun,
                onwards,
                as_many,
                copies_in,
                arrived,
                tags
            )
            .fetch_all(self.db.read())
        };
        let mut rows = run(offset, limit, after_kind).await?;
        // Past the end, or none asked for: how many there are, from the first.
        if rows.is_empty() && (offset > 0 || limit == 0 || after_kind.is_some()) {
            let total = run(0, 1, None).await?.first().map_or(0, |r| r.total);
            return Ok(QueriedPage { items: Vec::new(), total });
        }
        let total = rows.first().map_or(0, |r| r.total);
        let items = rows
            .drain(..)
            .map(|r| Queried {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                library: r.library,
                key: r.key,
            })
            .collect();
        Ok(QueriedPage { items, total })
    }

    /// The genres, tags, labels, years, age ratings and languages of the works of
    /// `kinds` in `libraries` (every one seen for `None`) that `access`
    /// sees, each by name; an episode's genres and labels are its show's.
    /// The languages are their tracks' as their files tag them (`eng`), and
    /// their subtitle files' as their names give them (`en`), without a
    /// region (`pt-BR` is `pt`, and `zh-yue` is `yue`). The probe drops `und`, so
    /// an audio track without a language is listed and found by `und`.
    pub async fn query_filters(
        &self,
        access: &Access,
        kinds: &[String],
        libraries: Option<&[Uuid]>,
    ) -> Result<QueryFilters, CatalogError> {
        let kinds = serde_json::Value::from(kinds.to_vec()).to_string();
        let scope = libraries.map(ids_json);
        let (seen, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH found AS (
                 SELECT w.id, w.root_id, w.kind, w.year,
                        COALESCE(w.content_rating, (SELECT s.content_rating FROM works s WHERE s.id = w.root_id)) AS rating
                 FROM works w
                 WHERE w.kind IN (SELECT value FROM json_each(?1)) AND w.kind IN ('movie', 'show', 'episode')
                   AND (w.kind <> 'episode' OR (SELECT MIN(c.part_of IS NULL) OR EXISTS (
                       SELECT 1 FROM copies o WHERE o.work_id = w.id
                         AND o.part_of IS NULL
                         AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                              AND (?3 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                              WHERE p.copy_id = o.id))
                     FROM copies c WHERE c.work_id = w.id))
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                               AND (w.kind <> 'episode' OR v.copies > 0)
                               AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                               AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                   AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ),
               -- The files of their copies seen; a show's, its episodes'.
               held AS MATERIALIZED (
                 SELECT f.id FROM found
                 JOIN visible_copies c ON c.work_id = found.id JOIN copy_parts p ON p.copy_id = c.id
                 JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                 WHERE (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                   AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                 UNION SELECT f.id FROM found
                 JOIN works cw ON cw.root_id = found.id AND cw.kind = 'episode' AND found.kind = 'show'
                 JOIN visible_copies c ON c.work_id = cw.id JOIN copy_parts p ON p.copy_id = c.id
                 JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                 WHERE (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                   AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                 AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = cw.id
    AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
               )
               SELECT DISTINCT t.kind AS "what!: String", t.value AS "value!: String" FROM found
               JOIN work_tags t ON t.work_id IN (found.id, found.root_id) AND t.kind IN ('genre', 'label', 'tag')
               UNION SELECT 'year', CAST(year AS TEXT) FROM found WHERE year IS NOT NULL
               UNION SELECT 'rating', rating FROM found WHERE rating IS NOT NULL
               -- Their tracks' and the files' beside them, as tagged.
               UNION SELECT ft.kind, COALESCE(NULLIF(lower(ft.language), ''), 'und')
               FROM held JOIN file_tracks ft ON ft.file_id = held.id
               WHERE ft.kind = 'audio' OR (ft.kind = 'subtitle' AND ft.language <> '')
               UNION SELECT 'subtitle', lower(json_extract(b.value, '$.language'))
               FROM held JOIN files f ON f.id = held.id JOIN json_each(f.sidecars) b
               WHERE json_extract(b.value, '$.kind') = 'subtitle' AND json_extract(b.value, '$.language') <> ''
               ORDER BY 1, 2"#,
            kinds,
            scope,
            seen,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let mut filters = QueryFilters::default();
        for row in rows {
            match row.what.as_str() {
                "genre" => filters.genres.push(row.value),
                "label" => filters.labels.push(row.value),
                "tag" => filters.tags.push(row.value),
                "year" => filters.years.extend(row.value.parse::<i64>().ok()),
                "rating" => filters.ratings.push(row.value),
                "audio" => filters.audio_languages.push(crate::language::regionless(&row.value)),
                "subtitle" => filters.subtitle_languages.push(crate::language::regionless(&row.value)),
                _ => {}
            }
        }
        // The same genre, tag or label written in two cases is one.
        for list in [&mut filters.genres, &mut filters.labels, &mut filters.tags] {
            let mut seen = std::collections::HashSet::new();
            list.retain(|v| seen.insert(crate::alike(v)));
        }
        for list in [&mut filters.audio_languages, &mut filters.subtitle_languages] {
            list.sort_unstable();
            list.dedup();
        }
        filters.years.sort_unstable();
        filters.years.dedup();
        Ok(filters)
    }

    /// The names of `kind` (`genre`, `studio`, `tag`) on works `access` sees, each
    /// once, by name.
    pub async fn tag_names(&self, access: &Access, kind: &str) -> Result<Vec<String>, CatalogError> {
        self.tag_names_of(access, kind, None, None).await
    }

    /// [`Catalog::tag_names`] on works of the kinds `works` (every one for
    /// `None`; an `episode`'s are its show's), in `library` (every one seen
    /// for `None`).
    pub async fn tag_names_of(
        &self,
        access: &Access,
        kind: &str,
        works: Option<&[String]>,
        library: Option<Uuid>,
    ) -> Result<Vec<String>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let works = works.map(|works| {
            let works = works.iter().map(|w| if w == "episode" { "show" } else { w.as_str() });
            serde_json::Value::from_iter(works).to_string()
        });
        // Each name once, by the index, then the first work seen that has
        // it: a genre is on thousands. Written as that work has it, never
        // as only a hidden one does.
        Ok(sqlx::query_scalar!(
            r#"WITH named AS MATERIALIZED (
               SELECT (SELECT g.value FROM work_tags g JOIN works w ON w.id = g.work_id
               WHERE g.kind = ?1 AND g.value = n.value AND (?4 IS NULL OR w.kind IN (SELECT value FROM json_each(?4)))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?5 IS NULL OR v.library_id = ?5)
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
                 LIMIT 1) AS value
               FROM (SELECT DISTINCT value FROM work_tags WHERE kind = ?1) n)
               SELECT value AS "value!: String" FROM named WHERE value IS NOT NULL
               ORDER BY value COLLATE NOCASE"#,
            kind,
            libraries,
            rules,
            works,
            library
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Up to `limit` works like `work` that `access` sees, by the
    /// catalog's own score, best first, of its kind and in a library seen
    /// it's in: sharing a collection counts most, then its directors and
    /// creators, its top-billed cast, its genres, and a release within
    /// three years (catalog.md#more-like-this). Only those sharing
    /// something, and only of a movie or a show. A box set and what a
    /// provider relates it to go ahead of these ([`Catalog::works_like`]),
    /// which checks `access` sees `work`.
    pub(crate) async fn works_scored(
        &self,
        access: &Access,
        work: Uuid,
        limit: u32,
    ) -> Result<Vec<Queried>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"WITH source AS (SELECT id, kind, year FROM works WHERE id = ?1),
               near AS (
                 SELECT b.work_id AS id FROM collection_works a JOIN collection_works b ON b.collection_id = a.collection_id
                 WHERE a.work_id = ?1
                 UNION SELECT b.work_id FROM credits a JOIN credits b ON b.person_id = a.person_id AND b.role = a.role
                 WHERE a.work_id = ?1 AND (a.role IN ('director', 'creator') OR (a.role = 'cast' AND a.position < 5))
                 UNION SELECT b.work_id FROM work_tags a JOIN work_tags b ON b.kind = a.kind AND b.value = a.value
                 WHERE a.work_id = ?1 AND a.kind = 'genre'
               ),
               scored AS (
                 SELECT w.id, w.kind, w.title, w.sort_title, w.year,
                        4 * (SELECT COUNT(*) FROM collection_works a JOIN collection_works b
                               ON b.collection_id = a.collection_id WHERE a.work_id = ?1 AND b.work_id = w.id)
                        + 3 * (SELECT COUNT(*) FROM credits a JOIN credits b ON b.person_id = a.person_id AND b.role = a.role
                               WHERE a.work_id = ?1 AND b.work_id = w.id AND a.role IN ('director', 'creator'))
                        + 2 * (SELECT COUNT(*) FROM credits a JOIN credits b ON b.person_id = a.person_id AND b.role = a.role
                               WHERE a.work_id = ?1 AND b.work_id = w.id AND a.role = 'cast'
                                 AND a.position < 5 AND b.position < 5)
                        + (SELECT COUNT(*) FROM work_tags a JOIN work_tags b ON b.kind = a.kind AND b.value = a.value
                           WHERE a.work_id = ?1 AND a.kind = 'genre' AND b.work_id = w.id)
                        + IFNULL(abs(w.year - (SELECT year FROM source)) <= 3, 0) AS score
                 FROM near JOIN works w ON w.id = near.id
                 WHERE w.id <> ?1 AND w.kind = (SELECT kind FROM source) AND w.kind IN ('movie', 'show')
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                               AND v.library_id IN (SELECT library_id FROM library_works WHERE work_id = ?1)
                               AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                   AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               )
               SELECT id AS "id!: Uuid", kind AS "kind!: String", title AS "title!: String",
                      sort_title AS "sort_title!: String", year
               FROM scored WHERE score > 0 ORDER BY score DESC, sort_title, id LIMIT ?4"#,
            work,
            libraries,
            rules,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Queried {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                library: None,
                key: SortKey::Null,
            })
            .collect())
    }

    /// The tagline, audience rating and studios of `works`, by id; a work
    /// with none of them is left out.
    pub async fn work_details(&self, works: &[Uuid]) -> Result<HashMap<Uuid, WorkDetails>, CatalogError> {
        let wanted = ids_json(works);
        let mut read = self.db.read().begin().await?;
        let mut found: HashMap<Uuid, WorkDetails> = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", tagline, audience_rating FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (tagline IS NOT NULL OR audience_rating IS NOT NULL)"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|r| {
            let details = WorkDetails {
                tagline: r.tagline.filter(|t| !t.trim().is_empty()),
                audience_rating: r.audience_rating,
                studios: Vec::new(),
            };
            (r.id, details)
        })
        .collect();
        let studios = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", value FROM work_tags
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) AND kind = 'studio'
               ORDER BY work_id, position, value"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        for row in studios {
            found.entry(row.work).or_default().studios.push(row.value);
        }
        Ok(found)
    }
}

impl Catalog {
    /// What `work`'s page shows below its hero beyond its facts
    /// (catalog.md#fields); `None` when there's no such work. The original
    /// language is its show's or film's for an episode or extra.
    pub async fn page_facts(&self, work: Uuid) -> Result<Option<PageFacts>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT w.tagline, w.audience_rating, w.audience_votes,
                      CASE WHEN w.audience_rating IS NOT NULL AND json_valid(w.details)
                        THEN NULLIF(json_extract(w.details, '$.audience_provider'), '') END
                        AS "audience_provider?: String",
                      coalesce(
                        NULLIF(CASE WHEN json_valid(w.details) THEN json_extract(w.details, '$.original_language') END, ''),
                        (SELECT NULLIF(CASE WHEN json_valid(r.details) THEN json_extract(r.details, '$.original_language') END, '')
                         FROM works r WHERE r.id = w.root_id)) AS "original_language?: String"
               FROM works w WHERE w.id = ?1"#,
            work
        )
        .fetch_optional(&mut *read)
        .await?
        else {
            return Ok(None);
        };
        let mut facts = PageFacts {
            tagline: row.tagline.filter(|t| !t.trim().is_empty()),
            audience_rating: row.audience_rating,
            audience_votes: row.audience_votes,
            audience_provider: row.audience_provider,
            original_language: row.original_language,
            studios: Vec::new(),
            countries: Vec::new(),
        };
        let tags = sqlx::query!(
            r#"SELECT kind, value FROM work_tags WHERE work_id = ?1 AND kind IN ('studio', 'country')
               ORDER BY kind, position, value"#,
            work
        )
        .fetch_all(&mut *read)
        .await?;
        for tag in tags {
            if tag.kind == "studio" {
                facts.studios.push(tag.value);
            } else {
                facts.countries.push(tag.value);
            }
        }
        Ok(Some(facts))
    }
}

/// What a work's page shows below its hero beyond its facts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageFacts {
    pub tagline: Option<String>,
    /// The provider's audience rating, 0 to 10, from how many votes, and
    /// which provider gave it (`tmdb`). None from no votes is kept.
    pub audience_rating: Option<f64>,
    pub audience_votes: Option<i64>,
    pub audience_provider: Option<String>,
    /// The language it was made in, as a code (`en`, `ja`), once matched.
    pub original_language: Option<String>,
    /// Its studios, or a show's networks, in the provider's order.
    pub studios: Vec<String>,
    /// The countries it was made in, as ISO 3166 codes, in the provider's
    /// order.
    pub countries: Vec<String>,
}

/// What a work's page shows beyond its facts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkDetails {
    pub tagline: Option<String>,
    /// The providers' audience rating, 0 to 10.
    pub audience_rating: Option<f64>,
    pub studios: Vec<String>,
}
