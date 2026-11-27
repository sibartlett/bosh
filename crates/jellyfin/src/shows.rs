//! Shows (jellyfin.md#shows): a show's seasons (`/Shows/{id}/Seasons`)
//! and episodes (`/Shows/{id}/Episodes`), and Next up (`/Shows/NextUp`),
//! as Jellyfin's apps ask for them. A show, a season and an episode are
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
use axum::routing::get;
use axum::{Json, Router};
use catalog::{EpisodeRow, EpisodesOf, PeopleData, SeasonListed, WorkSummary};
use uuid::Uuid;

use crate::client::Q;
use crate::ids::parse;
use crate::items::{Item, Listed, QueryResult, build, check_user, page_limit, wants_sources};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// The most shows Next up looks through.
const NEXT_UP_SHOWS_AT_MOST: u32 = 100;
/// A season's number in a sort key past every other: specials, after a
/// show's run.
const AFTER_THE_RUN: i64 = 99_999;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/shows/nextup", get(next_up_route))
        .route("/shows/{id}/seasons", get(seasons))
        .route("/shows/{id}/episodes", get(episodes))
}

/// An episode as listed: its row, and the last number of the other
/// episodes its file holds (`S01E01-E02`), and their ids.
#[derive(Debug, Clone)]
pub(crate) struct Episode {
    pub(crate) row: EpisodeRow,
    pub(crate) end: Option<i64>,
    pub(crate) joined: Vec<Uuid>,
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
    let episodes = fold(catalog.episodes(access, EpisodesOf::Show(show), false, None).await?);
    let ids: Vec<Uuid> = episodes.iter().map(|e| e.row.id).collect();
    let data = catalog.people_data(caller.token.profile, &ids).await?;
    Ok(Some(Tree { show: summary, seasons, episodes, data }))
}

