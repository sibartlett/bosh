//! Matching by hand (scanning.md#needs-a-match, web.md#a-works-page): an
//! administrator searches the provider for candidates, scored as matching
//! scores them with why, or looks a work up by an id, and the work becomes
//! the one chosen, with the works named alike beside it when asked. Fix the
//! match on a work's page and Needs a match both come here. Asked as a person waits (interactive): it's their choice, so it's
//! taken whatever the score, and never second-guessed by matching after.

use catalog::{Catalog, CatalogError, Written};
use integrations::{Connections, StoreError};
use metadata_api::{MetadataProvider, MovieCandidate, MovieSearch, ProviderError};
use uuid::Uuid;

use crate::score;

/// The most candidates a search gives.
pub const CANDIDATES_AT_MOST: usize = 10;

#[derive(Debug, thiserror::Error)]
pub enum FixError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Connections(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// There's no open TMDB connection to ask.
    #[error("there's no provider to ask")]
    NoProvider,
}

/// A candidate a search found, with why it scored as it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// The provider's name for its ids: `tmdb`.
    pub provider: &'static str,
    pub id: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    /// 0 to 100.
    pub score: u8,
    /// Its title, or original title, is the one searched for once folded.
    pub same_title: bool,
    /// How many years off the year searched for it is, when both are known.
    pub years_off: Option<u32>,
    /// Where the provider keeps its poster, small.
    pub poster: Option<String>,
    /// Why it scored as it did, signal by signal; for one looked up by its
    /// id, none.
    pub reasons: Vec<score::Reason>,
}

/// What became of a match made by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    /// The work is the one chosen now.
    Matched,
    /// Another work was already the one chosen: this one's copies went
    /// there.
    Merged { into: Uuid },
    /// Another work is the one chosen, and the owner keeps the two apart.
    KeptApart,
    /// The provider has no such work.
    NotFound,
    /// The work changed or went meanwhile.
    Stale,
}

/// Candidates for a movie titled `title`, of `year`, best first, scored as
/// matching scores them; `language` is the provider's, as
/// [`crate::provider_language`] makes it.
pub async fn candidates(
    connections: &Connections,
    title: &str,
    year: Option<i32>,
    language: &str,
) -> Result<Vec<Candidate>, FixError> {
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let mut search = MovieSearch { title: title.to_owned(), year, language: language.to_owned() };
    let mut found = provider.search_movies(&search).await?;
    // Releases a year off, and namesakes, as matching looks for them.
    if year.is_some() {
        search.year = None;
        for candidate in provider.search_movies(&search).await? {
            if !found.iter().any(|known| known.id == candidate.id) {
                found.push(candidate);
            }
        }
    }
    Ok(score::scored(title, year, &found)
        .into_iter()
        .take(CANDIDATES_AT_MOST)
        .map(|s| describe(provider.provider(), title, year, s.candidate.clone(), s.score, s.reasons))
        .collect())
}

/// The movie `provider_name` (`tmdb`, or `imdb` looked up on TMDB) calls
/// `id`, as a candidate to choose; `None` if the provider has no such
/// movie.
pub async fn look_up(
    connections: &Connections,
    provider_name: &str,
    id: &str,
    language: &str,
) -> Result<Option<Candidate>, FixError> {
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let Some(own) = own_id(provider.as_ref(), provider_name, id).await? else {
        return Ok(None);
    };
    let Some(movie) = provider.movie(&own, language).await? else {
        return Ok(None);
    };
    Ok(Some(Candidate {
        provider: provider.provider(),
        id: own,
        title: movie.title,
        original_title: movie.original_title,
        year: movie.year,
        score: 100,
        same_title: false,
        years_off: None,
        poster: movie.pictures.iter().find(|p| p.kind == "poster").map(|p| p.url.clone()),
        reasons: Vec::new(),
    }))
}

/// The provider's own id for the movie `provider_name` calls `id`.
async fn own_id(
    provider: &dyn MetadataProvider,
    provider_name: &str,
    id: &str,
) -> Result<Option<String>, ProviderError> {
    let id = id.trim();
    if provider_name == provider.provider() {
        Ok(Some(id.to_owned()))
    } else {
        provider.find_movie(provider_name, id).await
    }
}

