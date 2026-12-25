//! Shows (jellyfin.md#shows): a show's seasons (`/Shows/{id}/Seasons`)
//! and episodes (`/Shows/{id}/Episodes`), and Next up (`/Shows/NextUp`),
//! as Jellyfin's apps ask for them; and Home's Coming soon
//! (`/Shows/Upcoming`) and Because you watched (`/Movies/Recommendations`,
//! jellyfin.md#homes-rows). A show, a season and an episode are
//! the catalog's works, listed as Jellyfin's `Series`, `Season` and
//! `Episode` by [`crate::items`].
//!
//! Episodes not in the library (missing, or yet to air) are Jellyfin's
//! virtual items: listed only where an app asks for them (`IsMissing=true`),
//! as Jellyfin does for a user who doesn't display missing episodes. A
//! double episode's file is one item, its first, with `IndexNumberEnd`.
//! Seasons come in Jellyfin's order, specials (season 0) first; episodes
//! across a show come in its run's order, specials after, so the episode
//! after a season's last is the next season's first.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::{Json, Router};
use catalog::{EpisodeRow, EpisodesOf, PeopleData, SeasonListed, ShowEpisode, WorkSummary};
use uuid::Uuid;

use crate::client::Q;
use crate::erased::get;
use crate::ids::parse;
use crate::items::{Fields, Item, Listed, QueryResult, build, check_user, page_limit, start_index};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// The most shows Next up looks through.
const NEXT_UP_SHOWS_AT_MOST: u32 = 100;
/// A season's number in a sort key past every other: specials, after a
/// show's run.
const AFTER_THE_RUN: i64 = 99_999;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/shows/nextup", get(next_up_route))
        .route("/shows/upcoming", get(upcoming))
        .route("/movies/recommendations", get(recommendations))
        .route("/shows/{id}/seasons", get(seasons))
        .route("/shows/{id}/episodes", get(episodes))
}

/// An episode as listed: its row, the last number of the other episodes
/// its file holds (`S01E01-E02`; see [`run_end`]), and their titles, which
/// find it too.
#[derive(Debug, Clone)]
pub(crate) struct Episode {
    pub(crate) row: EpisodeRow,
    pub(crate) end: Option<i64>,
    pub(crate) others: Vec<String>,
}

impl Episode {
    /// Whether it has a copy here: otherwise it's missing, or yet to air,
    /// a virtual item to Jellyfin.
    pub(crate) fn here(&self) -> bool {
        self.row.copies > 0
    }
}

/// A season as listed, with its episodes here counted for the profile.
#[derive(Debug, Clone)]
pub(crate) struct Season {
    pub(crate) show: Uuid,
    pub(crate) show_title: String,
    pub(crate) number: i64,
    pub(crate) date: Option<String>,
    pub(crate) summary: Option<String>,
    /// Its episodes here (a double episode's file once), and those of
    /// them watched.
    pub(crate) here: i64,
    pub(crate) watched: i64,
}

/// A show as the caller sees it: its seasons, its episodes in its run's
/// order, and the caller's watch state on them.
pub(crate) struct Tree {
    pub(crate) show: WorkSummary,
    seasons: Vec<SeasonListed>,
    pub(crate) episodes: Vec<Episode>,
    pub(crate) data: HashMap<Uuid, PeopleData>,
}

/// `show` as the caller sees it; `None` when it isn't a show it sees.
pub(crate) async fn tree(jellyfin: &Jellyfin, caller: &Caller, show: Uuid) -> JfResult<Option<Tree>> {
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let Some(summary) = catalog.work_summaries(access, &[show]).await?.remove(&show).filter(|w| w.kind == "show")
    else {
        return Ok(None);
    };
    let seasons = catalog.show_seasons(access, caller.token.profile, show).await?;
    let episodes = fold(catalog.episodes(access, EpisodesOf::Show(show), false, None, None).await?);
    let ids: Vec<Uuid> = episodes.iter().map(|e| e.row.id).collect();
    let data = catalog.people_data(caller.token.profile, &ids).await?;
    Ok(Some(Tree { show: summary, seasons, episodes, data }))
}

