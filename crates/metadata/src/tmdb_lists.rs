//! TMDB's lists for Requests' rows (catalog.md#requests-rows): trending
//! this week, popular movies and shows, and films coming to cinemas in the
//! server's country, fetched once a day for the server and the same for
//! everyone, with nothing of a profile's sent
//! ([`Catalog::keep_tmdb_lists`]). Each is kept to its first
//! [`LIST_PAGES`] pages (100 titles), which a row's See all shows. A job
//! looks each hour whether they're due, as Activity → Tasks shows the
//! other periodic work. Their posters are kept with them, each row's first
//! fetched first, so Requests' rows never wait on TMDB for one.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError, Fetched, NewTitle, REQUESTS_LIST_AT_MOST, REQUESTS_ROW_AT_MOST, TmdbLists};
use integrations::{Connections, OutsideClient};
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use metadata_api::{DiscoverList, MetadataProvider};

use crate::Blobs;
use crate::not_here::new_title;

/// Fetches TMDB's lists when they're due.
pub const TMDB_LISTS: &str = "tmdb.lists";
/// How often the job looks: TMDB's lists that couldn't be fetched are
/// asked for again after an hour.
pub const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long each page of TMDB's lists may take.
const LIST_WAITS_AT_MOST: Duration = Duration::from_secs(20);
/// How many titles a page of TMDB's lists holds.
const TMDB_PAGE: usize = 20;
/// How many pages of each of TMDB's lists are kept: as many as See all
/// shows, 100 titles.
pub const LIST_PAGES: u32 = REQUESTS_LIST_AT_MOST.div_ceil(TMDB_PAGE) as u32;
/// How many of the lists' posters are fetched at once.
const POSTERS_AT_ONCE: usize = 4;

/// The look, every hour, the first a minute after start.
pub fn schedule() -> Schedule {
    Schedule {
        name: TMDB_LISTS.into(),
        every: CHECK_EVERY,
        kind: TMDB_LISTS,
        subject: String::new(),
        class: Class::Upkeep,
        check: true,
    }
}

/// The job, keeping the lists' posters in `blobs`, fetched through `http`.
pub fn handler(catalog: Catalog, connections: Connections, blobs: Blobs, http: OutsideClient) -> Arc<dyn Handler> {
    Arc::new(Fetch { catalog, connections, blobs, http })
}

struct Fetch {
    catalog: Catalog,
    connections: Connections,
    blobs: Blobs,
    http: OutsideClient,
}

impl Handler for Fetch {
    fn kind(&self) -> &'static str {
        TMDB_LISTS
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            match keep_when_due(&self.catalog, &self.connections).await {
                Ok(Some(Fetched::Failed)) => {
                    job.failed(1);
                    job.summary("TMDB's lists couldn't be fetched");
                }
                Ok(Some(Fetched::Lists(lists))) => {
                    let posters = keep_posters(&self.catalog, &self.blobs, &self.http, &lists, &job).await;
                    job.done(1);
                    let s = if posters == 1 { "" } else { "s" };
                    job.summary(format!("Fetched TMDB's lists, {posters} of their poster{s} kept"));
                }
                Ok(Some(Fetched::NoTmdb) | None) => job.nothing_to_do(),
                Err(err) => return Err(JobError::retry(err.to_string())),
            }
            Ok(Done::Finished)
        })
    }
}

/// Fetches TMDB's lists and keeps them when they're due (a failure keeps
/// those kept, asked again in an hour): what asking came to, or `None`
/// when they weren't due.
pub async fn keep_when_due(catalog: &Catalog, connections: &Connections) -> Result<Option<Fetched>, CatalogError> {
    if !catalog.tmdb_lists_due().await? {
        return Ok(None);
    }
    let fetched = fetch(catalog, connections).await?;
    catalog.keep_tmdb_lists(&fetched).await?;
    Ok(Some(fetched))
}

/// Keeps the posters of `lists`' titles, fetching those not kept already,
/// until the job is asked to stop: how many of them are kept. One that
/// can't be fetched is fetched when it's first shown, as any title's that
/// isn't here.
async fn keep_posters(catalog: &Catalog, blobs: &Blobs, http: &OutsideClient, lists: &TmdbLists, job: &JobCx) -> usize {
    let mut kept = 0;
    for some in with_posters(lists).chunks(POSTERS_AT_ONCE) {
        if job.should_stop() {
            break;
        }
        let fetched = futures_util::future::join_all(
            some.iter().map(|(kind, tmdb)| crate::not_here::poster(catalog, blobs, http, kind, tmdb)),
        )
        .await;
        for ((kind, tmdb), poster) in some.iter().zip(fetched) {
            match poster {
                Ok(Some(_)) => kept += 1,
                Ok(None) => {}
                Err(err) => tracing::warn!("the poster of TMDB {kind} {tmdb} couldn't be kept: {err}"),
            }
        }
    }
    kept
}

/// How many of each list's first titles have their posters kept before the
/// rest: twice a row, room for a row's titles where some are here or of a
/// kind nothing takes requests for (Popular, with only Radarr, is half shows).
const FIRST_POSTERS: usize = 2 * REQUESTS_ROW_AT_MOST;

