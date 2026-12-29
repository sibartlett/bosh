//! Browsing by what the catalog knows of works (jellyfin.md#browsing):
//! `/Items` across libraries, a library, a genre, a studio or a person,
//! with its filters and sorts in the catalog's query (`catalog::WorksQuery`),
//! access included, so a page and its count never hold what the profile
//! doesn't see; the filters there are to choose from (`/Items/Filters`,
//! `/Items/Filters2`); works like a work (`/Items/{id}/Similar`); people
//! (`/Persons`, and a person as an item); genres and studios (`/Genres`,
//! `/Studios`, and each as an item); and `/Items`' lists of Live TV.
//!
//! Genres and studios have ids here, as Jellyfin's do: keyed from their
//! names, and found again among the names the profile sees.
//!
//! A random order is shuffled here from a seed kept for the token and
//! what it asks (all but the page and `ExcludeItemIds`): a first page (no
//! `StartIndex`) takes a new one, and the pages after it keep it, so paging
//! a shuffled library doesn't repeat titles, whatever else the app shuffles
//! meanwhile; and `ExcludeItemIds` keeps out what an app has already.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{Having, Library, PictureSize, Queried, SortKey, WorksQuery, WorksSort};
use serde::Serialize;
use uuid::Uuid;

use crate::client::Q;
use crate::erased::get;
use crate::ids::{hex, parse};
use crate::items::{self, Fields, Item, Listed, Listing, QueryResult, check_user, page_limit};
use crate::live_tv::{self, Asks};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// Ids `ExcludeItemIds` takes at most.
const EXCLUDED_AT_MOST: usize = 10_000;
/// Works like a work, unless `Limit` says.
const LIKE: u32 = 12;
/// People a search lists at most.
const PEOPLE_AT_MOST: u32 = 200;
/// The most of `SortBy`'s sorts read, of those the catalog has.
const SORTS_AT_MOST: usize = 1 + catalog::THEN_AT_MOST;
/// Shuffles remembered; past that, the least recently used is forgotten.
const SEEDS_AT_MOST: usize = 4096;
/// Shuffles remembered for one token; past that, its least recently used
/// is forgotten, so no token pushes out the others'.
const SEEDS_A_TOKEN: usize = 16;
/// What makes one listing another, for its shuffle: what it lists, not how
/// it's shown nor which page.
const LISTING: &[&str] = &[
    "ParentId",
    "UserId",
    "IncludeItemTypes",
    "ExcludeItemTypes",
    "MediaTypes",
    "Recursive",
    "Ids",
    "Genres",
    "GenreIds",
    "Studios",
    "StudioIds",
    "Tags",
    "Years",
    "OfficialRatings",
    "AudioLanguages",
    "SubtitleLanguages",
    "PersonIds",
    "NameStartsWith",
    "NameLessThan",
    "NameStartsWithOrGreater",
    "SearchTerm",
    "IsMovie",
    "IsSeries",
    "IsMissing",
    "IsPlayed",
    "IsFavorite",
    "IsResumable",
    "Filters",
    "MaxOfficialRating",
    "MinOfficialRating",
    "HasParentalRating",
    "MinCommunityRating",
    "MinCriticRating",
    "MinPremiereDate",
    "MaxPremiereDate",
    "IsUnaired",
    "ParentIndexNumber",
    "SeriesStatus",
    "ImageTypes",
    "IsHd",
    "Is4K",
    "HasSubtitles",
    "MinWidth",
    "MinHeight",
    "HasOverview",
    "HasTmdbId",
    "HasImdbId",
    "HasOfficialRating",
    "IsLocked",
    "Person",
    "LocationTypes",
    "IsKids",
    "IsNews",
    "IsSports",
];
/// Flags that, set true, ask for what no title here has: the catalog has
/// no trailers, extras, theme music or placeholders, and doesn't say what's
/// in 3D.
const NONE_HAVE: &[&str] =
    &["HasTrailer", "HasSpecialFeature", "HasThemeSong", "HasThemeVideo", "Is3D", "IsPlaceHolder"];
/// Whose works are asked for: there's no music yet.
const OF_MUSIC: &[&str] = &["ArtistIds", "AlbumArtistIds", "ContributingArtistIds", "AlbumIds", "Artists", "Albums"];

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/items/filters", get(filters_legacy))
        .route("/items/filters2", get(filters))
        .route("/items/{id}/similar", get(similar))
        .route("/persons", get(persons))
        .route("/genres", get(genres))
        .route("/studios", get(studios))
        .route("/artists", get(artists))
        .route("/artists/albumartists", get(artists))
}

/// The seeds of shuffles, by token and what it asked, each with when it
/// was last used (a count).
#[derive(Default)]
pub(crate) struct Seeds {
    seeds: HashMap<(Uuid, u64), (u64, u64)>,
    used: u64,
}

impl Jellyfin {
    /// The seed of `token`'s shuffle of what `asked` stands for: a new one
    /// when `fresh`, or when it has none.
    fn seed(&self, token: Uuid, asked: u64, fresh: bool) -> u64 {
        let mut seeds = self.inner.seeds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        seeds.used += 1;
        let used = seeds.used;
        if !fresh && let Some((seed, at)) = seeds.seeds.get_mut(&(token, asked)) {
            *at = used;
            return *seed;
        }
        if !seeds.seeds.contains_key(&(token, asked)) {
            let oldest = |of_token: bool| {
                seeds
                    .seeds
                    .iter()
                    .filter(|((t, _), _)| !of_token || *t == token)
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(key, _)| *key)
            };
            let full = if seeds.seeds.keys().filter(|(t, _)| *t == token).count() >= SEEDS_A_TOKEN {
                oldest(true)
            } else if seeds.seeds.len() >= SEEDS_AT_MOST {
                oldest(false)
            } else {
                None
            };
            if let Some(key) = full {
                seeds.seeds.remove(&key);
            }
        }
        let seed = self.inner.context.random().u64();
        seeds.seeds.insert((token, asked), (seed, used));
        seed
    }

    /// The id of a genre or a studio (`kind`) by its name, whatever its
    /// case ([`catalog::alike`]).
    pub(crate) fn name_id(&self, kind: &str, name: &str) -> String {
        hex(self.inner.keys.name_id(kind, &catalog::alike(name)))
    }
}