/// An item's `IndexNumberEnd`: the last episode that follows on from its
/// `first` without a gap, of the `others` its file holds. Apps read it as
/// every episode up to that one, so an episode past a gap (one listed by
/// itself, or one the profile can't see) is left out of it: "E1", not
/// "E1-E3", of a file whose second is listed by itself.
pub(crate) fn run_end(first: i64, others: impl IntoIterator<Item = i64>) -> Option<i64> {
    let others: HashSet<i64> = others.into_iter().collect();
    let end = (first..).find(|n| !others.contains(&(n + 1)))?;
    (end > first).then_some(end)
}

/// Double episodes as one: a second in its first's file joins the
/// first's item as its `IndexNumberEnd` ([`run_end`]).
pub(crate) fn fold(rows: Vec<EpisodeRow>) -> Vec<Episode> {
    let ids: HashSet<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut numbers: HashMap<Uuid, Vec<i64>> = HashMap::new();
    let mut others: HashMap<Uuid, Vec<String>> = HashMap::new();
    let mut kept = Vec::with_capacity(rows.len());
    for row in rows {
        match row.follows.filter(|first| ids.contains(first) && *first != row.id) {
            Some(first) => {
                numbers.entry(first).or_default().extend(row.number);
                others.entry(first).or_default().push(row.title);
            }
            None => kept.push(row),
        }
    }
    kept.into_iter()
        .map(|row| Episode {
            end: numbers.get(&row.id).and_then(|others| run_end(row.number?, others.iter().copied())),
            others: others.remove(&row.id).unwrap_or_default(),
            row,
        })
        .collect()
}

impl Tree {
    /// Its seasons as listed, in Jellyfin's order: by number, specials
    /// first.
    pub(crate) fn seasons(&self) -> Vec<Listed> {
        let mut seasons: Vec<&SeasonListed> = self.seasons.iter().collect();
        seasons.sort_by_key(|s| s.number);
        seasons.into_iter().map(|s| self.season(s)).collect()
    }

    /// Its season `id`, if it has it.
    pub(crate) fn season_listed(&self, id: Uuid) -> Option<Listed> {
        self.seasons.iter().find(|s| s.id == id).map(|s| self.season(s))
    }

    fn season(&self, season: &SeasonListed) -> Listed {
        let here: Vec<&Episode> = self.episodes.iter().filter(|e| e.row.season == season.id && e.here()).collect();
        let watched = here.iter().filter(|e| self.data.get(&e.row.id).is_some_and(|d| d.watched)).count();
        let place = Season {
            show: self.show.id,
            show_title: self.show.title.clone(),
            number: season.number,
            date: season.date.clone(),
            summary: season.summary.clone(),
            here: i64::try_from(here.len()).unwrap_or(i64::MAX),
            watched: i64::try_from(watched).unwrap_or(i64::MAX),
        };
        Listed {
            id: season.id,
            kind: "season".into(),
            sort_title: catalog::sort_title(&season.title),
            // Under its show, by the show's sort title and then its id, so
            // two shows of one name don't mix.
            sort_key: format!(
                "{}\u{0}{}\u{0}{:05}",
                self.show.sort_title,
                self.show.id,
                season.number.clamp(0, AFTER_THE_RUN)
            ),
            title: season.title.clone(),
            year: season.date.as_deref().and_then(year_of),
            library: None,
            season: Some(place),
            episode: None,
            count: None,
            version: None,
        }
    }

    /// Its episode `id`, if it lists it.
    pub(crate) fn episode_listed(&self, id: Uuid) -> Option<Listed> {
        self.episodes.iter().find(|e| e.row.id == id).map(episode_listed)
    }
}

/// An episode as listed, sorted by its place in its show's run.
pub(crate) fn episode_listed(episode: &Episode) -> Listed {
    let row = &episode.row;
    let season = if row.season_number == 0 { AFTER_THE_RUN } else { row.season_number.clamp(0, AFTER_THE_RUN) };
    let number = row.number.unwrap_or(AFTER_THE_RUN).clamp(0, AFTER_THE_RUN);
    Listed {
        id: row.id,
        kind: "episode".into(),
        // Jellyfin's: its season and number, then its title.
        sort_title: match row.number {
            Some(number) => format!("{:03} - {:04} - {}", row.season_number, number, row.title),
            None => format!("{:03} - {}", row.season_number, row.title),
        },
        sort_key: format!(
            "{}\u{0}{}\u{0}{:05}{:05}{}\u{0}{}",
            row.show_sort_title,
            row.show,
            season,
            number,
            row.date.as_deref().unwrap_or_default(),
            row.title
        ),
        title: row.title.clone(),
        year: row.date.as_deref().and_then(year_of),
        library: None,
        season: None,
        episode: Some(episode.clone()),
        count: None,
        version: None,
    }
}

