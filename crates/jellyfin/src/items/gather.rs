//! The works `/Items` finds (jellyfin.md#browsing): by the catalog's query
//! where it answers ([`crate::browse`]), else gathered from the libraries
//! and their shows, and filtered, sorted and paged here.

use std::collections::{HashMap, HashSet};

use catalog::{EpisodesOf, Library, SortKey, WorkSummary, WorksSort};
use live::NameBounds;
use serde::Serialize;
use uuid::Uuid;

use super::asked::{gathered_kinds, is_folder, searches, wants};
use super::libraries::as_views;
use super::{
    Fields, Item, LIMIT_AT_MOST, LISTED_KINDS, QueryResult, Traits, build, excluded, kinds_of_media, libraries,
    libraries_in_order, listed_kinds, live_kind, name_bounds, of_folders, page_limit, paged, query_only, search_term,
    start_index,
};
use crate::browse;
use crate::client::Q;
use crate::ids::parse;
use crate::live_tv::Asks;
use crate::play::Named;
use crate::shows::{self, Episode, Season, Tree};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// The most works a listing reads.
pub(super) const WALK_AT_MOST: usize = 100_000;

/// A work as a listing has it.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) id: Uuid,
    /// The catalog's: `movie`, `show`, `season` or `episode`.
    pub(crate) kind: String,
    pub(crate) title: String,
    /// Its sort name, as apps are told it.
    pub(crate) sort_title: String,
    /// What it's sorted by: its sort title, or a season's or an episode's
    /// place in its show.
    pub(crate) sort_key: String,
    pub(crate) year: Option<i64>,
    pub(crate) library: Option<Uuid>,
    /// A season's place in its show, and an episode's.
    pub(crate) season: Option<Season>,
    pub(crate) episode: Option<Episode>,
    /// A show standing for this many of its newest episodes (Latest).
    pub(crate) count: Option<i64>,
    /// The version it was asked for as, by its media source's id: its first
    /// source, whose length and file are the item's.
    pub(crate) version: Option<Uuid>,
}

impl Listed {
    pub(crate) fn of(summary: WorkSummary, library: Option<Uuid>) -> Self {
        Self {
            id: summary.id,
            kind: summary.kind,
            title: summary.title,
            sort_key: summary.sort_title.clone(),
            sort_title: summary.sort_title,
            year: summary.year,
            library,
            season: None,
            episode: None,
            count: None,
            version: None,
        }
    }

    /// The show it's of: its own id for a show.
    pub(super) fn show(&self) -> Option<Uuid> {
        match self.kind.as_str() {
            "show" => Some(self.id),
            "season" => self.season.as_ref().map(|s| s.show),
            "episode" => self.episode.as_ref().map(|e| e.row.show),
            _ => None,
        }
    }

    /// What it's called, for a search: a double file's episode by its
    /// second's title too.
    pub(crate) fn titles(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.title).chain(self.episode.iter().flat_map(|e| &e.others)).map(String::as_str)
    }

    /// Its name as names are sorted: "The Matrix" is under M, and a movie or
    /// show its owner filed under another letter is under that.
    fn sort_name(&self) -> String {
        match self.kind.as_str() {
            "movie" | "show" => catalog::alike(&self.sort_title),
            _ => catalog::sort_title(&self.title),
        }
    }

    /// How near its titles are to `term`, for what the catalog has no names
    /// of ([`browse::keep_found`]).
    pub(crate) fn nearest(&self, term: &str) -> SortKey {
        let sorted: Vec<String> = self.titles().map(catalog::sort_title).collect();
        catalog::nearest_key(&self.kind, self.titles().chain(sorted.iter().map(String::as_str)), term)
    }

    /// A season's or an episode's place in its show, specials first, as the
    /// catalog has it; none for a movie or a show.
    fn place(&self) -> Option<i64> {
        // More than a season has episodes, or a show seasons.
        const MANY: i64 = 1_000_000;
        match (&self.season, &self.episode) {
            (Some(season), _) => Some(season.number * MANY),
            (_, Some(episode)) => Some(episode.row.season_number * MANY + episode.row.number.unwrap_or(0)),
            _ => None,
        }
    }

    /// When it aired or was released, `YYYY-MM-DD`, where its listing
    /// knows.
    fn date(&self) -> Option<&str> {
        match (&self.season, &self.episode) {
            (Some(season), _) => season.date.as_deref(),
            (_, Some(episode)) => episode.row.date.as_deref(),
            _ => None,
        }
    }
}

