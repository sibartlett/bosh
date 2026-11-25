//! Matching by hand (scanning.md#needs-a-match, web.md#a-works-page): an
//! administrator searches the provider for candidates, scored as matching
//! scores them, or names a work by an id, and the work becomes the one
//! chosen. Asked as a person waits (interactive): it's their choice, so it's
//! taken whatever the score, and never second-guessed by matching after.

use catalog::{Catalog, CatalogError, Written};
use integrations::{Connections, StoreError};
use metadata_api::{MovieCandidate, MovieSearch, ProviderError};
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
        .map(|s| describe(provider.provider(), title, year, s.candidate.clone(), s.score))
        .collect())
}

fn describe(provider: &'static str, title: &str, year: Option<i32>, c: MovieCandidate, points: i64) -> Candidate {
    let wanted = score::fold(title);
    let same_title =
        std::iter::once(c.title.as_str()).chain(c.original_title.as_deref()).any(|t| score::fold(t) == wanted);
    let years_off = match (year, c.year) {
        (Some(ours), Some(theirs)) => Some(ours.abs_diff(theirs)),
        _ => None,
    };
    Candidate {
        provider,
        score: u8::try_from((points.max(0) * 100 / score::BEST).min(100)).unwrap_or(100),
        id: c.id,
        title: c.title,
        original_title: c.original_title,
        year: c.year,
        same_title,
        years_off,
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
    let Some(revision) = catalog.work_revision(work).await? else {
        return Ok(Fixed::Stale);
    };
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let (language, country) = match catalog.libraries_of(work).await?.first() {
        Some(library) => match catalog.library(library.id).await? {
            Some(detail) => (detail.language, detail.country),
            None => return Ok(Fixed::Stale),
        },
        None => {
            let defaults = catalog.defaults().await?;
            (defaults.language, defaults.country)
        }
    };
    let own = if provider_name == provider.provider() {
        Some(id.trim().to_owned())
    } else {
        provider.find_movie(provider_name, id.trim()).await?
    };
    let Some(own) = own else {
        return Ok(Fixed::NotFound);
    };
    let Some(movie) = provider.movie(&own, &crate::provider_language(&language, &country)).await? else {
        return Ok(Fixed::NotFound);
    };
    let found = crate::metadata(&movie, &country);
    Ok(match catalog.write_metadata(work, revision, provider.provider(), &found, true).await? {
        Written::Matched => Fixed::Matched,
        Written::Merged { into } => Fixed::Merged { into },
        Written::KeptApart => Fixed::KeptApart,
        Written::Stale => Fixed::Stale,
    })
}
