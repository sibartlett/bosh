//! Matching by hand (scanning.md#needs-a-match, web.md#a-works-page): an
//! administrator searches the provider for candidates, scored as matching
//! scores them with why, or looks a work up by an id, and the work becomes
//! the one chosen, with the works named alike beside it when asked. Fix the
//! match on a work's page and Needs a match both come here. Asked as a
//! person waits (interactive): it's their choice, so it's taken whatever
//! the score, and never second-guessed by matching after. A movie is
//! matched to a movie, and a show to a show, with its seasons and
//! episodes ([`crate::shows`]).

use catalog::{Catalog, CatalogError, Written};
use integrations::{Connections, StoreError};
use metadata_api::{MetadataProvider, MovieCandidate, MovieSearch, ProviderError};
use uuid::Uuid;

use crate::score;

/// The most candidates a search gives.
pub const CANDIDATES_AT_MOST: usize = 10;

/// What's searched for, or looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Movie,
    Show,
}

impl Wanted {
    /// What a work of `kind` is matched to: a movie or a show as itself;
    /// nothing for another kind (a season or an episode is matched with
    /// its show).
    pub fn of(kind: &str) -> Option<Self> {
        match kind {
            "movie" => Some(Self::Movie),
            "show" => Some(Self::Show),
            _ => None,
        }
    }
}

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