/// `works` in the order the seed shuffles them: each by a hash of the seed
/// and its id (SplitMix64), so a work's place among the others is the same
/// whatever else is listed or left out.
pub(crate) fn shuffle<T>(works: &mut [T], seed: u64, id: impl Fn(&T) -> Uuid) {
    let mix = |state: u64| {
        let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    works.sort_by_cached_key(|w| {
        let id = id(w);
        let (high, low) = id.as_u64_pair();
        (mix(mix(seed ^ high) ^ low), id)
    });
}

/// A page of `works` from `start`, and the total: what `except` names is
/// taken out after the start alone, so the places before it stay as the
/// pages before had them. An app that pages a shuffle by `StartIndex` and
/// leaves out what it has shown (`ExcludeItemIds`) neither repeats nor skips
/// a title.
pub(crate) fn page_of<T>(
    works: Vec<T>,
    except: &HashSet<Uuid>,
    start: usize,
    limit: usize,
    id: impl Fn(&T) -> Uuid,
) -> (Vec<T>, usize) {
    let start = start.min(works.len());
    let mut page = Vec::with_capacity(limit.min(works.len() - start));
    let mut total = start;
    for work in works.into_iter().skip(start).filter(|w| !except.contains(&id(w))) {
        total += 1;
        if page.len() < limit {
            page.push(work);
        }
    }
    (page, total)
}

/// The token's shuffle seed for a request: a new shuffle on a first page,
/// the same for every list its answer holds.
pub(crate) fn seed_for(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> u64 {
    q.seed(|| jellyfin.seed(caller.token.id, q.identity(LISTING), q.number("StartIndex").unwrap_or(0) <= 0))
}

/// The sort the catalog has for one of `SortBy`'s, and whether it runs the
/// other way there; `None` for one with nothing near it here
/// (`VideoBitRate`) and for `Default`.
fn sort_named(name: &str) -> Option<(WorksSort, bool)> {
    let sort = match name.to_ascii_lowercase().as_str() {
        "sortname" | "name" | "seriessortname" => WorksSort::Name,
        "productionyear" => WorksSort::Year,
        "premieredate" | "startdate" | "airtime" => WorksSort::Released,
        "datecreated" | "datelastcontentadded" => WorksSort::Added,
        "communityrating" => WorksSort::AudienceRating,
        "criticrating" => WorksSort::CriticRating,
        "runtime" => WorksSort::Runtime,
        "playcount" => WorksSort::ItemPlayCount,
        "dateplayed" | "seriesdateplayed" => WorksSort::ItemDatePlayed,
        // Not played first, as a boolean sorts; `IsUnplayed`, played first.
        "isplayed" => WorksSort::Watched,
        "isunplayed" => return Some((WorksSort::Watched, true)),
        "officialrating" => WorksSort::AgeRating,
        "studio" => WorksSort::Studio,
        "isfolder" => WorksSort::Folders,
        "isfavoriteorliked" => WorksSort::Listed,
        "parentindexnumber" | "indexnumber" | "airedepisodeorder" => WorksSort::Place,
        "random" => WorksSort::Random,
        _ => return None,
    };
    Some((sort, false))
}

/// Whether one of `SortOrder` is descending.
fn descends(order: &str) -> bool {
    order.to_ascii_lowercase().starts_with("desc")
}

/// Whether the first of `SortOrder` is descending.
pub(crate) fn first_descends(q: &Q) -> bool {
    q.list("SortOrder").first().is_some_and(|o| descends(o))
}

/// Every sort `SortBy` names that the catalog has, in turn, each with
/// whether it's descending: by its own `SortOrder`, else the first, as
/// Jellyfin reads them. The first [`SORTS_AT_MOST`] of them, and a shuffle
/// wherever it is: what comes after it sorts nothing.
///
/// A search's nearest matches come first, before any of them, as in
/// Jellyfin 12 (`BaseItemRepository.ApplyOrder`, by
/// `OrderMapper.MapSearchRelevanceOrder`): they sort what's as near.
pub(crate) fn sorts_of(q: &Q) -> Vec<(WorksSort, bool)> {
    let mut sorts = sorts_by(q, sort_named);
    if items::search_term(q).is_some() {
        sorts.insert(0, (WorksSort::Nearest, false));
    }
    let shuffle = sorts.iter().position(|(sort, _)| *sort == WorksSort::Random);
    let shuffle = shuffle.and_then(|at| sorts.split_off(at).into_iter().next());
    sorts.truncate(SORTS_AT_MOST);
    sorts.extend(shuffle);
    sorts
}

/// Whether `sorts`, of [`sorts_of`], has none that `SortBy` asks for: none,
/// or a search's own alone.
pub(crate) fn none_asked(sorts: &[(WorksSort, bool)]) -> bool {
    sorts.iter().all(|(sort, _)| *sort == WorksSort::Nearest)
}

/// Every sort `SortBy` names that `named` has, once each, in turn, with
/// whether it's descending: by its own `SortOrder`, else the first, the
/// other way where `named` says it runs so.
pub(crate) fn sorts_by<T: PartialEq>(q: &Q, named: impl Fn(&str) -> Option<(T, bool)>) -> Vec<(T, bool)> {
    let orders = q.list("SortOrder");
    let mut sorts: Vec<(T, bool)> = Vec::new();
    for (n, name) in q.list("SortBy").iter().enumerate() {
        let Some((sort, flipped)) = named(name) else { continue };
        if !sorts.iter().any(|(s, _)| *s == sort) {
            let descending = orders.get(n).or(orders.first()).is_some_and(|o| descends(o));
            sorts.push((sort, descending != flipped));
        }
    }
    sorts
}

/// Where each work is by each of some sorts, as the catalog keeps its keys.
pub(crate) type Keys = Vec<HashMap<Uuid, SortKey>>;

/// How `a` and `b` compare by each of `sorts` in turn, by their `keys`.
pub(crate) fn by_keys(sorts: &[(WorksSort, bool)], keys: &[HashMap<Uuid, SortKey>], a: Uuid, b: Uuid) -> Ordering {
    let by = sorts.iter().zip(keys).map(|((_, descending), keys)| {
        // One gone since the first was read is first, as with no key.
        let order = match (keys.get(&a), keys.get(&b)) {
            (Some(a), Some(b)) => a.sql_cmp(b),
            (a, b) => a.is_some().cmp(&b.is_some()),
        };
        if *descending { order.reverse() } else { order }
    });
    by.fold(Ordering::Equal, Ordering::then)
}

/// What `q` asks that works found are looked at for ([`Having`]), as
/// Jellyfin 12's `BaseItemRepository.TranslateQuery` reads it; `None` when
/// it's something no title here has, or a number or a date that can't be
/// read, so that nothing is listed rather than everything.
pub(crate) fn having_of(q: &Q) -> Option<Having> {
    let on = |name: &str| q.flag(name) == Some(true);
    if NONE_HAVE.iter().any(|name| on(name)) || OF_MUSIC.iter().any(|name| !q.list(name).is_empty()) {
        return None;
    }
    // Every title here is a file: no disc, nor the picture of one.
    let types = q.list("VideoTypes");
    if !types.is_empty() && !types.iter().any(|t| t.eq_ignore_ascii_case("VideoFile")) {
        return None;
    }
    // Of a list, those the catalog has a name for: with none of them, no
    // title has any.
    let named = |name: &str, of: fn(&str) -> Option<&'static str>| -> Option<Vec<String>> {
        let asked = q.list(name);
        let known: Vec<String> = asked.iter().filter_map(|v| of(&v.to_ascii_lowercase())).map(str::to_owned).collect();
        (asked.is_empty() || !known.is_empty()).then_some(known)
    };
    let mut statuses = named("SeriesStatus", |s| match s {
        "continuing" => Some("continuing"),
        "ended" => Some("ended"),
        _ => None,
    })?;
    // A canceled show has ended too, as its item says.
    if statuses.iter().any(|s| s == "ended") {
        statuses.push("canceled".to_owned());
    }
    let pictures = named("ImageTypes", items::picture_kind)?;
    let sizes = [("IsHd", false, PictureSize::Sd), ("IsHd", true, PictureSize::Hd), ("Is4K", true, PictureSize::Uhd)];
    let number = |name: &str| asked(q, name, |v| v.parse::<f64>().ok().filter(|n| n.is_finite()));
    let (age_at_most, age_at_least) = (age_of(q, "MaxOfficialRating", 0), age_of(q, "MinOfficialRating", u8::MAX));
    Some(Having {
        age_at_most,
        age_at_least,
        // Set true, an unrated title goes, also from under a limit: Jellyfin
        // keeps it there, where the app asked for only rated ones.
        rated: q.flag("HasParentalRating").filter(|rated| *rated || (age_at_most.is_none() && age_at_least.is_none())),
        audience_from: number("MinCommunityRating")?,
        // Jellyfin's go to 100.
        critics_from: number("MinCriticRating")?.map(|n| n / 10.0),
        released_from: asked(q, "MinPremiereDate", day_of)?,
        released_by: asked(q, "MaxPremiereDate", day_of)?,
        to_come: q.flag("IsUnaired"),
        season: asked(q, "ParentIndexNumber", |v| v.parse().ok())?,
        statuses,
        pictures,
        sizes: sizes.into_iter().filter(|(name, on, _)| q.flag(name) == Some(*on)).map(|(.., size)| size).collect(),
        subtitles: q.flag("HasSubtitles"),
        min_width: asked(q, "MinWidth", |v| v.parse().ok())?,
        min_height: asked(q, "MinHeight", |v| v.parse().ok())?,
        overview: q.flag("HasOverview"),
        tmdb: q.flag("HasTmdbId"),
        imdb: q.flag("HasImdbId"),
        official_rating: q.flag("HasOfficialRating"),
        locked: q.flag("IsLocked"),
        person: q.get("Person").filter(|v| !v.trim().is_empty()).map(str::to_owned),
    })
}

/// What `name` asks for, as `read` reads it: `Some(None)` without it, and
/// `None` when it can't be read.
fn asked<T>(q: &Q, name: &str, read: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
    match q.get(name).map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) => read(value).map(Some),
        None => Some(None),
    }
}