/// The top-level works of `library`, by sort title, up to
/// [`WALK_AT_MOST`]. In one page: each page reads the whole library's
/// sort keys.
async fn walk(jellyfin: &Jellyfin, caller: &Caller, library: Uuid, into: &mut Vec<Listed>) -> JfResult<()> {
    let limit = u32::try_from(WALK_AT_MOST).unwrap_or(u32::MAX);
    let page = jellyfin.inner.catalog.library_works(&caller.limits.access, library, None, limit, false).await?;
    into.extend(page.items.into_iter().map(|w| Listed::of(w, Some(library))));
    Ok(())
}

/// Every season of every show in `shows`, as listed.
async fn seasons_of(jellyfin: &Jellyfin, caller: &Caller, shows: &[Listed], into: &mut Vec<Listed>) -> JfResult<()> {
    for show in shows.iter().filter(|s| s.kind == "show") {
        if into.len() >= WALK_AT_MOST {
            break;
        }
        if let Some(tree) = shows::tree(jellyfin, caller, show.id).await? {
            into.extend(tree.seasons());
        }
    }
    Ok(())
}

/// The episodes with a copy in `library`, of every show, as listed.
async fn library_episodes(jellyfin: &Jellyfin, caller: &Caller, library: Uuid) -> JfResult<Vec<Listed>> {
    let rows =
        jellyfin.inner.catalog.episodes(&caller.limits.access, EpisodesOf::Library(library), false, None, None).await?;
    Ok(shows::fold(rows).iter().take(WALK_AT_MOST).map(shows::episode_listed).collect())
}

/// The works of `kinds` in a library, as `/Items` asks for them: a movie
/// library's movies, a show library's shows, and with `Recursive`, its
/// shows' seasons and episodes.
async fn library_works(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: &Library,
    kinds: &[&str],
    recursive: bool,
    into: &mut Vec<Listed>,
) -> JfResult<()> {
    if library.kind == "movies" {
        if kinds.contains(&"movie") {
            walk(jellyfin, caller, library.id, into).await?;
        }
        return Ok(());
    }
    let mut shows = Vec::new();
    let seasons = recursive && kinds.contains(&"season");
    if kinds.contains(&"show") || seasons {
        walk(jellyfin, caller, library.id, &mut shows).await?;
    }
    if seasons {
        seasons_of(jellyfin, caller, &shows, into).await?;
    }
    if kinds.contains(&"show") {
        into.append(&mut shows);
    }
    if recursive && kinds.contains(&"episode") {
        into.extend(library_episodes(jellyfin, caller, library.id).await?);
    }
    Ok(())
}