/// The year of a `YYYY-MM-DD` date.
fn year_of(date: &str) -> Option<i64> {
    date.get(..4)?.parse().ok()
}

/// Whether a season or an episode is virtual to Jellyfin: nothing of it
/// here.
pub(crate) fn is_virtual(listed: &Listed) -> bool {
    match (&listed.season, &listed.episode) {
        (Some(season), _) => season.here == 0,
        (_, Some(episode)) => !episode.here(),
        _ => false,
    }
}

/// Keeps what `IsMissing` asks for: virtual items only with `true`, and
/// none without it, as for a user who doesn't display missing episodes.
pub(crate) fn keep_missing(listed: &mut Vec<Listed>, q: &Q) {
    let missing = q.flag("IsMissing") == Some(true);
    listed.retain(|l| is_virtual(l) == missing);
}

/// The item `AdjacentTo` names with the one before and after it; none
/// when it isn't listed.
fn adjacent(listed: Vec<Listed>, to: Uuid) -> Vec<Listed> {
    let Some(at) = listed.iter().position(|l| l.id == to) else { return Vec::new() };
    let from = at.saturating_sub(1);
    listed.into_iter().skip(from).take(at + 2 - from).collect()
}

/// A page of `listed`, built, as `StartIndex` and `Limit` ask.
async fn page(jellyfin: &Jellyfin, caller: &Caller, listed: Vec<Listed>, q: &Q) -> JfResult<Json<QueryResult<Item>>> {
    let total = listed.len();
    let start = start_index(q);
    let page: Vec<Listed> = listed.into_iter().skip(start).take(page_limit(q)).collect();
    let items = build(jellyfin, caller, page, Fields::of(q)).await?;
    Ok(Json(QueryResult::new(items, total, start)))
}

/// `/Shows/{id}/Seasons`: the show's seasons, specials first; with
/// `IsSpecialSeason`, specials alone or all but them; with `AdjacentTo`,
/// one and those beside it.
async fn seasons(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let show = parse(&id).ok_or(JfError::NotFound)?;
    let tree = tree(&jellyfin, &caller, show).await?.ok_or(JfError::NotFound)?;
    let mut listed = tree.seasons();
    keep_missing(&mut listed, &q);
    if let Some(special) = q.flag("IsSpecialSeason") {
        listed.retain(|l| l.season.as_ref().is_some_and(|s| s.number == 0) == special);
    }
    if let Some(to) = q.get("AdjacentTo").and_then(parse) {
        listed = adjacent(listed, to);
    }
    page(&jellyfin, &caller, listed, &q).await
}

/// `/Shows/{id}/Episodes`: a show's episodes in its run's order, or a
/// season's (`SeasonId`, or its number as `Season`). Swiftfin sends the
/// season's id in the path too, so with `SeasonId` the path's is left
/// aside, as Jellyfin does. With `AdjacentTo`, one and those beside it;
/// with `StartItemId`, from it on.
async fn episodes(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let season = match q.get("SeasonId") {
        Some(season) => Some(parse(season).ok_or(JfError::NotFound)?),
        None => None,
    };
    let show = match season {
        Some(season) => {
            let parents = jellyfin.inner.catalog.parents(&[season]).await?;
            // A season's parent is its show.
            match parents.get(&season) {
                Some((parent, show)) if parent == show => *show,
                _ => return Err(JfError::NotFound),
            }
        }
        None => parse(&id).ok_or(JfError::NotFound)?,
    };
    let tree = tree(&jellyfin, &caller, show).await?.ok_or(JfError::NotFound)?;
    let mut chosen: Vec<&Episode> = tree.episodes.iter().collect();
    if let Some(season) = season {
        chosen.retain(|e| e.row.season == season);
    } else if let Some(number) = q.number("Season") {
        chosen.retain(|e| e.row.season_number == number);
    }
    let mut listed: Vec<Listed> = chosen.into_iter().map(episode_listed).collect();
    keep_missing(&mut listed, &q);
    // Either may be a version's media source's id.
    let named = |name: &str| q.get(name).and_then(|id| jellyfin.item_named(caller.token.id, id)).map(|item| item.id);
    if let Some(to) = named("AdjacentTo") {
        listed = adjacent(listed, to);
    }
    if let Some(start) = named("StartItemId") {
        listed = listed.into_iter().skip_while(|l| l.id != start).collect();
    }
    page(&jellyfin, &caller, listed, &q).await
}

