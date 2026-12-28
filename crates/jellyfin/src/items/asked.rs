//! What a request asks of a list of items (jellyfin.md#browsing): the kinds
//! of items, the filters on their names and watch state, and the page. Its
//! sorts and the filters only the catalog's query answers are read in
//! [`crate::browse`].

use std::collections::HashMap;

use catalog::{Having, PeopleData, ShowCounts};
use live::NameBounds;
use uuid::Uuid;

use super::{LIKED_FROM, Listed, QueryResult};
use crate::browse;
use crate::client::Q;
use crate::{Caller, Jellyfin, JfResult};

/// The most items one answer lists.
pub(crate) const LIMIT_AT_MOST: usize = 2000;
/// What `/Items` filters on that only works have: channels and programs
/// never match it ([`of_works_only`]).
const WORKS_ONLY: &[&str] = &[
    "GenreIds",
    "PersonIds",
    "Person",
    "PersonTypes",
    "Studios",
    "StudioIds",
    "Tags",
    "AlbumIds",
    "ArtistIds",
    "MinCommunityRating",
    "MinCriticRating",
    "MinPremiereDate",
    "MaxPremiereDate",
    "HasSubtitles",
    "MinWidth",
    "MinHeight",
    "HasOverview",
    "HasImdbId",
    "HasTmdbId",
    "HasOfficialRating",
    "IsLocked",
    "HasTrailer",
    "IsHd",
    "Is4K",
    "VideoTypes",
    "SeriesStatus",
];

/// The kinds the catalog's works can be listed as.
pub(crate) const LISTED_KINDS: &[&str] = &["movie", "show", "season", "episode"];

/// What `IncludeItemTypes` asks for, as the catalog's kinds: `None` for
/// everything, when it isn't there.
pub(crate) fn kinds(q: &Q) -> Option<Vec<&'static str>> {
    let asked = q.list("IncludeItemTypes");
    (!asked.is_empty()).then(|| catalog_kinds(&asked))
}

/// The kinds `ExcludeItemTypes` leaves out, which Jellyfin reads only
/// without `IncludeItemTypes`.
pub(crate) fn excluded(q: &Q) -> Vec<&'static str> {
    if q.list("IncludeItemTypes").is_empty() { catalog_kinds(&q.list("ExcludeItemTypes")) } else { Vec::new() }
}

/// Jellyfin's `types` as the catalog's kinds, those it has.
fn catalog_kinds(types: &[String]) -> Vec<&'static str> {
    types
        .iter()
        .filter_map(|t| match t.to_ascii_lowercase().as_str() {
            "movie" => Some("movie"),
            "series" => Some("show"),
            "season" => Some("season"),
            "episode" => Some("episode"),
            _ => None,
        })
        .collect()
}

/// The kinds of media Jellyfin sorts items by.
const MEDIA_TYPES: [&str; 5] = ["Unknown", "Video", "Audio", "Photo", "Book"];

/// The kind of media a work of `kind` is, as Jellyfin has it: a show or a
/// season only holds what plays.
pub(super) fn media_of(kind: &str) -> &'static str {
    if is_folder(kind) { "Unknown" } else { "Video" }
}

/// Whether a work of `kind` holds others, as Jellyfin's folders do.
pub(super) fn is_folder(kind: &str) -> bool {
    matches!(kind, "show" | "season")
}

/// What `MediaTypes` asks for, of the types Jellyfin knows: `None` for any,
/// when it isn't there or names none of them.
fn media_types(q: &Q) -> Option<Vec<String>> {
    let mut asked = q.list("MediaTypes");
    asked.retain(|t| MEDIA_TYPES.iter().any(|known| known.eq_ignore_ascii_case(t)));
    (!asked.is_empty()).then_some(asked)
}

/// Whether `MediaTypes` asks for items of `media`.
pub(crate) fn wants_media(q: &Q, media: &str) -> bool {
    media_types(q).is_none_or(|asked| asked.iter().any(|t| t.eq_ignore_ascii_case(media)))
}

/// The kinds asked for by `IncludeItemTypes` and `MediaTypes` together:
/// `None` for everything, when neither is there. For the routes that have
/// both; Jellyfin's others (`/Items/Latest`, `/Genres`) take no
/// `MediaTypes`.
pub(crate) fn kinds_of_media(q: &Q) -> Option<Vec<&'static str>> {
    let kinds = kinds(q);
    if media_types(q).is_none() {
        return kinds;
    }
    let mut kinds = kinds.unwrap_or_else(|| LISTED_KINDS.to_vec());
    kinds.retain(|kind| wants_media(q, media_of(kind)));
    Some(kinds)
}