/// The children of a show or season (`ParentId`): a show's seasons, and
/// with `Recursive` its episodes too; a season's episodes.
async fn children(
    jellyfin: &Jellyfin,
    caller: &Caller,
    parent: &Listed,
    kinds: Option<&[&str]>,
    recursive: bool,
    into: &mut Vec<Listed>,
) -> JfResult<()> {
    match parent.kind.as_str() {
        "show" => {
            let Some(tree) = shows::tree(jellyfin, caller, parent.id).await? else { return Ok(()) };
            if wants(kinds, "season") {
                into.extend(tree.seasons());
            }
            if recursive && wants(kinds, "episode") {
                into.extend(tree.episodes.iter().map(shows::episode_listed));
            }
        }
        "season" => {
            let Some(show) = parent.show() else { return Ok(()) };
            let Some(tree) = shows::tree(jellyfin, caller, show).await? else { return Ok(()) };
            if wants(kinds, "episode") {
                into.extend(tree.episodes.iter().filter(|e| e.row.season == parent.id).map(shows::episode_listed));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The works `ids` names that the caller sees, in that order, as listed.
/// A season or an episode is found through its show, whose access is
/// theirs: one with nothing here has no library of its own.
pub(crate) async fn named(jellyfin: &Jellyfin, caller: &Caller, ids: &[Uuid]) -> JfResult<Vec<Listed>> {
    let catalog = &jellyfin.inner.catalog;
    let parents = catalog.parents(ids).await?;
    let others: Vec<Uuid> = ids.iter().filter(|id| !parents.contains_key(id)).copied().collect();
    let mut summaries = catalog.work_summaries(&caller.limits.access, &others).await?;
    let mut trees: HashMap<Uuid, Option<Tree>> = HashMap::new();
    let mut found = Vec::with_capacity(ids.len());
    let mut seen = HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(**id)) {
        if let Some((_, show)) = parents.get(id) {
            if !trees.contains_key(show) {
                let tree = shows::tree(jellyfin, caller, *show).await?;
                trees.insert(*show, tree);
            }
            if let Some(Some(tree)) = trees.get(show)
                && let Some(listed) = tree.season_listed(*id).or_else(|| tree.episode_listed(*id))
            {
                found.push(listed);
            }
        } else if let Some(summary) = summaries.remove(id).filter(|w| LISTED_KINDS.contains(&w.kind.as_str())) {
            found.push(Listed::of(summary, None));
        }
    }
    Ok(found)
}

/// What [`super::items`] finds but Live TV's lists and collections, box sets and
/// playlists.
pub(crate) async fn found(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<QueryResult<Listing>> {
    let kinds = kinds_of_media(q);
    let kinds = kinds.as_deref();
    let recursive = q.flag("Recursive") == Some(true);
    let libraries = libraries(jellyfin, caller).await?;
    let mut works: Vec<Listed> = Vec::new();
    let mut ids: Vec<Uuid> = Vec::new();
    let mut live = HashMap::new();
    let mut within = None;
    if !q.list("Ids").is_empty() {
        let asked = q.list("Ids").into_iter().filter_map(|id| jellyfin.item_named(caller.token.id, &id));
        let asked: Vec<Named> = asked.take(LIMIT_AT_MOST).collect();
        ids = asked.iter().map(|item| item.id).collect();
        // In the order asked.
        works = named(jellyfin, caller, &ids).await?;
        for item in asked.iter().filter(|item| item.copy.is_some()) {
            if let Some(work) = works.iter_mut().find(|w| w.id == item.id && w.version.is_none()) {
                work.version = item.copy;
            }
        }
        // The rest may be Live TV's, if they're the kinds asked for and
        // nothing is asked of them they can't be: a search, or what only
        // works have.
        let any = q.list("IncludeItemTypes").is_empty();
        let types = q.list(if any { "ExcludeItemTypes" } else { "IncludeItemTypes" });
        let said: Vec<&str> = types.iter().filter_map(|t| live_kind(t)).collect();
        let kinds: Vec<&str> = ["tvchannel", "program"].into_iter().filter(|kind| said.contains(kind) != any).collect();
        let rest: Vec<Uuid> = ids.iter().filter(|id| !works.iter().any(|w| w.id == **id)).copied().collect();
        if q.get("SearchTerm").is_none()
            && !kinds.is_empty()
            && !rest.is_empty()
            && let Some(asks) = Asks::of(jellyfin, q).await?
        {
            live = crate::live_tv::named(jellyfin, caller, &rest, Fields::of(q).sources).await;
            live.retain(|_, item| live_kind(item.kind()).is_some_and(|kind| kinds.contains(&kind)) && asks.keep(item));
        }
    } else if let Some(parent) = q.get("ParentId") {
        let parent = parse(parent).ok_or(JfError::NotFound)?;
        if let Some(library) = libraries.iter().find(|l| l.id == parent) {
            // Item types search it, as in Jellyfin 12, unless `Recursive`
            // says not to.
            let recursive = q.flag("Recursive").unwrap_or_else(|| !q.list("IncludeItemTypes").is_empty());
            let top = if library.kind == "movies" { "movie" } else { "show" };
            let mut asked = listed_kinds(q, &[top]);
            // Its own works; searched, its shows' episodes too.
            if !recursive {
                asked.retain(|k| *k == top);
            }
            if browse::answers(q, &asked) {
                return browse::query(jellyfin, caller, q, asked, Some(vec![library.id]), None).await;
            }
            library_works(jellyfin, caller, library, gathered_kinds(q, &asked), recursive, &mut works).await?;
            within = Some(library.id);
        } else if let Some(parent) = named(jellyfin, caller, &[parent]).await?.pop() {
            children(jellyfin, caller, &parent, kinds, recursive, &mut works).await?;
        } else if let Some(found) = browse::parent_of(jellyfin, caller, parent).await? {
            let asked = listed_kinds(q, &["movie", "show"]);
            if !browse::answers(q, &asked) {
                return Ok(paged(Vec::new(), q));
            }
            return browse::query(jellyfin, caller, q, asked, None, Some(&found)).await;
        }
    } else if searches(q) {
        let asked = listed_kinds(q, &["movie", "show"]);
        if browse::answers(q, &asked) {
            return browse::query(jellyfin, caller, q, asked, None, None).await;
        }
        for library in &libraries {
            library_works(jellyfin, caller, library, gathered_kinds(q, &asked), true, &mut works).await?;
        }
        let mut seen = HashSet::new();
        works.retain(|w| seen.insert(w.id));
    } else {
        let libraries = libraries_in_order(jellyfin, caller.token.profile, &caller.limits.access).await?;
        let libraries: Vec<&Library> = libraries.iter().map(|l| &l.library).collect();
        let views = as_views(jellyfin, &libraries).await;
        let items: Vec<Listing> = views.into_iter().map(Listing::work).collect();
        // Every one, whatever `StartIndex` and `Limit` ask, as Jellyfin
        // answers: only its API document says they page this.
        let total = items.len();
        return Ok(QueryResult::new(items, total, start_index(q)));
    }
    gathered(jellyfin, caller, q, works, &ids, within, live).await
}

/// Works gathered from their shows (of the library `within`, else of any)
/// or named by `Ids`, filtered, sorted and paged here, as [`super::items`] says.
async fn gathered(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    mut works: Vec<Listed>,
    ids: &[Uuid],
    within: Option<Uuid>,
    live: HashMap<Uuid, crate::live_tv::LiveItem>,
) -> JfResult<QueryResult<Listing>> {
    let kinds = kinds_of_media(q);
    let kinds = kinds.as_deref();
    let (excluded, folders) = (excluded(q), of_folders(q));
    works.retain(|w| {
        let kind = w.kind.as_str();
        LISTED_KINDS.contains(&kind)
            && wants(kinds, kind)
            && !excluded.contains(&kind)
            && folders.is_none_or(|folders| is_folder(kind) == folders)
    });
    if query_only(q) {
        // Those named by `Ids` are kept as the catalog's query keeps them;
        // others gathered here (seasons, missing episodes) have none of
        // what it filters on.
        if ids.is_empty() {
            works.clear();
        } else {
            let kept = browse::named_kept(jellyfin, caller, q, ids).await?;
            works.retain(|w| kept.contains(&w.id));
        }
    }
    if let Some(movie) = q.flag("IsMovie") {
        works.retain(|w| (w.kind == "movie") == movie);
    }
    if let Some(series) = q.flag("IsSeries") {
        works.retain(|w| matches!(w.kind.as_str(), "show" | "season" | "episode") == series);
    }
    let sorts = browse::sorts_of(q);
    // A shuffle leaves out what's excluded once it's shuffled and paged.
    let shuffled = live.is_empty() && sorts.iter().any(|(sort, _)| *sort == WorksSort::Random);
    let except: HashSet<Uuid> = q.list("ExcludeItemIds").iter().filter_map(|id| parse(id)).collect();
    if !shuffled {
        works.retain(|w| !except.contains(&w.id));
    }
    let years: Vec<i64> = q.list("Years").iter().filter_map(|y| y.parse().ok()).collect();
    if !q.list("Years").is_empty() {
        works.retain(|w| w.year.is_some_and(|y| years.contains(&y)));
    }
    // Missing episodes are listed only where asked for; those named by
    // `Ids` are, unless `IsMissing` says otherwise.
    let named_only = !q.list("Ids").is_empty() && q.flag("IsMissing").is_none();
    if !named_only {
        let missing = q.flag("IsMissing") == Some(true);
        works.retain(|w| shows::is_virtual(w) == missing);
    }
    if let Some(virtual_only) = super::virtual_location(q) {
        works.retain(|w| shows::is_virtual(w) == virtual_only);
    }
    let mut near = HashMap::new();
    if let Some(term) = search_term(q) {
        near = browse::keep_found(jellyfin, caller, &term, within, &mut works).await?;
    }
    // By the sort name, as Jellyfin does.
    let bounds = name_bounds(q);
    if bounds != NameBounds::default() {
        works.retain(|w| bounds.keep(&w.sort_name()));
    }
    match browse::having_of(q) {
        Some(having) => browse::keep_having(jellyfin, caller, &having, &mut works).await?,
        None => works.clear(),
    }
    let traits = Traits::of(q);
    traits.keep(jellyfin, caller, &mut works).await?;
    sort_gathered(jellyfin, caller, q, sorts, near, &mut works).await?;
    if !live.is_empty() {
        // With works, those named are all built, then paged: they're few.
        let built = build(jellyfin, caller, works, Fields::of(q)).await?;
        let mut listed: Vec<(Uuid, Listing)> = built
            .into_iter()
            .filter_map(|item| parse(&item.id).map(|id| (id, Listing::work(item))))
            .chain(live.into_iter().map(|(id, item)| (id, Listing::Live(Box::new(item)))))
            .collect();
        // In the order asked, unless a sort is: the works' then, Live TV's
        // after in the order asked.
        let place = |id: &Uuid| ids.iter().position(|i| i == id);
        if q.list("SortBy").is_empty() {
            listed.sort_by_key(|(id, _)| place(id));
            if browse::first_descends(q) {
                listed.reverse();
            }
        } else {
            listed.sort_by_key(|(id, item)| matches!(item, Listing::Live(_)).then(|| place(id)));
        }
        let total = listed.len();
        let start = start_index(q);
        let page = listed.into_iter().skip(start).take(page_limit(q)).map(|(_, item)| item).collect();
        return Ok(QueryResult::new(page, total, start));
    }
    let start = start_index(q);
    // What's excluded is out already, but for a shuffle.
    let (page, total) = browse::page_of(works, &except, start, page_limit(q), |w| w.id);
    let items = build(jellyfin, caller, page, Fields::of(q)).await?.into_iter().map(Listing::work).collect();
    Ok(QueryResult::new(items, total, start))
}

/// `works`, as [`gathered`] has them, by each of `sorts` in turn, as the
/// catalog sorts a library; those alike by name, or a season's and an
/// episode's place. Without a sort, those named by `Ids` stay in the order
/// asked.
async fn sort_gathered(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    mut sorts: Vec<(WorksSort, bool)>,
    mut near: HashMap<Uuid, SortKey>,
    works: &mut [Listed],
) -> JfResult<()> {
    if !q.list("Ids").is_empty() && q.list("SortBy").is_empty() {
        if browse::first_descends(q) {
            works.reverse();
        }
        return Ok(());
    }
    works.sort_by(|a, b| a.sort_key.cmp(&b.sort_key).then(a.id.cmp(&b.id)));
    // None the catalog has: by name.
    if browse::none_asked(&sorts) {
        sorts.push((WorksSort::Name, browse::first_descends(q)));
    }
    if matches!(sorts[..], [(WorksSort::Name, false)]) {
        return Ok(());
    }
    let mut keys = browse::Keys::with_capacity(sorts.len());
    for sort in &sorts {
        if sort.0 == WorksSort::Random {
            // The last: what's alike by those before it stays as shuffled.
            browse::shuffle(works, browse::seed_for(jellyfin, caller, q), |w| w.id);
        } else if sort.0 == WorksSort::Nearest {
            keys.push(std::mem::take(&mut near));
        } else {
            keys.push(keys_of(jellyfin, caller, works, *sort).await?);
        }
    }
    works.sort_by(|a, b| browse::by_keys(&sorts, &keys, a.id, b.id));
    Ok(())
}

/// Where each of `works` is by `sort`: as the catalog has it, or for what
/// it doesn't list (missing episodes, and a season with none here), by what
/// is known of them.
async fn keys_of(
    jellyfin: &Jellyfin,
    caller: &Caller,
    works: &[Listed],
    sort: (WorksSort, bool),
) -> JfResult<HashMap<Uuid, SortKey>> {
    let number = |n: Option<i64>| n.map_or(SortKey::Null, SortKey::Int);
    let each = |key: &dyn Fn(&Listed) -> SortKey| works.iter().map(|w| (w.id, key(w))).collect();
    match sort.0 {
        WorksSort::Name => return Ok(each(&|w| SortKey::Text(w.sort_key.clone()))),
        WorksSort::Place => return Ok(each(&|w| number(w.place()))),
        WorksSort::Year => return Ok(each(&|w| number(w.year))),
        WorksSort::Folders => return Ok(each(&|w| SortKey::Int(is_folder(&w.kind).into()))),
        _ => {}
    }
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let mut keys = browse::keys_by(jellyfin, caller, &ids, sort).await?;
    if sort.0 == WorksSort::Released {
        // The date it's listed with: a season without its own has its
        // episodes'.
        keys.extend(works.iter().filter_map(|w| Some((w.id, SortKey::Text(w.date()?.to_owned())))));
    }
    let rest: Vec<&Listed> = works.iter().filter(|w| !keys.contains_key(&w.id)).collect();
    if rest.is_empty() {
        return Ok(keys);
    }
    let ids: Vec<Uuid> = rest.iter().map(|w| w.id).collect();
    let catalog = &jellyfin.inner.catalog;
    let watching = matches!(sort.0, WorksSort::ItemPlayCount | WorksSort::ItemDatePlayed | WorksSort::Watched);
    let data = if watching { catalog.people_data(caller.token.profile, &ids).await? } else { HashMap::new() };
    let rated = sort.0 == WorksSort::AudienceRating;
    let details = if rated { catalog.work_details(&ids).await? } else { HashMap::new() };
    // These are its show's.
    let shows: Vec<Uuid> = rest.iter().filter_map(|w| w.show()).collect();
    let of_show = matches!(sort.0, WorksSort::AgeRating | WorksSort::Studio);
    let shows = if of_show { browse::keys_by(jellyfin, caller, &shows, sort).await? } else { HashMap::new() };
    for work in rest {
        let own = data.get(&work.id);
        let key = match sort.0 {
            WorksSort::Released => work.year.map_or(SortKey::Null, |y| SortKey::Text(y.to_string())),
            WorksSort::Runtime => number(work.episode.as_ref().and_then(|e| e.row.runtime)),
            WorksSort::ItemPlayCount => SortKey::Int(own.map_or(0, |d| i64::from(d.play().count))),
            WorksSort::ItemDatePlayed => number(own.and_then(|d| d.play().date_ticks)),
            WorksSort::Watched => SortKey::Int(own.is_some_and(|d| d.watched).into()),
            WorksSort::AudienceRating => {
                details.get(&work.id).and_then(|d| d.audience_rating).map_or(SortKey::Null, SortKey::real)
            }
            WorksSort::Listed => SortKey::Int(0),
            _ => work.show().and_then(|show| shows.get(&show)).cloned().unwrap_or(SortKey::Null),
        };
        keys.insert(work.id, key);
    }
    Ok(keys)
}

/// An item `/Items` lists: a work, a view, or Live TV's channel or program.
#[derive(Serialize, Debug)]
#[serde(untagged)]
pub(crate) enum Listing {
    Work(Box<Item>),
    Live(Box<crate::live_tv::LiveItem>),
}

impl Listing {
    pub(crate) fn work(item: Item) -> Self {
        Self::Work(Box::new(item))
    }

    pub(crate) fn hex_id(&self) -> &str {
        match self {
            Self::Work(item) => item.hex_id(),
            Self::Live(item) => item.hex_id(),
        }
    }
}
