//! TMDB's lists for Requests' rows (catalog.md#requests-rows): trending
//! this week, popular movies and shows, and films coming to cinemas in the
//! server's country, fetched once a day for the server and the same for
//! everyone, with nothing of a profile's sent
//! ([`Catalog::keep_tmdb_lists`]). A job looks each hour whether they're
//! due, as Activity → Tasks shows the other periodic work.

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError, Fetched, NewTitle, TmdbLists};
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use metadata_api::{DiscoverList, MetadataProvider};

use crate::not_here::new_title;

/// Fetches TMDB's lists when they're due.
pub const TMDB_LISTS: &str = "tmdb.lists";
/// How often the job looks: TMDB's lists that couldn't be fetched are
/// asked for again after an hour.
pub const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long each of TMDB's lists may take.
const LIST_WAITS_AT_MOST: Duration = Duration::from_secs(20);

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

pub fn handler(catalog: Catalog, connections: Connections) -> Arc<dyn Handler> {
    Arc::new(Fetch { catalog, connections })
}

struct Fetch {
    catalog: Catalog,
    connections: Connections,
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
                Ok(Some(Fetched::Lists(_))) => {
                    job.done(1);
                    job.summary("Fetched TMDB's lists");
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
    catalog.keep_tmdb_lists(fetched.clone()).await?;
    Ok(Some(fetched))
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

/// `list`, as titles to keep, waiting [`LIST_WAITS_AT_MOST`] at most.
async fn asked(
    provider: &dyn MetadataProvider,
    list: DiscoverList,
    language: &str,
    country: &str,
) -> Result<Vec<NewTitle>, String> {
    match tokio::time::timeout(LIST_WAITS_AT_MOST, provider.discover_list(list, language, Some(country))).await {
        Ok(Ok(found)) => Ok(found.iter().map(new_title).collect()),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("TMDB took too long".into()),
    }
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
    fn popular_movies_and_shows_take_turns() {
        let movies = vec![title("movie", "1"), title("movie", "2"), title("movie", "3")];
        let shows = vec![title("show", "9")];
        let ids: Vec<String> = interleaved(movies, shows).into_iter().map(|t| t.tmdb).collect();
        assert_eq!(ids, ["1", "9", "2", "3"]);
    }
}