/// What Next up is asked for.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NextUpAsk {
    /// One show's (`SeriesId`).
    pub(crate) series: Option<Uuid>,
    /// Shows in one library (`ParentId`).
    pub(crate) library: Option<Uuid>,
    /// Shows last watched before this aren't (`NextUpDateCutoff`), in
    /// milliseconds since 1970.
    pub(crate) cutoff: Option<i64>,
    /// A show asked for that hasn't been started has its first episode
    /// (not `DisableFirstEpisode`).
    pub(crate) first_episode: bool,
    /// An episode played part of may be next up (`EnableResumable`).
    pub(crate) resumable: bool,
    /// An episode seen already may be next up, going through a show again
    /// (catalog.md#next-up); not with `enableRewatching=false`.
    pub(crate) rewatching: bool,
}

/// Next up for the caller (catalog.md#next-up): each show's next
/// episode by the catalog's rules (the ones the web's Continue Watching
/// and the queue follow), the show watched most recently first.
pub(crate) async fn next_up(jellyfin: &Jellyfin, caller: &Caller, ask: NextUpAsk) -> JfResult<Vec<Listed>> {
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let shows: Vec<Uuid> = match ask.series {
        Some(show) => vec![show],
        None => catalog
            .shows_watching(access, caller.token.profile, NEXT_UP_SHOWS_AT_MOST)
            .await?
            .into_iter()
            .map(|(show, _)| show)
            .collect(),
    };
    let mut found: Vec<(i64, Listed)> = Vec::new();
    for show in shows {
        if !in_library(catalog, access, ask.library, show).await? {
            continue;
        }
        let Some(tree) = tree(jellyfin, caller, show).await? else { continue };
        let episodes = catalog.show_episodes(access, caller.token.profile, show).await?;
        let Some((at, id)) = next_of(&episodes, ask.series.is_some() && ask.first_episode) else { continue };
        // Its item: a double episode's file is its first's.
        let Some(next) = tree.episodes.iter().find(|e| e.row.id == id) else { continue };
        if let (Some(cutoff), Some(at)) = (ask.cutoff, at)
            && at < cutoff
        {
            continue;
        }
        if !ask.resumable && tree.data.get(&next.row.id).is_some_and(|d| d.resume.is_some()) {
            continue;
        }
        if !ask.rewatching && episodes.iter().any(|e| e.id == id && e.watched) {
            continue;
        }
        found.push((at.unwrap_or(0), episode_listed(next)));
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    Ok(found.into_iter().map(|(_, listed)| listed).collect())
}

/// A show's next episode (catalog.md#next-up), and when the person was
/// last at the show: [`catalog::next_up`]; not started, its first episode
/// where one show is asked for.
fn next_of(episodes: &[ShowEpisode], first_episode: bool) -> Option<(Option<i64>, Uuid)> {
    let at = episodes
        .iter()
        .flat_map(|e| [e.last_watched.filter(|_| e.watched), e.resume.map(|r| r.updated)])
        .flatten()
        .max();
    let specials = catalog::specials_are_the_run(episodes);
    let next = if catalog::started(episodes) {
        catalog::next_up(episodes)
    } else if first_episode {
        // Never a special, unless they're all the show has here.
        catalog::first_episode(episodes).filter(|at| episodes[*at].special() == specials)
    } else {
        None
    };
    next.map(|n| (at, episodes[n].id))
}

/// `/Shows/NextUp`: Next up, paged. With `SeriesId`, that show's alone (a
/// show not started has its first episode, unless `DisableFirstEpisode`);
/// with `ParentId`, a library's shows; with `NextUpDateCutoff`, shows
/// watched since then; with `enableRewatching=false`, none gone through
/// again.
async fn next_up_route(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let ask = NextUpAsk {
        series: match q.get("SeriesId") {
            Some(id) => Some(parse(id).ok_or(JfError::NotFound)?),
            None => None,
        },
        library: parent_library(&q)?,
        cutoff: q.get("NextUpDateCutoff").and_then(parse_date),
        first_episode: q.flag("DisableFirstEpisode") != Some(true),
        resumable: q.flag("EnableResumable") != Some(false),
        rewatching: q.flag("enableRewatching") != Some(false),
    };
    let listed = next_up(&jellyfin, &caller, ask).await?;
    page(&jellyfin, &caller, listed, &q).await
}

/// `/Shows/Upcoming`: Home's Coming soon (jellyfin.md#homes-rows), the
/// next episode of each show the caller follows airing today or in the
/// next 90 days, the soonest first, each virtual until it's here; with
/// `ParentId`, a library's shows'; paged by `StartIndex` and `Limit`.
async fn upcoming(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let library = parent_library(&q)?;
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    if library.is_some_and(|id| !access.sees_library(id)) {
        return page(&jellyfin, &caller, Vec::new(), &q).await;
    }
    let mut coming = catalog.coming_soon(access, caller.token.profile).await?;
    if let Some(library) = library {
        let shows: Vec<_> = coming.iter().map(|e| e.show).collect();
        let here = catalog.works_in_library(library, &shows).await?;
        coming.retain(|e| here.contains(&e.show));
    }
    let coming: Vec<_> = coming.into_iter().map(|e| e.episode).collect();
    // Their rows in one query, not each show's whole tree.
    let rows = match coming.is_empty() {
        true => Vec::new(),
        false => catalog.episodes(access, EpisodesOf::Ids(&coming), false, None, None).await?,
    };
    let mut rows: HashMap<Uuid, Episode> = fold(rows).into_iter().map(|e| (e.row.id, e)).collect();
    let listed = coming.iter().filter_map(|id| rows.remove(id)).map(|e| episode_listed(&e)).collect();
    page(&jellyfin, &caller, listed, &q).await
}

/// The library `ParentId` names, if any.
fn parent_library(q: &Q) -> JfResult<Option<Uuid>> {
    q.get("ParentId").map(|id| parse(id).ok_or(JfError::NotFound)).transpose()
}

/// Whether `work` is in `library`, with `access`; any work is, with none.
async fn in_library(
    catalog: &catalog::Catalog,
    access: &catalog::Access,
    library: Option<Uuid>,
    work: Uuid,
) -> JfResult<bool> {
    let Some(library) = library else { return Ok(true) };
    Ok(catalog.libraries_of(access, work).await?.iter().any(|l| l.id == library))
}

/// A category of `/Movies/Recommendations`, as Jellyfin's apps read it.
#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct Recommendation {
    items: Vec<Item>,
    recommendation_type: &'static str,
    baseline_item_name: String,
    category_id: String,
}