/// The titles of `lists` that have a poster, each once, in the lists'
/// order: the first [`FIRST_POSTERS`] of each, then the rest, so the rows'
/// are kept first should the job be stopped.
fn with_posters(lists: &TmdbLists) -> Vec<(&str, &str)> {
    let all = [&lists.trending, &lists.popular, &lists.upcoming];
    let firsts = all.iter().flat_map(|list| list.iter().take(FIRST_POSTERS));
    let rest = all.iter().flat_map(|list| list.iter().skip(FIRST_POSTERS));
    let mut seen = HashSet::new();
    firsts
        .chain(rest)
        .filter(|t| t.poster_url.is_some())
        .map(|t| (t.kind.as_str(), t.tmdb.as_str()))
        .filter(|title| seen.insert(*title))
        .collect()
}

/// TMDB's lists for the day, in the server's language and country.
async fn fetch(catalog: &Catalog, connections: &Connections) -> Result<Fetched, CatalogError> {
    let provider = match crate::provider(connections).await {
        Ok(Some(provider)) => provider,
        Ok(None) => return Ok(Fetched::NoTmdb),
        Err(err) => {
            tracing::warn!("the TMDB connection can't be read for TMDB's lists: {err}");
            return Ok(Fetched::Failed);
        }
    };
    let defaults = catalog.defaults().await?;
    let language = crate::provider_language(&defaults.language, &defaults.country);
    let ask = |list| asked(provider.as_ref(), list, &language, &defaults.country);
    let lists = tokio::try_join!(
        ask(DiscoverList::Trending),
        ask(DiscoverList::PopularMovies),
        ask(DiscoverList::PopularShows),
        ask(DiscoverList::UpcomingMovies)
    );
    match lists {
        Ok((trending, movies, shows, upcoming)) => {
            Ok(Fetched::Lists(TmdbLists { trending, popular: interleaved(movies, shows), upcoming }))
        }
        Err(why) => {
            tracing::info!("TMDB's lists can't be fetched now: {why}");
            Ok(Fetched::Failed)
        }
    }
}

/// `list`'s first [`LIST_PAGES`] pages, as titles to keep, a page at a
/// time, each waiting [`LIST_WAITS_AT_MOST`] at most: any that fails fails
/// the list, so yesterday's is kept whole rather than a part of today's.
async fn asked(
    provider: &dyn MetadataProvider,
    list: DiscoverList,
    language: &str,
    country: &str,
) -> Result<Vec<NewTitle>, String> {
    let mut titles = Vec::new();
    for page in 1..=LIST_PAGES {
        let found =
            match tokio::time::timeout(LIST_WAITS_AT_MOST, provider.discover_list(list, page, language, Some(country)))
                .await
            {
                Ok(Ok(found)) => found,
                Ok(Err(err)) => return Err(err.to_string()),
                Err(_) => return Err("TMDB took too long".into()),
            };
        titles.extend(found.titles.iter().map(new_title));
        if !found.more {
            break;
        }
    }
    Ok(titles)
}

/// Popular movies and shows, one of each in turn.
fn interleaved(movies: Vec<NewTitle>, shows: Vec<NewTitle>) -> Vec<NewTitle> {
    let (mut movies, mut shows) = (movies.into_iter(), shows.into_iter());
    let mut all = Vec::new();
    loop {
        match (movies.next(), shows.next()) {
            (None, None) => return all,
            (movie, show) => all.extend(movie.into_iter().chain(show)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(kind: &str, tmdb: &str) -> NewTitle {
        NewTitle {
            kind: kind.into(),
            tmdb: tmdb.into(),
            title: tmdb.into(),
            date: None,
            year: None,
            overview: None,
            poster_url: None,
            seasons: None,
        }
    }

    #[test]
    fn the_lists_posters_are_kept_each_once() {
        let posted = |kind, tmdb| NewTitle {
            poster_url: Some(format!("https://image.tmdb.org/{tmdb}.jpg")),
            ..title(kind, tmdb)
        };
        let lists = TmdbLists {
            trending: vec![posted("movie", "1"), title("show", "2"), posted("show", "3")],
            popular: vec![posted("movie", "1"), posted("movie", "4")],
            upcoming: vec![posted("movie", "5"), posted("show", "1")],
        };
        // Trending's first is Popular's too; the show without a poster has none to keep.
        assert_eq!(
            with_posters(&lists),
            [("movie", "1"), ("show", "3"), ("movie", "4"), ("movie", "5"), ("show", "1")]
        );
    }

    #[test]
    fn the_rows_posters_are_kept_before_the_rest() {
        let posted = |n: usize| NewTitle {
            poster_url: Some(format!("https://image.tmdb.org/{n}.jpg")),
            ..title("movie", &n.to_string())
        };
        let lists = TmdbLists {
            trending: (0..45).map(posted).collect(),
            popular: (100..145).map(posted).collect(),
            upcoming: Vec::new(),
        };
        let order: Vec<&str> = with_posters(&lists).into_iter().map(|(_, tmdb)| tmdb).collect();
        let expected: Vec<String> =
            (0..40).chain(100..140).chain(40..45).chain(140..145).map(|n| n.to_string()).collect();
        assert_eq!(order, expected);
    }

    #[test]
    fn popular_movies_and_shows_take_turns() {
        let movies = vec![title("movie", "1"), title("movie", "2"), title("movie", "3")];
        let shows = vec![title("show", "9")];
        let ids: Vec<String> = interleaved(movies, shows).into_iter().map(|t| t.tmdb).collect();
        assert_eq!(ids, ["1", "9", "2", "3"]);
    }
}