/// The age an age rating asked for as a limit is for, as apps send it: a
/// movie's or a show's in the US (`PG-13`, `TV-14`), or the age itself.
/// `None` without one, and for one that says a title has none (`NR`), as in
/// Jellyfin; one that can't be read is `unread`, the strictest, never no
/// limit.
fn age_of(q: &Q, name: &str, unread: u8) -> Option<u8> {
    let rating = q.get(name).filter(|r| !catalog::ratings::is_unrated(r))?;
    // An age past any rating's is no limit, not one that can't be read.
    // `25+` too, as Jellyfin reads it.
    let rating = rating.trim();
    let digits = rating.trim_end_matches('+');
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Some(digits.parse().unwrap_or(u8::MAX));
    }
    let read = |kind: &str| catalog::ratings::age_of(rating, None, "US", kind);
    Some(read("movie").or_else(|| read("show")).unwrap_or(unread))
}

/// The day of a date and time, as it's written: `YYYY-MM-DD`.
fn day_of(date: &str) -> Option<String> {
    let day = date.get(..10)?;
    context::time::day_number(day).map(|_| day.to_owned())
}

/// Whether `q` asks a list for its works sorted, or for some of them, by
/// more than their kinds.
pub(crate) fn asks_held(q: &Q) -> bool {
    !sorts_of(q).is_empty()
        || items::filters_titles(q)
        || q.flag("IsMissing") == Some(true)
        || items::virtual_location(q) == Some(true)
        || having_of(q).is_none_or(|having| having != Having::default())
}

/// Whether `q` asks for what titles alone have, and no collection, box set
/// or playlist: that something is so (`IsPlayed=true`), not that it isn't.
/// These have pictures (`ImageTypes`) too.
pub(crate) fn asks_of_titles(q: &Q) -> bool {
    let traits = items::Traits::of(q);
    let on = |name: &&str| q.flag(name) == Some(true);
    traits.by_my_list_or_rating()
        || traits.resumable
        || traits.played == Some(true)
        || items::of_folders(q) == Some(false)
        || items::query_only(q)
        || items::virtual_location(q) == Some(true)
        || !q.list("Years").is_empty()
        || ["IsMovie", "IsSeries", "IsMissing"].iter().any(on)
        || having_of(q).is_none_or(|having| {
            let is = |flag: Option<bool>| flag.filter(|on| *on);
            let having = Having {
                rated: is(having.rated),
                to_come: is(having.to_come),
                subtitles: is(having.subtitles),
                overview: is(having.overview),
                tmdb: is(having.tmdb),
                imdb: is(having.imdb),
                official_rating: is(having.official_rating),
                locked: is(having.locked),
                pictures: Vec::new(),
                ..having
            };
            having != Having::default()
        })
}

/// Keeps of `works`, all seen by the caller, those that have `having`.
pub(crate) async fn keep_having(
    jellyfin: &Jellyfin,
    caller: &Caller,
    having: &Having,
    works: &mut Vec<Listed>,
) -> JfResult<()> {
    if *having != Having::default() {
        let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
        let kept = jellyfin.inner.catalog.works_having(&caller.limits.access, &ids, having).await?;
        works.retain(|w| kept.contains(&w.id));
    }
    Ok(())
}