fn describe(
    provider: &'static str,
    title: &str,
    year: Option<i32>,
    c: MovieCandidate,
    points: i64,
    reasons: Vec<score::Reason>,
) -> Candidate {
    let wanted = score::fold(title);
    let same_title =
        std::iter::once(c.title.as_str()).chain(c.original_title.as_deref()).any(|t| score::fold(t) == wanted);
    let years_off = match (year, c.year) {
        (Some(ours), Some(theirs)) => Some(ours.abs_diff(theirs)),
        _ => None,
    };
    Candidate {
        provider,
        score: score::percent(points),
        id: c.id,
        title: c.title,
        original_title: c.original_title,
        year: c.year,
        same_title,
        years_off,
        poster: c.poster,
        reasons,
    }
}

/// Makes `work` the movie `provider` (`tmdb`, or `imdb` looked up) calls
/// `id`: its ids, metadata, artwork and credits replaced by that movie's,
/// what the owner set kept. A work waiting in Needs a match is matched the
/// same way.
pub async fn rematch(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    provider_name: &str,
    id: &str,
) -> Result<Fixed, FixError> {
    Ok(rematch_with(catalog, connections, work, &[], provider_name, id).await?.0)
}

/// As [`rematch`], and then the works `alike` (named alike beside it in
/// Needs a match, each with the revision it was read at) the same movie,
/// once `work` is: what became of `work`, and how many of them went with
/// it. One that changed since it was read (matched meanwhile) is left as
/// it is, and one that can't be written is told and passed by: `work` is
/// matched already.
pub async fn rematch_with(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    alike: &[(Uuid, i64)],
    provider_name: &str,
    id: &str,
) -> Result<(Fixed, usize), FixError> {
    let (fixed, found) = rematch_one(catalog, connections, work, provider_name, id).await?;
    let (Fixed::Matched | Fixed::Merged { .. }, Some(found)) = (fixed, found) else {
        return Ok((fixed, 0));
    };
    let mut went = 0;
    for &(other, revision) in alike {
        match catalog.write_metadata(other, revision, found.0, &found.1, true).await {
            Ok(Written::Matched | Written::Merged { .. }) => went += 1,
            Ok(Written::KeptApart | Written::Stale) => {}
            Err(err) => tracing::warn!(%other, "a work named alike can't be matched with the one chosen: {err}"),
        }
    }
    Ok((fixed, went))
}

/// What became of `work`, and, when it became the movie, the provider's
/// name and what it wrote, for the works alike.
async fn rematch_one(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    provider_name: &str,
    id: &str,
) -> Result<(Fixed, Option<(&'static str, catalog::Metadata)>), FixError> {
    let Some(revision) = catalog.work_revision(work).await? else {
        return Ok((Fixed::Stale, None));
    };
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let (language, country) = match catalog.libraries_of(&catalog::Access::everything(), work).await?.first() {
        Some(library) => match catalog.library(library.id).await? {
            Some(detail) => (detail.language, detail.country),
            None => return Ok((Fixed::Stale, None)),
        },
        None => {
            let defaults = catalog.defaults().await?;
            (defaults.language, defaults.country)
        }
    };
    let Some(own) = own_id(provider.as_ref(), provider_name, id).await? else {
        return Ok((Fixed::NotFound, None));
    };
    let Some(movie) = provider.movie(&own, &crate::provider_language(&language, &country)).await? else {
        return Ok((Fixed::NotFound, None));
    };
    let found = catalog::Metadata { language: Some(language.clone()), ..crate::metadata(&movie, &country) };
    let fixed = match catalog.write_metadata(work, revision, provider.provider(), &found, true).await? {
        Written::Matched => Fixed::Matched,
        Written::Merged { into } => Fixed::Merged { into },
        Written::KeptApart => Fixed::KeptApart,
        Written::Stale => Fixed::Stale,
    };
    Ok((fixed, Some((provider.provider(), found))))
}