/// Candidates for a movie or show titled `title`, of `year`, best first,
/// scored as matching scores them; `language` is the provider's, as
/// [`crate::provider_language`] makes it.
pub async fn candidates(
    connections: &Connections,
    wanted: Wanted,
    title: &str,
    year: Option<i32>,
    language: &str,
) -> Result<Vec<Candidate>, FixError> {
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let mut search = MovieSearch { title: title.to_owned(), year, language: language.to_owned() };
    let provider_ref = provider.as_ref();
    let searched = |search: &MovieSearch| {
        let search = search.clone();
        async move {
            match wanted {
                Wanted::Movie => provider_ref.search_movies(&search).await,
                Wanted::Show => provider_ref.search_shows(&search).await,
            }
        }
    };
    let mut found = searched(&search).await?;
    // Releases a year off, and namesakes, as matching looks for them.
    if year.is_some() {
        search.year = None;
        for candidate in searched(&search).await? {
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

/// The movie or show `provider_name` (`tmdb`, or `imdb` or, for a show,
/// `tvdb` looked up on TMDB) calls `id`, as a candidate to choose; `None`
/// if the provider has no such work.
pub async fn look_up(
    connections: &Connections,
    wanted: Wanted,
    provider_name: &str,
    id: &str,
    language: &str,
) -> Result<Option<Candidate>, FixError> {
    let provider = crate::provider(connections).await?.ok_or(FixError::NoProvider)?;
    let Some(own) = own_id(provider.as_ref(), wanted, provider_name, id).await? else {
        return Ok(None);
    };
    let (title, original_title, year, pictures) = match wanted {
        Wanted::Movie => {
            let Some(movie) = provider.movie(&own, language).await? else { return Ok(None) };
            (movie.title, movie.original_title, movie.year, movie.pictures)
        }
        Wanted::Show => {
            let Some(show) = provider.show(&own, language).await? else { return Ok(None) };
            (show.title, show.original_title, show.year, show.pictures)
        }
    };
    Ok(Some(Candidate {
        provider: provider.provider(),
        id: own,
        title,
        original_title,
        year,
        score: 100,
        same_title: false,
        years_off: None,
        poster: pictures.iter().find(|p| p.kind == "poster").map(|p| p.url.clone()),
        reasons: Vec::new(),
    }))
}

/// The provider's own id for the movie or show `provider_name` calls `id`.
async fn own_id(
    provider: &dyn MetadataProvider,
    wanted: Wanted,
    provider_name: &str,
    id: &str,
) -> Result<Option<String>, ProviderError> {
    let id = id.trim();
    if provider_name == provider.provider() {
        Ok(Some(id.to_owned()))
    } else {
        match wanted {
            Wanted::Movie => provider.find_movie(provider_name, id).await,
            Wanted::Show => provider.find_show(provider_name, id).await,
        }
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
/// `id`, or for a show, the show: its ids, metadata, artwork and credits
/// replaced by that work's, what the owner set kept; a show's seasons and
/// episodes too. A work waiting in Needs a match is matched the same way.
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
    rematch_telling(catalog, connections, work, alike, provider_name, id, || ()).await.0
}

/// As [`rematch_with`], calling `about_to_write` once what's written is
/// fetched, just before anything is written (as limits are told of a
/// rating about to change, accounts.md#limits), and giving back what it
/// gave beside the outcome: `None` when it wasn't called, as nothing was to
/// be written. It's given back when the fix fails too, for what plays to be
/// checked all the same; a failed write (a show with its seasons, as one)
/// leaves the work as it was.
pub async fn rematch_telling<T: Send>(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    alike: &[(Uuid, i64)],
    provider_name: &str,
    id: &str,
    about_to_write: impl FnOnce() -> T + Send,
) -> (Result<(Fixed, usize), FixError>, Option<T>) {
    let mut told = None;
    let tell = || told = Some(about_to_write());
    let fixed = async {
        let (fixed, found) = rematch_one(catalog, connections, work, None, provider_name, id, tell).await?;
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
    .await;
    (fixed, told)
}

/// As [`rematch_telling`], for the movie `copy` in `work` alone, matched by
/// a close call (scanning.md#needs-a-match): the only copy of its work, the
/// work is matched; else it leaves the work for one of its own, which is
/// matched, and the work's other copies stay as they are
/// ([`Catalog::write_copy_metadata`]).
pub async fn rematch_copy_telling<T: Send>(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    copy: Uuid,
    provider_name: &str,
    id: &str,
    about_to_write: impl FnOnce() -> T + Send,
) -> (Result<Fixed, FixError>, Option<T>) {
    let mut told = None;
    let tell = || told = Some(about_to_write());
    let fixed = rematch_one(catalog, connections, work, Some(copy), provider_name, id, tell).await.map(|(f, _)| f);
    (fixed, told)
}

/// What became of `work` (of its movie `copy` alone, when given), and,
/// when it became the one chosen, the provider's name and what it wrote,
/// for the works alike.
async fn rematch_one(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
    copy: Option<Uuid>,
    provider_name: &str,
    id: &str,
    about_to_write: impl FnOnce() + Send,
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
    let Some(kind) = catalog.work_kind(work).await? else {
        return Ok((Fixed::Stale, None));
    };
    let Some(wanted) = Wanted::of(&kind) else {
        return Ok((Fixed::Stale, None));
    };
    let Some(own) = own_id(provider.as_ref(), wanted, provider_name, id).await? else {
        return Ok((Fixed::NotFound, None));
    };
    let asked_in = crate::provider_language(&language, &country);
    let (found, show) = match wanted {
        Wanted::Movie => {
            let Some(movie) = provider.movie(&own, &asked_in).await? else {
                return Ok((Fixed::NotFound, None));
            };
            (crate::metadata(&movie, &country), None)
        }
        Wanted::Show => {
            let Some(show) = crate::shows::fetch(provider.as_ref(), &own, &asked_in).await? else {
                return Ok((Fixed::NotFound, None));
            };
            (crate::shows::show_metadata(&show.show, &country), Some(show))
        }
    };
    let found = catalog::Metadata { language: Some(language.clone()), ..found };
    about_to_write();
    // A show with its seasons, in one write.
    let written = match (&show, copy) {
        (Some(show), _) => {
            let (facts, seasons) = crate::shows::to_write(show, &language);
            catalog.rematch_show(work, revision, provider.provider(), &found, &facts, &seasons).await?
        }
        (None, Some(copy)) => catalog.write_copy_metadata(work, revision, copy, provider.provider(), &found).await?,
        (None, None) => catalog.write_metadata(work, revision, provider.provider(), &found, true).await?,
    };
    let fixed = match written {
        Written::Matched => Fixed::Matched,
        Written::Merged { into } => Fixed::Merged { into },
        Written::KeptApart => Fixed::KeptApart,
        Written::Stale => Fixed::Stale,
    };
    Ok((fixed, Some((provider.provider(), found))))
}