/// Double episodes as one: a second in its first's file joins the
/// first's item as its `IndexNumberEnd`.
pub(crate) fn fold(rows: Vec<EpisodeRow>) -> Vec<Episode> {
    let ids: HashSet<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut ends: HashMap<Uuid, i64> = HashMap::new();
    let mut joined: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut kept = Vec::with_capacity(rows.len());
    for row in rows {
        match row.follows.filter(|first| ids.contains(first) && *first != row.id) {
            Some(first) => {
                if let Some(number) = row.number {
                    let end = ends.entry(first).or_insert(number);
                    *end = (*end).max(number);
                }
                joined.entry(first).or_default().push(row.id);
            }
            None => kept.push(row),
        }
    }
    kept.into_iter()
        .map(|row| Episode {
            end: ends.get(&row.id).copied().filter(|end| row.number.is_some_and(|n| n < *end)),
            joined: joined.remove(&row.id).unwrap_or_default(),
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
    let start = usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0).min(total);
    let page: Vec<Listed> = listed.into_iter().skip(start).take(page_limit(q)).collect();
    let items = build(jellyfin, caller, page, wants_sources(q)).await?;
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
    if let Some(to) = q.get("AdjacentTo").and_then(parse) {
        listed = adjacent(listed, to);
    }
    if let Some(start) = q.get("StartItemId").and_then(parse) {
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
}

/// Next up for the caller (catalog.md#next-up): each show's next
/// episode, the show watched most recently first.
///
/// Worked out here from the catalog's watch state, until the catalog has
/// Next up of its own (with shows' playback): then this asks it.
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
        if let Some(library) = ask.library
            && !catalog.libraries_of(access, show).await?.iter().any(|l| l.id == library)
        {
            continue;
        }
        let Some(tree) = tree(jellyfin, caller, show).await? else { continue };
        let Some((at, next)) = next_of(&tree, ask.series.is_some() && ask.first_episode) else { continue };
        if let (Some(cutoff), Some(at)) = (ask.cutoff, at)
            && at < cutoff
        {
            continue;
        }
        if !ask.resumable && tree.data.get(&next.row.id).is_some_and(|d| d.resume.is_some()) {
            continue;
        }
        found.push((at.unwrap_or(0), episode_listed(next)));
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    Ok(found.into_iter().map(|(_, listed)| listed).collect())
}

/// A show's next episode (catalog.md#next-up), and when the person was
/// last at the show. Specials are outside the run, an episode not here is
/// passed over, and a double episode's file is one step.
fn next_of(tree: &Tree, first_episode: bool) -> Option<(Option<i64>, &Episode)> {
    let data = |e: &Episode| tree.data.get(&e.row.id);
    let watched = |e: &Episode| data(e).is_some_and(|d| d.watched);
    let at = tree
        .episodes
        .iter()
        .filter_map(data)
        .flat_map(|d| [d.last_watched.filter(|_| d.watched), d.resume.map(|r| r.updated)])
        .flatten()
        .max();
    let run: Vec<&Episode> = tree.episodes.iter().filter(|e| e.row.season_number != 0).collect();
    // The episode watched most recently, the later in the run of two
    // watched at once.
    let last = run
        .iter()
        .enumerate()
        .filter_map(|(i, e)| data(e).filter(|d| d.watched).map(|d| (d.last_watched.unwrap_or(0), i)))
        .max();
    let Some((_, last)) = last else {
        // Not started: its first episode, where one show is asked for.
        return if first_episode { run.into_iter().find(|e| e.here()).map(|e| (at, e)) } else { None };
    };
    let next = run.iter().skip(last + 1).find(|e| e.here()).copied();
    // A rewatch goes on in order; otherwise the one after, unwatched, or
    // the first unwatched after where the person had got to.
    let rewatch = run.get(last).and_then(|e| data(e)).is_some_and(|d| d.times_watched > 1);
    let pick = if rewatch || next.is_some_and(|e| !watched(e)) {
        next
    } else {
        let furthest = run.iter().rposition(|e| watched(e)).unwrap_or(last);
        run.iter().skip(furthest + 1).find(|e| e.here() && !watched(e)).copied()
    };
    pick.map(|e| (at, e))
}

/// `/Shows/NextUp`: Next up, paged. With `SeriesId`, that show's alone (a
/// show not started has its first episode, unless `DisableFirstEpisode`);
/// with `ParentId`, a library's shows; with `NextUpDateCutoff`, shows
/// watched since then.
async fn next_up_route(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let ask = NextUpAsk {
        series: match q.get("SeriesId") {
            Some(id) => Some(parse(id).ok_or(JfError::NotFound)?),
            None => None,
        },
        library: match q.get("ParentId") {
            Some(id) => Some(parse(id).ok_or(JfError::NotFound)?),
            None => None,
        },
        cutoff: q.get("NextUpDateCutoff").and_then(parse_date),
        first_episode: q.flag("DisableFirstEpisode") != Some(true),
        resumable: q.flag("EnableResumable") != Some(false),
    };
    let listed = next_up(&jellyfin, &caller, ask).await?;
    page(&jellyfin, &caller, listed, &q).await
}

/// An ISO 8601 date and time (`2026-10-01T12:00:00.000Z`, or the date
/// alone) as milliseconds since 1970, in UTC; an offset is left aside.
fn parse_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let number = |from: usize, to: usize| -> Option<i64> { text.get(from..to)?.parse().ok() };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=days_in_month).contains(&day) {
        return None;
    }
    let (hour, minute, second) =
        if text.len() >= 19 { (number(11, 13)?, number(14, 16)?, number(17, 19)?) } else { (0, 0, 0) };
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + hour * 3600 + minute * 60 + second) * 1000)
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

    fn watched(at: i64, times: i64) -> PeopleData {
        PeopleData { watched: true, times_watched: times, last_watched: Some(at), ..PeopleData::default() }
    }

    fn tree(rows: Vec<EpisodeRow>, data: &[(u128, PeopleData)]) -> Tree {
        Tree {
            show: WorkSummary {
                id: Uuid::from_u128(100),
                kind: "show".into(),
                title: "Show".into(),
                sort_title: "show".into(),
                year: None,
                copies: 1,
                reachable: 1,
            },
            seasons: Vec::new(),
            episodes: fold(rows),
            data: data.iter().map(|(id, d)| (Uuid::from_u128(*id), d.clone())).collect(),
        }
    }

    fn next(tree: &Tree, first: bool) -> Option<u128> {
        next_of(tree, first).map(|(_, e)| e.row.id.as_u128())
    }

    #[test]
    fn a_double_episodes_file_is_one_item() {
        let folded = fold(vec![row(1, 1, 1, None), row(2, 1, 2, Some(1)), row(3, 1, 3, None)]);
        let ids: Vec<u128> = folded.iter().map(|e| e.row.id.as_u128()).collect();
        assert_eq!(ids, [1, 3]);
        assert_eq!(folded[0].end, Some(2));
        assert_eq!(folded[1].end, None);
    }

    #[test]
    fn next_up_follows_the_catalogs_rules() {
        let rows = || vec![row(1, 1, 1, None), row(2, 1, 2, None), row(3, 1, 3, None), row(4, 2, 1, None)];
        // The one after the episode watched most recently.
        assert_eq!(next(&tree(rows(), &[(1, watched(10, 1))]), false), Some(2));
        // Across seasons.
        assert_eq!(
            next(&tree(rows(), &[(1, watched(10, 1)), (2, watched(11, 1)), (3, watched(12, 1))]), false),
            Some(4)
        );
        // A gap filled: the first unwatched after where the person had got to.
        assert_eq!(
            next(&tree(rows(), &[(1, watched(10, 1)), (3, watched(11, 1)), (2, watched(12, 1))]), false),
            Some(4)
        );
        // A rewatch goes on in order, seen or not.
        assert_eq!(
            next(&tree(rows(), &[(1, watched(20, 2)), (2, watched(10, 1)), (3, watched(11, 1))]), false),
            Some(2)
        );
        // Not started: nothing, unless the show is asked for.
        assert_eq!(next(&tree(rows(), &[]), false), None);
        assert_eq!(next(&tree(rows(), &[]), true), Some(1));
        // The last one watched: nothing after.
        assert_eq!(next(&tree(rows(), &[(4, watched(10, 1))]), false), None);
    }

    #[test]
    fn next_up_passes_over_specials_missing_episodes_and_double_files() {
        let mut missing = row(2, 1, 2, None);
        missing.copies = 0;
        let rows = vec![row(9, 0, 1, None), row(1, 1, 1, None), missing, row(3, 1, 3, None), row(4, 1, 4, Some(3))];
        // A special watched last doesn't move the show's place.
        let t = tree(rows.clone(), &[(1, watched(10, 1)), (9, watched(20, 1))]);
        assert_eq!(next(&t, false), Some(3), "the missing second passed over");
        // The double file is one step: nothing after it.
        let t = tree(rows, &[(1, watched(10, 1)), (3, watched(11, 1))]);
        assert_eq!(next(&t, false), None);
    }

    #[test]
    fn dates_are_read_as_apps_send_them() {
        assert_eq!(parse_date("1970-01-02"), Some(86_400_000));
        assert_eq!(parse_date("2026-11-26T12:30:00.000Z"), Some(1_795_696_200_000));
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(parse_date("2028-02-29"), Some(1_835_395_200_000));
    }
}
