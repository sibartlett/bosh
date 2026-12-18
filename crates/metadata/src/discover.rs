//! Discover's lists for the day (catalog.md#discover): TMDB's (trending
//! this week, popular movies and shows, films coming to cinemas in the
//! server's country), fetched once a day for the server and the same for
//! everyone, with nothing of a profile's sent; and the libraries' own,
//! worked out with them ([`Catalog::work_out_discover`]).

use std::time::Duration;

use catalog::{Catalog, CatalogError, DiscoverLists, Fetched, NewTitle};
use integrations::Connections;
use metadata_api::{DiscoverList, MetadataProvider};

use crate::not_here::new_title;

/// How long each of TMDB's lists may take: the day's work waits for it in
/// the background, apart from a server's first visit.
const LIST_WAITS_AT_MOST: Duration = Duration::from_secs(20);

/// Works out Discover's lists when they're due: TMDB's fetched first when
/// they are (a failure keeps those kept, asked again in an hour), then the
/// libraries' own.
pub async fn work_out(catalog: &Catalog, connections: &Connections) -> Result<(), CatalogError> {
    let due = catalog.discover_due().await?;
    if !due.work_out && !due.fetch {
        return Ok(());
    }
    let fetched = if due.fetch { fetch(catalog, connections).await? } else { Fetched::NotAsked };
    catalog.work_out_discover(fetched).await
}

/// TMDB's lists for the day, in the server's language and country.
async fn fetch(catalog: &Catalog, connections: &Connections) -> Result<Fetched, CatalogError> {
    let provider = match crate::provider(connections).await {
        Ok(Some(provider)) => provider,
        Ok(None) => return Ok(Fetched::Failed),
        Err(err) => {
            tracing::warn!("the TMDB connection can't be read for Discover's lists: {err}");
            return Ok(Fetched::Failed);
        }
    };
    let defaults = catalog.defaults().await?;
    let language = crate::provider_language(&defaults.language, &defaults.country);
    let ask = |list| asked(provider.as_ref(), list, &language, &defaults.country);
    let [trending, movies, shows, upcoming] = DiscoverList::ALL;
    match tokio::try_join!(ask(trending), ask(movies), ask(shows), ask(upcoming)) {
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