/// How many items a category holds unless `ItemLimit` says: Jellyfin's
/// own default.
const RECOMMENDED_AT_MOST: usize = 8;

/// `/Movies/Recommendations`: Home's Because you watched
/// (jellyfin.md#homes-rows), as one category, `SimilarToRecentlyPlayed`,
/// named for the title it's from; its works, movies and shows as the row
/// holds them, with `ParentId` a library's, at most `ItemLimit`. None when
/// the row has none. Jellyfin's other categories aren't answered.
async fn recommendations(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    q: Q,
) -> JfResult<Json<Vec<Recommendation>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let library = parent_library(&q)?;
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let Some(because) = catalog.because_you_watched(access, access, caller.token.profile, &HashSet::new()).await?
    else {
        return Ok(Json(Vec::new()));
    };
    let at_most = q.number("ItemLimit").and_then(|n| usize::try_from(n).ok()).unwrap_or(RECOMMENDED_AT_MOST);
    let mut summaries = catalog.work_summaries(access, &because.works).await?;
    let mut listed = Vec::new();
    for work in &because.works {
        if listed.len() >= at_most {
            break;
        }
        if !in_library(catalog, access, library, *work).await? {
            continue;
        }
        if let Some(summary) = summaries.remove(work) {
            listed.push(Listed::of(summary, None));
        }
    }
    if listed.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let items = build(&jellyfin, &caller, listed, Fields::of(&q)).await?;
    Ok(Json(vec![Recommendation {
        items,
        recommendation_type: "SimilarToRecentlyPlayed",
        baseline_item_name: because.title,
        category_id: crate::ids::hex(because.work),
    }]))
}

