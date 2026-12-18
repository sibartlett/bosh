//! Discover's lists for the day (catalog.md#discover): TMDB's (trending
//! this week, popular movies and shows, films coming to cinemas in the
//! server's country), fetched once a day for the server and the same for
//! everyone, with nothing of a profile's sent; and the libraries' own,
//! worked out with them ([`Catalog::work_out_discover`]). A job looks each
//! hour whether they're due, as Activity → Tasks shows the other periodic
//! work.

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError, DiscoverLists, Fetched, NewTitle};
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use metadata_api::{DiscoverList, MetadataProvider};

use crate::not_here::new_title;

/// Works out Discover's lists when they're due.
pub const DISCOVER: &str = "discover.lists";
/// How often the job looks: TMDB's lists that couldn't be fetched are
/// asked for again after an hour, and a new server's libraries fill.
pub const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long each of TMDB's lists may take.
const LIST_WAITS_AT_MOST: Duration = Duration::from_secs(20);

/// The look, every hour, the first a minute after start.
pub fn schedule() -> Schedule {
    Schedule {
        name: DISCOVER.into(),
        every: CHECK_EVERY,
        kind: DISCOVER,
        subject: String::new(),
        class: Class::Upkeep,
        check: true,
    }
}

pub fn handler(catalog: Catalog, connections: Connections) -> Arc<dyn Handler> {
    Arc::new(WorkOut { catalog, connections })
}

struct WorkOut {
    catalog: Catalog,
    connections: Connections,
}

impl Handler for WorkOut {
    fn kind(&self) -> &'static str {
        DISCOVER
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Worked { fetched, libraries } = match work_out(&self.catalog, &self.connections).await {
                Ok(worked) => worked,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            match fetched {
                Fetched::Failed => {
                    job.failed(1);
                    job.summary("TMDB's lists for Discover couldn't be fetched");
                }
                Fetched::Lists(_) => {
                    job.done(1);
                    job.summary("Fetched TMDB's lists for Discover");
                }
                // Nothing of TMDB's: said only when the libraries' lists were.
                Fetched::NoTmdb | Fetched::NotAsked if libraries => {
                    job.done(1);
                    job.summary("Worked out Discover's rows from the libraries");
                }
                Fetched::NoTmdb | Fetched::NotAsked => job.nothing_to_do(),
            }
            Ok(Done::Finished)
        })
    }
}

/// What [`work_out`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worked {
    /// What asking TMDB came to: [`Fetched::NotAsked`] when it wasn't due.
    pub fetched: Fetched,
    /// Whether the libraries' lists were worked out.
    pub libraries: bool,
}

/// Works out Discover's lists when they're due: TMDB's fetched first when
/// they are (a failure keeps those kept, asked again in an hour), then the
/// libraries' own when they are.
pub async fn work_out(catalog: &Catalog, connections: &Connections) -> Result<Worked, CatalogError> {
    let due = catalog.discover_due().await?;
    let fetched = if due.fetch { fetch(catalog, connections).await? } else { Fetched::NotAsked };
    if due.fetch || due.work_out {
        catalog.work_out_discover(fetched.clone(), due.work_out).await?;
    }
    Ok(Worked { fetched, libraries: due.work_out })
}

/// TMDB's lists for the day, in the server's language and country.
async fn fetch(catalog: &Catalog, connections: &Connections) -> Result<Fetched, CatalogError> {
    let provider = match crate::provider(connections).await {
        Ok(Some(provider)) => provider,
        Ok(None) => return Ok(Fetched::NoTmdb),
        Err(err) => {
            tracing::warn!("the TMDB connection can't be read for Discover's lists: {err}");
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
            Ok(Fetched::Lists(DiscoverLists { trending, popular: interleaved(movies, shows), upcoming }))
        }
        Err(why) => {
            tracing::info!("Discover's lists can't be fetched from TMDB now: {why}");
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