/// The catalog's kinds `IncludeItemTypes`, `IsMovie` and `IsSeries` leave
/// of `kinds`.
fn kept_kinds(q: &Q, kinds: Vec<&'static str>) -> Vec<&'static str> {
    kinds
        .into_iter()
        .filter(|k| match q.flag("IsMovie") {
            Some(movie) => (*k == "movie") == movie,
            None => true,
        })
        .filter(|k| match q.flag("IsSeries") {
            Some(series) => matches!(*k, "show" | "season" | "episode") == series,
            None => true,
        })
        .collect()
}

/// Whether the caller's profile sees labels, which are its account's to
/// read: an administrator's, or a main profile's (as the server's own API
/// has it).
async fn sees_labels(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<bool> {
    if caller.token.role.is_admin() {
        return Ok(true);
    }
    let me = jellyfin.inner.accounts.me(caller.token.account, caller.token.profile).await?;
    Ok(me.is_some_and(|me| me.main || me.role != accounts::Role::Member))
}

/// For each of `groups` of ids, the names among those of `kind` the caller
/// sees that have one of them, in each case they're written in.
async fn names_of(
    jellyfin: &Jellyfin,
    caller: &Caller,
    kind: &str,
    groups: &[HashSet<String>],
) -> JfResult<Vec<Vec<String>>> {
    let mut found = vec![Vec::new(); groups.len()];
    if groups.is_empty() {
        return Ok(found);
    }
    for name in jellyfin.inner.catalog.tag_names(&caller.limits.access, kind).await? {
        let id = jellyfin.name_id(kind, &name);
        for (group, names) in groups.iter().zip(&mut found) {
            if group.contains(&id) {
                names.push(name.clone());
            }
        }
    }
    Ok(found)
}

/// What a parent that isn't a library or a work stands for: a genre, a
/// studio, or a person the caller sees.
pub(crate) enum Parent {
    Genre(Vec<String>),
    Studio(Vec<String>),
    Person(Uuid),
}

/// The genre or studio `id` is, among those the caller sees: which of the
/// two (`genre`, `studio`), and its name, in each case it's written in
/// ("École", "école").
async fn tag_of(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<(&'static str, Vec<String>)>> {
    for kind in ["genre", "studio"] {
        let names = names_of(jellyfin, caller, kind, &[HashSet::from([hex(id)])]).await?.concat();
        if !names.is_empty() {
            return Ok(Some((kind, names)));
        }
    }
    Ok(None)
}

/// The genre, studio or person `id` is, among those the caller sees.
pub(crate) async fn parent_of(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<Parent>> {
    if let Some((kind, names)) = tag_of(jellyfin, caller, id).await? {
        return Ok(Some(if kind == "genre" { Parent::Genre(names) } else { Parent::Studio(names) }));
    }
    let counts = jellyfin.inner.catalog.people_counts(&caller.limits.access, &[id]).await?;
    Ok(counts.get(&id).is_some_and(|n| *n > 0).then_some(Parent::Person(id)))
}

/// Of the movies, shows and episodes named by `ids`, those the catalog's
/// query keeps for `q`'s filters (`Genres`, `PersonIds` and the like,
/// which only it answers).
pub(crate) async fn named_kept(jellyfin: &Jellyfin, caller: &Caller, q: &Q, ids: &[Uuid]) -> JfResult<HashSet<Uuid>> {
    let Some(mut query) = works_query(jellyfin, caller, q, vec!["movie", "show", "episode"], None, None).await? else {
        return Ok(HashSet::new());
    };
    query.only = Some(ids.to_vec());
    // Left out by the caller, for a shuffle once it's paged.
    query.except = Vec::new();
    query.offset = 0;
    query.limit = catalog::QUERIED_AT_MOST;
    let page = jellyfin.inner.catalog.query_works(&caller.limits.access, &query).await?;
    Ok(page.items.into_iter().map(|w| w.id).collect())
}

/// Keeps those of `works` a search for `term` finds, each with how near it
/// is: by any of its names the catalog has, else by its titles, as it has
/// no names of a season, nor of an episode with no copy. `within` is the
/// library they were gathered from, if it was one.
pub(crate) async fn keep_found(
    jellyfin: &Jellyfin,
    caller: &Caller,
    term: &str,
    within: Option<Uuid>,
    works: &mut Vec<Listed>,
) -> JfResult<HashMap<Uuid, SortKey>> {
    let query = WorksQuery {
        kinds: ["movie", "show", "episode"].map(str::to_owned).to_vec(),
        libraries: within.map(|library| vec![library]),
        only: Some(works.iter().map(|w| w.id).collect()),
        without_copies: true,
        profile: Some(caller.token.profile),
        search: Some(term.to_owned()),
        sort: WorksSort::Nearest,
        limit: catalog::QUERIED_AT_MOST,
        ..WorksQuery::default()
    };
    let page = jellyfin.inner.catalog.query_works(&caller.limits.access, &query).await?;
    let mut near: HashMap<Uuid, SortKey> = page.items.into_iter().map(|w| (w.id, w.key)).collect();
    works.retain(|w| near.contains_key(&w.id) || w.titles().any(|title| catalog::found_by(title, term)));
    for work in works.iter() {
        near.entry(work.id).or_insert_with(|| work.nearest(term));
    }
    Ok(near)
}

/// The flags that keep works of a kind, as the guide judges programs.
pub(crate) const KIND_FLAGS: [(&str, live::Kind); 3] =
    [("IsKids", live::Kind::Kids), ("IsNews", live::Kind::News), ("IsSports", live::Kind::Sports)];

/// The catalog's query for what `q` asks of `kinds` in `libraries` (every
/// one seen for `None`) and `parent`, in no order; `None` when it can keep nothing: a
/// filter the catalog has no data for (labels the profile doesn't see),
/// or names nothing the caller sees.
async fn works_query(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    kinds: Vec<&'static str>,
    libraries: Option<Vec<Uuid>>,
    parent: Option<&Parent>,
) -> JfResult<Option<WorksQuery>> {
    let kinds = kept_kinds(q, kinds);
    // The catalog query returns only works present in a library.
    if kinds.is_empty() || items::virtual_location(q) == Some(true) {
        return Ok(None);
    }
    let ids = |name: &str| -> Vec<Uuid> { q.list(name).iter().filter_map(|id| parse(id)).collect() };
    // Each filter of a kind is a group the works must match one of: by
    // name, by id, and the parent, all of them. A name finds what its id
    // does: the catalog's own comparison knows only ASCII's cases, and so
    // would find one of "École" and "école".
    let mut genres = Vec::new();
    let mut studios = Vec::new();
    for (kind, by_name, by_id, groups) in
        [("genre", "Genres", "GenreIds", &mut genres), ("studio", "Studios", "StudioIds", &mut studios)]
    {
        let mut asked: Vec<HashSet<String>> = Vec::new();
        let names = q.names(by_name);
        if !names.is_empty() {
            asked.push(names.iter().map(|name| jellyfin.name_id(kind, name)).collect());
        }
        if !q.list(by_id).is_empty() {
            asked.push(ids(by_id).into_iter().map(hex).collect());
        }
        for named in names_of(jellyfin, caller, kind, &asked).await? {
            if named.is_empty() {
                return Ok(None);
            }
            groups.push(named);
        }
    }
    let mut people = vec![ids("PersonIds")];
    if !q.list("PersonIds").is_empty() && people[0].is_empty() {
        return Ok(None);
    }
    // `IsKids`, `IsNews` and `IsSports` keep works with a genre the guide
    // would call a program of that kind by ("Kids", "Children's").
    let asked: Vec<live::Kind> =
        KIND_FLAGS.iter().filter(|(flag, _)| q.flag(flag) == Some(true)).map(|(_, kind)| *kind).collect();
    if !asked.is_empty() {
        let all = jellyfin.inner.catalog.tag_names(&caller.limits.access, "genre").await?;
        for kind in asked {
            let named: Vec<String> =
                all.iter().filter(|g| kind.of_categories(std::slice::from_ref(*g))).cloned().collect();
            if named.is_empty() {
                return Ok(None);
            }
            genres.push(named);
        }
    }
    match parent {
        Some(Parent::Genre(genre)) => genres.push(genre.clone()),
        Some(Parent::Studio(studio)) => studios.push(studio.clone()),
        Some(Parent::Person(person)) => people.push(vec![*person]),
        None => {}
    }
    people.retain(|g| !g.is_empty());
    let mut labels = q.names("Tags");
    let mut tags = Vec::new();
    if !labels.is_empty() {
        // A single filter choice covers every spelling of a public tag.
        // Keep the requested names separate for the private label check.
        let asked = labels.iter().map(|name| jellyfin.name_id("tag", name)).collect();
        tags = names_of(jellyfin, caller, "tag", &[asked]).await?.pop().unwrap_or_default();
        if !sees_labels(jellyfin, caller).await? {
            labels.clear();
        }
        if tags.is_empty() && labels.is_empty() {
            return Ok(None);
        }
    }
    let years: Vec<i64> = q.list("Years").iter().filter_map(|y| y.parse().ok()).collect();
    if !q.list("Years").is_empty() && years.is_empty() {
        return Ok(None);
    }
    let names = items::name_bounds(q);
    let (offset, limit) = items::offset_and_limit(q, items::LIMIT_AT_MOST);
    Ok(Some(WorksQuery {
        kinds: kinds.into_iter().map(str::to_owned).collect(),
        libraries,
        people,
        studios,
        genres,
        tags,
        labels,
        years,
        ratings: q.names("OfficialRatings"),
        audio_languages: catalog::language::every_code(&q.list("AudioLanguages")),
        subtitle_languages: catalog::language::every_code(&items::subtitle_languages(q)),
        name_starts_with: names.starts_with,
        name_before: names.before,
        name_from: names.from,
        except: ids("ExcludeItemIds").into_iter().take(EXCLUDED_AT_MOST).collect(),
        only: None,
        without_copies: false,
        search: items::search_term(q),
        profile: Some(caller.token.profile),
        sort: WorksSort::Random,
        descending: false,
        then: Vec::new(),
        // Jellyfin pages by `StartIndex` and `Limit`.
        offset,
        limit,
        after: None,
        at_most: None,
        arrived: HashMap::new(),
    }))
}

/// A work the catalog found, as listed.
pub(crate) fn listed(found: Queried) -> Listed {
    Listed {
        id: found.id,
        kind: found.kind,
        title: found.title,
        sort_key: found.sort_title.clone(),
        sort_title: found.sort_title,
        year: found.year,
        library: found.library,
        season: None,
        episode: None,
        count: None,
        version: None,
    }
}

/// Whether the catalog's query can answer `/Items` for these kinds: movies,
/// shows and episodes here, and nothing missing asked for.
pub(crate) fn answers(q: &Q, kinds: &[&str]) -> bool {
    !kinds.is_empty()
        && kinds.iter().all(|k| matches!(*k, "movie" | "show" | "episode"))
        && q.flag("IsMissing") != Some(true)
}

/// `/Items` by the catalog's query: `kinds` in `libraries` (every one
/// seen for `None`) or of `parent`, filtered and sorted there, and paged
/// there too unless a watch-state filter (`Filters`, `IsPlayed`,
/// `IsResumable`, `IsFavorite`), one of [`having_of`]'s or a random order
/// leaves that to here.
pub(crate) async fn query(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    kinds: Vec<&'static str>,
    libraries: Option<Vec<Uuid>>,
    parent: Option<&Parent>,
) -> JfResult<QueryResult<Listing>> {
    let start = items::start_index(q);
    let query = works_query(jellyfin, caller, q, kinds, libraries, parent).await?;
    let Some((mut query, having)) = query.zip(having_of(q)) else {
        return Ok(QueryResult::new(Vec::new(), 0, start));
    };
    let traits = items::Traits::of(q);
    // What the query found is looked at again here, whole, then paged.
    let narrowed = traits.any() || having != Having::default();
    let mut sorts = sorts_of(q);
    let random = sorts.pop_if(|(sort, _)| *sort == WorksSort::Random).is_some();
    let except = except_after(&mut query, random && start > 0);
    // By name when none is asked for that the catalog has.
    if none_asked(&sorts) && !random {
        sorts.push((WorksSort::Name, first_descends(q)));
    }
    if let Some((first, then)) = sorts.split_first() {
        (query.sort, query.descending) = *first;
        // Before a shuffle, they're sorted by once shuffled.
        query.then = if random { Vec::new() } else { then.to_vec() };
    }
    if narrowed || random {
        query.offset = 0;
        query.limit = catalog::QUERIED_AT_MOST;
    }
    let page = jellyfin.inner.catalog.query_works(&caller.limits.access, &query).await?;
    let fields = Fields::of(q);
    if !narrowed && !random {
        let total = usize::try_from(page.total).unwrap_or(0);
        let items = items::build(jellyfin, caller, page.items.into_iter().map(listed).collect(), fields).await?;
        return Ok(QueryResult::new(items, total, start).map(Listing::work));
    }
    let shuffled_in = random && !sorts.is_empty();
    let first = if shuffled_in { page.items.iter().map(|w| (w.id, w.key.clone())).collect() } else { HashMap::new() };
    let mut works: Vec<Listed> = page.items.into_iter().map(listed).collect();
    traits.keep(jellyfin, caller, &mut works).await?;
    keep_having(jellyfin, caller, &having, &mut works).await?;
    if random {
        shuffle(&mut works, seed_for(jellyfin, caller, q), |w| w.id);
    }
    if shuffled_in {
        // What's alike by the sorts before it stays as shuffled.
        let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
        let keys = keys_after(jellyfin, caller, &sorts, first, &ids).await?;
        works.sort_by(|a, b| by_keys(&sorts, &keys, a.id, b.id));
    }
    let (page, total) = page_of(works, &except, start, page_limit(q), |w| w.id);
    let items = items::build(jellyfin, caller, page, fields).await?;
    Ok(QueryResult::new(items, total, start).map(Listing::work))
}

/// The keys of `works` by each of `sorts`, of which the catalog's query
/// gave the `first`'s.
async fn keys_after(
    jellyfin: &Jellyfin,
    caller: &Caller,
    sorts: &[(WorksSort, bool)],
    first: HashMap<Uuid, SortKey>,
    works: &[Uuid],
) -> JfResult<Keys> {
    let mut keys = vec![first];
    for sort in sorts.iter().skip(1) {
        keys.push(keys_by(jellyfin, caller, works, *sort).await?);
    }
    Ok(keys)
}

/// The keys of those of `works` the catalog lists, by `sort`.
pub(crate) async fn keys_by(
    jellyfin: &Jellyfin,
    caller: &Caller,
    works: &[Uuid],
    sort: (WorksSort, bool),
) -> JfResult<HashMap<Uuid, SortKey>> {
    let (catalog, access) = (&jellyfin.inner.catalog, &caller.limits.access);
    let places = catalog.sort_keys(access, caller.token.profile, works, sort, None).await?;
    Ok(places.into_iter().map(|(work, place)| (work, place.key)).collect())
}

/// What `query` leaves out (`ExcludeItemIds`), taken from it when it's to
/// go once the works are shuffled and paged instead (`later`), as it does
/// for a shuffle paged past its start: from its start, the query leaves it
/// out, and the most it finds is counted after.
fn except_after(query: &mut WorksQuery, later: bool) -> HashSet<Uuid> {
    if later { std::mem::take(&mut query.except).into_iter().collect() } else { HashSet::new() }
}

/// A work a collection, a box set or a playlist holds, and its playlist
/// entry's id where it has one.
pub(crate) type Held = (Uuid, Option<Uuid>);

/// Of what a list holds, in its order, the page `q` asks for, sorted and
/// filtered as a library is, and how many there are: as Jellyfin 12 lists
/// what a folder holds (`UserViewBuilder.Filter`, then `SortAndPage`). Each
/// of `SortBy`'s sorts in turn, and what's alike by all of them, or without
/// any, in the list's own order. A work a playlist holds twice is there
/// twice.
pub(crate) async fn held(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    kinds: Vec<&'static str>,
    mut held: Vec<Held>,
) -> JfResult<(Vec<Held>, usize)> {
    let (catalog, access) = (&jellyfin.inner.catalog, &caller.limits.access);
    let query = works_query(jellyfin, caller, q, kinds, None, None).await?;
    // What's missing is in no list.
    let Some((mut query, having)) = query.zip(having_of(q)).filter(|_| q.flag("IsMissing") != Some(true)) else {
        return Ok((Vec::new(), 0));
    };
    let start = items::start_index(q);
    let mut sorts = sorts_of(q);
    let random = sorts.pop_if(|(sort, _)| *sort == WorksSort::Random).is_some();
    let except = except_after(&mut query, random && start > 0);
    // For a shuffle alone, nothing need be read: all of it is seen.
    let narrowed = items::filters_titles(q) || having != Having::default();
    let mut keys = Keys::new();
    if narrowed || !sorts.is_empty() {
        query.only = Some(held.iter().map(|(work, _)| *work).collect());
        query.without_copies = true;
        // Looked for in what's read, which may be seasons.
        let term = query.search.take();
        (query.offset, query.limit) = (0, catalog::QUERIED_AT_MOST);
        // With no sort, in no order: the list's is kept. A search's first is
        // how near they are, known once they're found.
        if let (None, Some(first)) = (&term, sorts.first()) {
            (query.sort, query.descending) = *first;
        }
        let page = catalog.query_works(access, &query).await?;
        let (read, mut works): (HashMap<_, _>, Vec<_>) =
            page.items.into_iter().map(|w| ((w.id, w.key.clone()), listed(w))).unzip();
        let first = match term {
            Some(term) => keep_found(jellyfin, caller, &term, None, &mut works).await?,
            None => read,
        };
        keep_having(jellyfin, caller, &having, &mut works).await?;
        let traits = items::Traits::of(q);
        if traits.played.is_some() {
            // A season is watched by its episodes, which its show has.
            let seasons: Vec<Uuid> = works.extract_if(.., |w| w.kind == "season").map(|w| w.id).collect();
            works.extend(items::named(jellyfin, caller, &seasons).await?);
        }
        traits.keep(jellyfin, caller, &mut works).await?;
        let kept: HashSet<Uuid> = works.into_iter().map(|w| w.id).collect();
        held.retain(|(work, _)| kept.contains(work));
        let kept: Vec<Uuid> = kept.into_iter().collect();
        keys = keys_after(jellyfin, caller, &sorts, first, &kept).await?;
    }
    if random {
        // Each entry has its own place, also of a work held twice. A smart
        // playlist's entries have their works' ids.
        let place = |(work, entry): &Held| match entry {
            Some(entry) if entry != work => Uuid::from_u128(entry.as_u128() ^ work.as_u128()),
            _ => *work,
        };
        shuffle(&mut held, seed_for(jellyfin, caller, q), place);
    }
    held.sort_by(|(a, _), (b, _)| by_keys(&sorts, &keys, *a, *b));
    Ok(page_of(held, &except, start, page_limit(q), |(work, _)| *work))
}

/// The kinds a library's or the libraries' filters, genres or studios are
/// of: those asked for, else what a library holds at its top.
fn filter_kinds(asked: Option<Vec<&'static str>>, library: Option<&Library>) -> Vec<String> {
    let kinds: Vec<&str> = match (asked, library) {
        (Some(kinds), _) => kinds,
        (None, Some(library)) if library.kind == "shows" => vec!["show"],
        (None, Some(_)) => vec!["movie"],
        (None, None) => vec!["movie", "show"],
    };
    kinds.into_iter().filter(|k| matches!(*k, "movie" | "show" | "episode")).map(str::to_owned).collect()
}

/// What `q` asks the filters, genres or studios of: `kinds`, those it
/// asks for, in `ParentId` (a library, or every one seen for `None`).
/// `None` when that's nothing here: another parent, or other kinds.
async fn asked_of(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    kinds: Option<Vec<&'static str>>,
) -> JfResult<Option<(Vec<String>, Option<Uuid>)>> {
    if let Some(user) = q.get("UserId") {
        check_user(caller, user)?;
    }
    let library = match q.get("ParentId") {
        Some(parent) => {
            let parent = parse(parent).ok_or(JfError::NotFound)?;
            match items::libraries(jellyfin, caller).await?.into_iter().find(|l| l.id == parent) {
                Some(library) => Some(library),
                None => return Ok(None),
            }
        }
        None => None,
    };
    let kinds = filter_kinds(kinds, library.as_ref());
    Ok((!kinds.is_empty()).then(|| (kinds, library.map(|l| l.id))))
}

/// The filters there are among what `ParentId` (a library, or every one
/// seen) holds of `kinds`; none for another parent.
async fn query_filters(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    kinds: Option<Vec<&'static str>>,
    legacy: bool,
) -> JfResult<catalog::QueryFilters> {
    let Some((kinds, library)) = asked_of(jellyfin, caller, q, kinds).await? else {
        return Ok(catalog::QueryFilters::default());
    };
    // Jellyfin's legacy query uses the root folder as an ancestor.
    // No library items have that ancestor. Filters2 has no such restriction.
    if legacy && library.is_none() {
        return Ok(catalog::QueryFilters::default());
    }
    let scope = library.map(|l| vec![l]);
    let mut filters = jellyfin.inner.catalog.query_filters(&caller.limits.access, &kinds, scope.as_deref()).await?;
    let mut labels = std::mem::take(&mut filters.labels);
    if !labels.is_empty() && sees_labels(jellyfin, caller).await? {
        // When both have the same name keep the label's spelling. Only
        // public tags look up all the variants beyond ASCII.
        labels.append(&mut filters.tags);
        labels.sort_by_cached_key(|tag| catalog::alike(tag));
        labels.dedup_by(|a, b| catalog::alike(a) == catalog::alike(b));
        filters.tags = labels;
    }
    Ok(filters)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct NameValue {
    name: String,
    value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryFiltersDto {
    genres: Vec<items::NameId>,
    tags: Vec<String>,
    audio_languages: Vec<NameValue>,
    subtitle_languages: Vec<NameValue>,
}

/// The languages of `codes`, each once whichever of its codes they are, with
/// its English name where it's known.
fn languages(codes: &[String]) -> Vec<NameValue> {
    let codes: BTreeSet<String> = codes.iter().map(|code| crate::languages::code_of(code)).collect();
    codes
        .into_iter()
        .map(|code| NameValue {
            name: crate::languages::name_of(&code).map_or_else(|| code.clone(), str::to_owned),
            value: code,
        })
        .collect()
}

/// `/Items/Filters2`: genres, public tags, visible labels and audio and subtitle languages there are to filter by.
async fn filters(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryFiltersDto>> {
    let kinds = items::kinds(&q);
    let streams = kinds.is_some();
    let filters = query_filters(&jellyfin, &caller, &q, kinds, false).await?;
    Ok(Json(QueryFiltersDto {
        genres: filters.genres.iter().map(|g| items::NameId::new(&jellyfin, "genre", g)).collect(),
        tags: filters.tags,
        audio_languages: if streams { languages(&filters.audio_languages) } else { Vec::new() },
        subtitle_languages: if streams { languages(&filters.subtitle_languages) } else { Vec::new() },
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryFiltersLegacy {
    genres: Vec<String>,
    tags: Vec<String>,
    official_ratings: Vec<String>,
    years: Vec<i64>,
}

/// `/Items/Filters`: the genres, tags, visible labels, age ratings and years there are
/// to filter by.
async fn filters_legacy(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryFiltersLegacy>> {
    let filters = query_filters(&jellyfin, &caller, &q, items::kinds_of_media(&q), true).await?;
    Ok(Json(QueryFiltersLegacy {
        genres: filters.genres,
        tags: filters.tags,
        official_ratings: filters.ratings,
        years: filters.years,
    }))
}

/// `/Items/{id}/Similar`: movies or shows like a movie or show the caller
/// sees, from the catalog's More like this; none for anything else.
async fn similar(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    q.check_limit()?;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let id = items::item_id(&jellyfin, &caller, &id)?.id;
    let limit = q.number("Limit").and_then(|n| u32::try_from(n).ok()).unwrap_or(LIKE);
    let like = jellyfin.inner.catalog.works_like(&caller.limits.access, id, limit, catalog::BoxSetFilms::First).await?;
    let works: Vec<Listed> =
        like.into_iter().filter(|w| matches!(w.kind.as_str(), "movie" | "show")).map(listed).collect();
    let items = items::build(&jellyfin, &caller, works, Fields::of(&q)).await?;
    Ok(Json(QueryResult::all(items)))
}

/// A person the caller sees through their works, as an item: none for one
/// in no work the profile sees.
pub(crate) async fn person(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<Item>> {
    let catalog = &jellyfin.inner.catalog;
    let counts = catalog.people_counts(&caller.limits.access, &[id]).await?;
    if counts.get(&id).is_none_or(|n| *n == 0) {
        return Ok(None);
    }
    let Some(person) = catalog.person(id).await? else { return Ok(None) };
    let tmdb = catalog.person_tmdb(id).await?.filter(|id| metadata_tmdb::extras::parse_id(id).is_some());
    Ok(Some(items::person_item(jellyfin, &person, tmdb)))
}

/// `/Persons`: people whose names have the words of `SearchTerm`,
/// credited in works the caller sees, the most credited first; none
/// without a search.
async fn persons(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Response> {
    q.check_limit()?;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let start = items::start_index(&q);
    let Some(term) = q.get("SearchTerm").map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(Json(QueryResult::<Item>::new(Vec::new(), 0, start)).into_response());
    };
    let found = jellyfin.inner.catalog.find_people(&caller.limits.access, term, PEOPLE_AT_MOST).await?;
    let total = found.len();
    let items: Vec<Item> = found
        .into_iter()
        .skip(start)
        .take(page_limit(&q))
        .map(|p| {
            let detail = catalog::PersonDetail {
                id: p.id,
                name: p.name,
                biography: None,
                born: None,
                died: None,
                birthplace: None,
                photo: p.photo,
            };
            items::person_item(&jellyfin, &detail, None)
        })
        .collect();
    Ok(Json(QueryResult::new(items, total, start)).into_response())
}

/// `/Genres`: the genres of what the caller sees, as [`names_listed`].
async fn genres(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    names_listed(&jellyfin, &caller, &q, "genre").await
}

/// `/Studios`: the studios and networks of what the caller sees, as
/// [`names_listed`].
async fn studios(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    names_listed(&jellyfin, &caller, &q, "studio").await
}

/// `/Artists` and `/Artists/AlbumArtists`: none, as there's no music yet.
async fn artists(caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    q.check_limit()?;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    Ok(Json(QueryResult::new(Vec::new(), 0, items::reported_start(&q)?)))
}

/// The genres or studios (`kind`) of the works of `IncludeItemTypes`, or of
/// all but `ExcludeItemTypes`, in `ParentId`, each once whatever its case, by name, narrowed by
/// `SearchTerm`, `NameStartsWith`, `NameStartsWithOrGreater` and
/// `NameLessThan`. None are favorites or rated: only titles are.
async fn names_listed(jellyfin: &Jellyfin, caller: &Caller, q: &Q, kind: &str) -> JfResult<Json<QueryResult<Item>>> {
    q.check_limit()?;
    let asked = asked_of(jellyfin, caller, q, items::kinds(q)).await?;
    let excluded = items::excluded(q);
    let asked = asked.map(|(mut kinds, library)| {
        kinds.retain(|kind| !excluded.contains(&kind.as_str()));
        (kinds, library)
    });
    let none = items::Traits::of(q).by_my_list_or_rating();
    let Some((kinds, library)) = asked.filter(|(kinds, _)| !none && !kinds.is_empty()) else {
        return Ok(Json(items::paged(Vec::new(), q)));
    };
    let names = jellyfin.inner.catalog.tag_names_of(&caller.limits.access, kind, Some(&kinds), library).await?;
    let bound = |name: &str| q.get(name).map(|v| catalog::alike(v.trim()));
    let (term, starts) = (bound("SearchTerm"), bound("NameStartsWith"));
    let (from, before) = (bound("NameStartsWithOrGreater"), bound("NameLessThan"));
    // By their names lowered, which also makes one of a name in two cases.
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    for name in names {
        let key = catalog::alike(&name);
        if term.as_ref().is_none_or(|t| key.contains(t.as_str()))
            && starts.as_ref().is_none_or(|s| key.starts_with(s.as_str()))
            && from.as_ref().is_none_or(|f| key >= *f)
            && before.as_ref().is_none_or(|b| key < *b)
        {
            found.entry(key).or_insert(name);
        }
    }
    let mut names: Vec<String> = found.into_values().collect();
    if first_descends(q) {
        names.reverse();
    }
    Ok(Json(items::paged(names, q).map(|name| items::name_item(jellyfin, kind, &name))))
}

/// The genre or studio `id` is, as an item, among those the caller sees:
/// apps open one by its id to name the page of its titles.
pub(crate) async fn genre_or_studio(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<Item>> {
    let named = tag_of(jellyfin, caller, id).await?;
    // The first of its spellings, as a list of every library has it.
    Ok(named.and_then(|(kind, names)| names.first().map(|name| items::name_item(jellyfin, kind, name))))
}

/// `/Items`' list of Live TV: with `IncludeItemTypes` only `TvChannel` or
/// only `LiveTvProgram` (`Program`), the channels, or the programs on now
/// or later, that its search and its filters keep ([`Asks`]), every one
/// with none, for a profile that watches Live TV. `None` for any other
/// request.
pub(crate) async fn live_items(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Option<Response>> {
    let types = q.list("IncludeItemTypes");
    let [one] = types.as_slice() else { return Ok(None) };
    let Some(kind) = items::live_kind(one) else { return Ok(None) };
    // Those named by `Ids` are found as `/Items` finds them.
    if !q.list("Ids").is_empty() {
        return Ok(None);
    }
    let found = match Asks::of(jellyfin, q).await? {
        Some(asks) if kind == "program" => live_tv::list_programs(jellyfin, caller, &asks).await?,
        Some(asks) => {
            let page = items::offset_and_limit(q, items::LIMIT_AT_MOST);
            live_tv::list_channels(jellyfin, caller, &asks, page).await?
        }
        None => QueryResult::new(Vec::new(), 0, items::start_index(q)),
    };
    Ok(Some(Json(found).into_response()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swiftfins_sorts_are_the_catalogs() {
        let sorts = |by: &str, order: &str| sorts_of(&Q::from_pairs(&[("sortBy", by), ("sortOrder", order)]));
        assert_eq!(sorts("CommunityRating", "Descending"), [(WorksSort::AudienceRating, true)]);
        assert_eq!(sorts("Random", "Ascending"), [(WorksSort::Random, false)]);
        assert_eq!(sorts("Runtime,SortName", "Ascending"), [(WorksSort::Runtime, false), (WorksSort::Name, false)]);
        assert_eq!(sorts("PlayCount", "Descending"), [(WorksSort::ItemPlayCount, true)]);
        assert_eq!(sorts("DatePlayed", "Descending"), [(WorksSort::ItemDatePlayed, true)]);
        assert_eq!(sorts("IsUnplayed", "Ascending"), [(WorksSort::Watched, true)]);
        assert_eq!(sorts("SortName", "Ascending"), [(WorksSort::Name, false)]);
        // Skipped, each other keeping its own order.
        assert_eq!(sorts("VideoBitRate", "Ascending"), []);
        assert_eq!(sorts("VideoBitRate,SortName", "Ascending,Descending"), [(WorksSort::Name, true)]);
        // One said twice sorts once, and what follows a shuffle nothing.
        assert_eq!(sorts("SeriesSortName,SortName", ""), [(WorksSort::Name, false)]);
        assert_eq!(sorts("Random,SortName", ""), [(WorksSort::Random, false)]);
        // A search's nearest come before what's asked.
        let searched = |by: &str| sorts_of(&Q::from_pairs(&[("searchTerm", "heat"), ("sortBy", by)]));
        assert_eq!(searched(""), [(WorksSort::Nearest, false)]);
        assert_eq!(searched("Random"), [(WorksSort::Nearest, false), (WorksSort::Random, false)]);
        assert_eq!(searched("IsFolder,ProductionYear,Studio,Runtime").len(), SORTS_AT_MOST);
        // Four at most, and the shuffle after them.
        let many: Vec<WorksSort> =
            sorts("IsFolder,ProductionYear,Studio,Runtime,PlayCount,Random", "").into_iter().map(|(s, _)| s).collect();
        let kept = [WorksSort::Folders, WorksSort::Year, WorksSort::Studio, WorksSort::Runtime, WorksSort::Random];
        assert_eq!(many, kept);
    }

    #[test]
    fn a_shuffle_is_its_seeds() {
        let ids: Vec<Uuid> = (0..50).map(Uuid::from_u128).collect();
        let shuffled = |seed: u64, of: &[Uuid]| {
            let mut works = of.to_vec();
            shuffle(&mut works, seed, |w| *w);
            works
        };
        let one = shuffled(7, &ids);
        assert_eq!(one, shuffled(7, &ids), "the same seed, the same order");
        assert_ne!(one, ids);
        assert_ne!(one, shuffled(8, &ids));
        let mut sorted = one.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, ids, "every one, once");
        // A work's place among the others holds with some left out.
        let fewer: Vec<Uuid> = ids.iter().copied().filter(|id| id.as_u128() % 3 != 0).collect();
        let kept: Vec<Uuid> = one.iter().copied().filter(|id| id.as_u128() % 3 != 0).collect();
        assert_eq!(shuffled(7, &fewer), kept);
    }

    #[test]
    fn shuffled_pages_neither_repeat_nor_skip_whatever_is_excluded() {
        let ids: Vec<Uuid> = (0..25).map(Uuid::from_u128).collect();
        let mut works = ids.clone();
        shuffle(&mut works, 3, |w| *w);
        let page = |start: usize, except: &[Uuid]| {
            page_of(works.clone(), &except.iter().copied().collect(), start, 10, |w| *w)
        };
        // Paged by `StartIndex`, with what's shown excluded too.
        let (first, total) = page(0, &[]);
        assert_eq!(total, 25);
        let (second, total) = page(10, &first);
        assert_eq!((second.as_slice(), total), (&works[10..20], 25), "the next ten, the same total");
        let shown: Vec<Uuid> = first.iter().chain(&second).copied().collect();
        let (third, _) = page(20, &shown);
        assert_eq!(third, &works[20..]);
        // By `ExcludeItemIds` alone, as Swiftfin pages.
        let (rest, total) = page(0, &shown);
        assert_eq!((rest.as_slice(), total), (&works[20..], 5));
        // Excluded after the start: left out, and the page filled from further on.
        let (later, total) = page(10, &[works[12]]);
        assert_eq!(total, 24);
        assert_eq!(later.len(), 10);
        assert!(!later.contains(&works[12]) && later.contains(&works[20]));
    }

    #[test]
    fn names_split_only_on_pipes_as_jellyfin_does() {
        // Jellyfin binds `Genres`, `Studios`, `Tags` and `OfficialRatings`
        // as lists joined by `|` (its web client) or repeated (the Kotlin
        // and Swift SDKs): a comma is part of a name.
        let q = Q::from_pairs(&[("Genres", "Action|Comedy"), ("genres", "Sci-Fi"), ("Studios", "Universal, Inc.")]);
        assert_eq!(q.names("Genres"), ["Action", "Comedy", "Sci-Fi"]);
        assert_eq!(q.names("Studios"), ["Universal, Inc."]);
    }
}