/// An ISO 8601 date and time (`2026-10-01T12:00:00.000Z`, or the date
/// alone) as milliseconds since 1970, in UTC; an offset is left aside.
fn parse_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let number = |from: usize, to: usize| -> Option<i64> { text.get(from..to)?.parse().ok() };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) =
        if text.len() >= 19 { (number(11, 13)?, number(14, 16)?, number(17, 19)?) } else { (0, 0, 0) };
    context::time::utc_ms(year, month, day, hour, minute, second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u128, season: i64, number: i64, follows: Option<u128>) -> EpisodeRow {
        EpisodeRow {
            id: Uuid::from_u128(id),
            show: Uuid::from_u128(100),
            show_title: "Show".into(),
            show_sort_title: "show".into(),
            season: Uuid::from_u128(200 + u128::try_from(season).unwrap()),
            season_number: season,
            season_title: format!("Season {season}"),
            number: Some(number),
            title: format!("Episode {number}"),
            date: None,
            runtime: None,
            copies: 1,
            reachable: 1,
            duration: None,
            added: None,
            to_air: false,
            follows: follows.map(Uuid::from_u128),
        }
    }

    fn ep(id: u128, season: i64) -> ShowEpisode {
        ShowEpisode { id: Uuid::from_u128(id), season, aired: true, here: true, ..ShowEpisode::default() }
    }

    fn next(episodes: &[ShowEpisode], first: bool) -> Option<u128> {
        next_of(episodes, first).map(|(_, id)| id.as_u128())
    }

    #[test]
    fn an_items_end_stops_at_a_gap() {
        for (others, end) in [
            (vec![2], Some(2)),
            (vec![3, 2], Some(3)),
            // The second listed by itself, or hidden from the profile.
            (vec![3], None),
            (vec![2, 4], Some(2)),
            // Of the season after.
            (vec![1], None),
            (vec![], None),
        ] {
            assert_eq!(run_end(1, others.clone()), end, "{others:?}");
        }
        let folded = fold(vec![row(1, 1, 1, None), row(2, 1, 2, None), row(3, 1, 3, Some(1))]);
        let ends: Vec<_> = folded.iter().map(|e| (e.row.number, e.end)).collect();
        assert_eq!(ends, [(Some(1), None), (Some(2), None)], "the second is itself, not the first's too");
    }

    #[test]
    fn a_double_episodes_file_is_one_item() {
        let folded = fold(vec![row(1, 1, 1, None), row(2, 1, 2, Some(1)), row(3, 1, 3, None)]);
        let ids: Vec<u128> = folded.iter().map(|e| e.row.id.as_u128()).collect();
        assert_eq!(ids, [1, 3]);
        assert_eq!(folded[0].end, Some(2));
        assert_eq!(folded[0].others, ["Episode 2"], "its second's title finds it");
        assert_eq!(folded[1].end, None);
    }

    #[test]
    fn next_up_is_the_catalogs() {
        let seen = |mut e: ShowEpisode, at: i64| {
            e.watched = true;
            e.times_watched = 1;
            e.last_watched = Some(at);
            e
        };
        let episodes = vec![seen(ep(1, 1), 10), ep(2, 1), ep(9, 0)];
        assert_eq!(next_of(&episodes, false), Some((Some(10), Uuid::from_u128(2))));
        // Not started: nothing, unless the show is asked for; never a
        // special.
        let fresh = vec![ep(1, 1), ep(2, 1)];
        assert_eq!(next(&fresh, false), None);
        assert_eq!(next(&fresh, true), Some(1));
        // Unless specials are all it has.
        assert_eq!(next(&[ep(1, 1), ep(9, 0)], true), Some(1));
        assert_eq!(next(&[ep(9, 0)], true), Some(9));
        let specials = vec![seen(ep(8, 0), 10), ep(9, 0)];
        assert_eq!(next_of(&specials, false), Some((Some(10), Uuid::from_u128(9))));
    }

    #[test]
    fn dates_are_read_as_apps_send_them() {
        assert_eq!(parse_date("1970-01-02"), Some(86_400_000));
        assert_eq!(parse_date("2026-11-26T12:30:00.000Z"), Some(1_795_696_200_000));
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(parse_date("2028-02-29"), Some(1_835_395_200_000));
        assert_eq!(parse_date("2026-11-26T24:30:00.000Z"), None);
        assert_eq!(parse_date("2026-11-26T12:60:00.000Z"), None);
        assert_eq!(parse_date("2026-11-26T12:30:61.000Z"), None);
    }
}