/// The kinds to list for `q`, `whole` when it asks for none: seasons only
/// where `IncludeItemTypes` names them. Where shows are of the whole, so
/// are their episodes when it [`asks_episodes`].
pub(crate) fn listed_kinds(q: &Q, whole: &[&'static str]) -> Vec<&'static str> {
    let mut asked = kinds_of_media(q).unwrap_or_else(|| {
        let mut whole = whole.to_vec();
        if asks_episodes(q) && whole.contains(&"show") && !whole.contains(&"episode") {
            whole.push("episode");
        }
        whole
    });
    if q.list("IncludeItemTypes").is_empty() {
        let excluded = excluded(q);
        asked.retain(|k| *k != "season" && !excluded.contains(k));
    }
    // A show or a season is never begun itself, here.
    let folders = if Traits::of(q).resumable { Some(false) } else { of_folders(q) };
    asked.retain(|k| folders.is_none_or(|folders| is_folder(k) == folders));
    asked
}

/// Whether a filter keeps what a show's episodes can be and a show can't,
/// so that both are looked through: `Filters=IsNotFolder`, begun but not
/// finished (`IsResumable`), of a season by its number (`ParentIndexNumber`),
/// or with video of a minimum width or height.
pub(crate) fn asks_episodes(q: &Q) -> bool {
    of_folders(q) == Some(false)
        || Traits::of(q).resumable
        || ["ParentIndexNumber", "MinWidth", "MinHeight"]
            .iter()
            .any(|key| q.get(key).is_some_and(|v| !v.trim().is_empty()))
}

/// Whether `Filters` asks for what holds other items (`IsFolder`), or for
/// what doesn't (`IsNotFolder`).
pub(crate) fn of_folders(q: &Q) -> Option<bool> {
    let filters = q.list("Filters");
    let has = |name: &str| filters.iter().any(|f| f.eq_ignore_ascii_case(name));
    if has("IsNotFolder") { Some(false) } else { has("IsFolder").then_some(true) }
}

/// Of the `kinds` a library's works are gathered for, those that can be
/// what `IsMissing=true` asks for: its seasons with nothing here, as its
/// episodes are read only where they are. No library is read for the rest.
pub(super) fn gathered_kinds<'a>(q: &Q, kinds: &'a [&'static str]) -> &'a [&'static str] {
    match (q.flag("IsMissing"), kinds.contains(&"season")) {
        (Some(true), true) => &["season"],
        (Some(true), false) => &[],
        _ => kinds,
    }
}

/// Jellyfin 12 tests only virtual versus nonvirtual, even for a mixed
/// list. All four location types together impose no condition.
pub(crate) fn virtual_location(q: &Q) -> Option<bool> {
    let types = q.list("LocationTypes");
    (1..4).contains(&types.len()).then(|| types.iter().any(|t| t.eq_ignore_ascii_case("Virtual")))
}

/// Whether `/Items` with no `ParentId` looks for titles in every library,
/// rather than list the libraries (jellyfin.md#browsing): with `Recursive`,
/// or, as in Jellyfin 12 (`InternalItemsQuery.HasFilters`), with a filter.
/// Only one that's applied here counts: the rest would list everything.
/// `MaxOfficialRating` alone doesn't, there as here.
pub(super) fn searches(q: &Q) -> bool {
    q.flag("Recursive") == Some(true)
        || kinds_of_media(q).is_some()
        || filters(q)
        || browse::having_of(q).is_none_or(|h| Having { age_at_most: None, ..h } != Having::default())
}

/// Whether `q` has a filter applied here, its kinds and those of
/// [`browse::having_of`] apart.
fn filters(q: &Q) -> bool {
    filters_titles(q)
        || of_folders(q).is_some()
        || !q.list("ExcludeItemTypes").is_empty()
        || q.flag("IsMissing").is_some()
        || virtual_location(q).is_some()
}

/// Whether `q` has a filter of [`filters`] on more than what kind of item
/// a title is and whether it's here.
pub(crate) fn filters_titles(q: &Q) -> bool {
    Traits::of(q).any()
        || query_only(q)
        || ["Years", "ExcludeItemIds"].iter().any(|name| !q.list(name).is_empty())
        || ["IsMovie", "IsSeries"].iter().any(|name| q.flag(name).is_some())
        || search_term(q).is_some()
        || name_bounds(q) != NameBounds::default()
}

/// Live TV's kinds of items as `/Items` names them, `tvchannel` and
/// `program`, by each name Jellyfin has for them: `None` for other types.
pub(crate) fn live_kind(item_type: &str) -> Option<&'static str> {
    match item_type.to_ascii_lowercase().as_str() {
        "tvchannel" | "livetvchannel" => Some("tvchannel"),
        "program" | "livetvprogram" | "tvprogram" => Some("program"),
        _ => None,
    }
}

pub(super) fn wants(kinds: Option<&[&str]>, kind: &str) -> bool {
    kinds.is_none_or(|k| k.contains(&kind))
}

/// Whether `q` asks for what only works have, which no channel or program
/// does: a person, a studio, a label, a language, a date.
pub(crate) fn of_works_only(q: &Q) -> bool {
    // A flag asked false (`IsHd=false`) a channel meets.
    WORKS_ONLY.iter().any(|name| q.get(name).is_some_and(|v| !v.eq_ignore_ascii_case("false")))
        || !q.list("AudioLanguages").is_empty()
        || !subtitle_languages(q).is_empty()
        || q.flag("IsMissing") == Some(true)
        || virtual_location(q) == Some(true)
        || !wants_media(q, "Video")
}

/// `SearchTerm` as names are compared, as much of it as Bosh's own search
/// takes: `None` when it's blank.
pub(crate) fn search_term(q: &Q) -> Option<String> {
    let term: String = q.get("SearchTerm")?.trim().chars().take(catalog::QUERY_AT_MOST).collect();
    Some(catalog::alike(&term)).filter(|t| !t.is_empty())
}

/// Where a sort name starts (`NameStartsWith`) and the names it's before
/// (`NameLessThan`) or from (`NameStartsWithOrGreater`), as sort names are
/// compared. A blank one asks nothing, as in Jellyfin.
pub(crate) fn name_bounds(q: &Q) -> NameBounds {
    bounds_by(q, catalog::sort_title, catalog::alike)
}

/// [`name_bounds`] as asked, which channels are kept by
/// ([`NameBounds::keep_channel`]).
pub(crate) fn channel_bounds(q: &Q) -> NameBounds {
    bounds_by(q, str::to_owned, str::to_owned)
}

fn bounds_by(q: &Q, start: fn(&str) -> String, other: fn(&str) -> String) -> NameBounds {
    let bound = |name: &str, key: fn(&str) -> String| q.get(name).map(|v| key(v.trim())).filter(|v| !v.is_empty());
    NameBounds {
        starts_with: bound("NameStartsWith", start),
        before: bound("NameLessThan", other),
        from: bound("NameStartsWithOrGreater", other),
    }
}

/// Whether a filter is asked for that only the catalog's query answers,
/// which keeps nothing of works gathered from their shows: one of
/// [`QUERY_ONLY`], or a genre as the guide judges programs (set false,
/// those keep everything).
pub(crate) fn query_only(q: &Q) -> bool {
    QUERY_ONLY.iter().any(|name| !q.list(name).is_empty())
        || !subtitle_languages(q).is_empty()
        || browse::KIND_FLAGS.iter().any(|(name, _)| q.flag(name) == Some(true))
}

/// The lists of [`query_only`], but for [`subtitle_languages`].
const QUERY_ONLY: &[&str] =
    &["Genres", "GenreIds", "Tags", "OfficialRatings", "AudioLanguages", "PersonIds", "Studios", "StudioIds"];

/// `SubtitleLanguages`, which Jellyfin doesn't read where there are to be
/// no subtitles at all.
pub(crate) fn subtitle_languages(q: &Q) -> Vec<String> {
    if q.flag("HasSubtitles") == Some(false) { Vec::new() } else { q.list("SubtitleLanguages") }
}

/// What `Filters` (`IsResumable`, `IsPlayed`, `IsUnplayed`, `IsFavorite`,
/// `Likes`, `Dislikes`, `IsFavoriteOrLikes`), `IsPlayed`, `IsResumable` and `IsFavorite` keep, by the
/// profile's watch state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Traits {
    pub(crate) played: Option<bool>,
    pub(crate) resumable: bool,
    /// In My List, or not.
    pub(crate) favorite: Option<bool>,
    /// Rated as a like.
    pub(crate) likes: bool,
    /// Rated, but not as a like.
    pub(crate) dislikes: bool,
    /// In My List or rated as a like.
    pub(crate) favorite_or_likes: bool,
}

impl Traits {
    pub(crate) fn of(q: &Q) -> Self {
        let filters: Vec<String> = q.list("Filters").iter().map(|f| f.to_ascii_lowercase()).collect();
        let has = |name: &str| filters.iter().any(|f| f == name);
        let played = q.flag("IsPlayed").or_else(|| {
            if has("isplayed") {
                Some(true)
            } else if has("isunplayed") {
                Some(false)
            } else {
                None
            }
        });
        Self {
            played,
            resumable: has("isresumable") || q.flag("IsResumable") == Some(true),
            favorite: if has("isfavorite") { Some(true) } else { q.flag("IsFavorite") },
            likes: has("likes"),
            dislikes: has("dislikes"),
            favorite_or_likes: has("isfavoriteorlikes"),
        }
    }

    /// Whether they keep only what's in My List or rated, as only titles
    /// are.
    pub(crate) fn by_my_list_or_rating(self) -> bool {
        self.favorite == Some(true) || self.likes || self.dislikes || self.favorite_or_likes
    }

    /// Whether they keep anything out.
    pub(crate) fn any(self) -> bool {
        self.played.is_some()
            || self.resumable
            || self.favorite.is_some()
            || self.likes
            || self.dislikes
            || self.favorite_or_likes
    }

    /// Keeps the works they keep.
    pub(crate) async fn keep(self, jellyfin: &Jellyfin, caller: &Caller, works: &mut Vec<Listed>) -> JfResult<()> {
        if !self.any() {
            return Ok(());
        }
        let catalog = &jellyfin.inner.catalog;
        let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
        let data = catalog.people_data(caller.token.profile, &ids).await?;
        let listed = |w: &Listed| data.get(&w.id).is_some_and(PeopleData::is_favorite);
        let rating = |w: &Listed| data.get(&w.id).and_then(PeopleData::exact_rating);
        let liked = |w: &Listed| rating(w).is_some_and(|r| r >= LIKED_FROM);
        if let Some(favorite) = self.favorite {
            works.retain(|w| listed(w) == favorite);
        }
        if self.likes {
            works.retain(|w| liked(w));
        }
        if self.dislikes {
            works.retain(|w| rating(w).is_some_and(|r| r < LIKED_FROM));
        }
        if self.favorite_or_likes {
            works.retain(|w| listed(w) || liked(w));
        }
        if self.resumable {
            // As Continue Watching has it: not a work taken off it.
            works.retain(|w| data.get(&w.id).is_some_and(|d| d.resume.is_some() && !d.hidden));
        }
        if let Some(played) = self.played {
            let counts = show_counts_of(jellyfin, caller, works).await?;
            works.retain(|w| is_played(w, &data, &counts) == played);
        }
        Ok(())
    }
}

/// The counts of the shows among `works`, as the caller's profile sees
/// their episodes, for [`is_played`].
async fn show_counts_of(jellyfin: &Jellyfin, caller: &Caller, works: &[Listed]) -> JfResult<HashMap<Uuid, ShowCounts>> {
    let shows: Vec<Uuid> = works.iter().filter(|w| w.kind == "show").map(|w| w.id).collect();
    if shows.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(jellyfin.inner.catalog.show_counts(&caller.limits.access, caller.token.profile, &shows).await?)
}

/// Whether the profile has watched a work: a show or a season, every
/// episode of it here.
fn is_played(work: &Listed, data: &HashMap<Uuid, PeopleData>, counts: &HashMap<Uuid, ShowCounts>) -> bool {
    match work.kind.as_str() {
        "show" => counts.get(&work.id).is_some_and(|c| super::all_played(c.here, c.watched)),
        "season" => work.season.as_ref().is_some_and(|s| super::all_played(s.here, s.watched)),
        _ => data.get(&work.id).is_some_and(|d| d.watched),
    }
}

/// The most items a page asks for, up to [`LIMIT_AT_MOST`].
pub(crate) fn page_limit(q: &Q) -> usize {
    q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(LIMIT_AT_MOST).min(LIMIT_AT_MOST)
}

/// The `StartIndex` asked for, which answers give back as asked, past the
/// end too.
pub(crate) fn start_index(q: &Q) -> usize {
    usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0)
}

/// What the catalog's queries page by: the `StartIndex` and the `Limit`
/// asked for, or `unsaid` without a `Limit`.
pub(crate) fn offset_and_limit(q: &Q, unsaid: usize) -> (u32, u32) {
    let limit = if q.number("Limit").is_some() { page_limit(q) } else { unsaid };
    (u32::try_from(start_index(q)).unwrap_or(u32::MAX), u32::try_from(limit).unwrap_or(u32::MAX))
}

/// The page of `items` that `StartIndex` and `Limit` ask for.
pub(crate) fn paged<T>(items: Vec<T>, q: &Q) -> QueryResult<T> {
    let total = items.len();
    let start = start_index(q);
    QueryResult::new(items.into_iter().skip(start).take(page_limit(q)).collect(), total, start)
}
