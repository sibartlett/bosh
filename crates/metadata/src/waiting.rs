//! What an administrator does in Needs a match
//! ([scanning.md](../../../specs/scanning.md#needs-a-match)): searching
//! again for a work waiting by another title or year, looking a work up by
//! its id, and choosing which work it is. A choice is the owner's: its
//! copies are never second-guessed after.

use catalog::{MatchCandidate, MatchReason, Unmatched, Written};
use metadata_api::{MetadataProvider, MovieSearch};
use uuid::Uuid;

use crate::{CANDIDATES_KEPT, MatchError, Matcher, metadata, provider_language, score};

/// What a search again, or a look-up by id, found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Searched {
    /// The candidates, best first, now kept for the work.
    Found(Vec<MatchCandidate>),
    /// There's no open TMDB connection to ask.
    NoProvider,
    /// The work isn't waiting as it was read (matched or changed meanwhile).
    Stale,
    /// The provider doesn't know the id looked up: the candidates stay.
    NotFound,
}

/// What became of a choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// Written: what became of the work, and how many works named alike
    /// beside it went with it.
    Written {
        written: Written,
        alike: usize,
    },
    /// The provider has no such work.
    Unknown,
    NoProvider,
}

impl Matcher {
    /// The provider, and the language it's asked in for `library`.
    async fn asked(&self, library: Uuid) -> Result<Option<(std::sync::Arc<dyn MetadataProvider>, String)>, MatchError> {
        let Some(provider) = self.provider().await? else { return Ok(None) };
        let language = match self.catalog.library(library).await? {
            Some(detail) => provider_language(&detail.language, &detail.country),
            None => return Ok(None),
        };
        Ok(Some((provider, language)))
    }

    /// Searches again for `work`, waiting in `library`, by `title` and
    /// `year`, and keeps what's found as its candidates, scored against
    /// what was searched for.
    pub async fn search_again(
        &self,
        library: Uuid,
        work: &Unmatched,
        title: &str,
        year: Option<i32>,
    ) -> Result<Searched, MatchError> {
        let Some((provider, language)) = self.asked(library).await? else { return Ok(Searched::NoProvider) };
        let mut search = MovieSearch { title: title.to_owned(), year, language };
        let mut found = provider.search_movies(&search).await?;
        if year.is_some() {
            search.year = None;
            for more in provider.search_movies(&search).await? {
                if !found.iter().any(|known| known.id == more.id) {
                    found.push(more);
                }
            }
        }
        let candidates: Vec<MatchCandidate> = match score::decide(title, year, &found) {
            score::Decision::Take(best) => {
                // The one that stands out, first, then the rest as scored.
                let mut scored: Vec<score::Scored<'_>> = found
                    .iter()
                    .map(|candidate| {
                        let (score, reasons) = score::explain(title, year, candidate);
                        score::Scored { candidate, score, reasons }
                    })
                    .collect();
                scored.sort_by_key(|s| (s.candidate.id != best.id, std::cmp::Reverse(s.score)));
                scored.iter().take(CANDIDATES_KEPT).map(crate::candidate).collect()
            }
            score::Decision::Unsure(scored) => scored.iter().take(CANDIDATES_KEPT).map(crate::candidate).collect(),
        };
        if !self.catalog.replace_candidates(work, provider.provider(), &candidates).await? {
            return Ok(Searched::Stale);
        }
        Ok(Searched::Found(candidates))
    }

    /// Looks up the work `provider_name` (`tmdb` or `imdb`) knows as `id`
    /// for `work`, waiting in `library`, and keeps it as its one candidate.
    /// An id the provider doesn't know is `NotFound`, and changes nothing.
    pub async fn look_up(
        &self,
        library: Uuid,
        work: &Unmatched,
        provider_name: &str,
        id: &str,
    ) -> Result<Searched, MatchError> {
        let Some((provider, language)) = self.asked(library).await? else { return Ok(Searched::NoProvider) };
        let own = if provider_name == provider.provider() {
            Some(id.to_owned())
        } else {
            provider.find_movie(provider_name, id).await?
        };
        let movie = match own {
            Some(own) => provider.movie(&own, &language).await?,
            None => None,
        };
        let candidates: Vec<MatchCandidate> = movie
            .into_iter()
            .filter_map(|movie| {
                let own = movie.ids.first().map(|(_, id)| id.clone())?;
                Some(MatchCandidate {
                    id: own,
                    title: movie.title.clone(),
                    year: movie.year.map(i64::from),
                    score: 100,
                    poster: movie.pictures.iter().find(|p| p.kind == "poster").map(|p| p.url.clone()),
                    poster_blob: None,
                    reasons: vec![MatchReason { kind: "entered".to_owned(), good: true, years_off: None }],
                })
            })
            .collect();
        if candidates.is_empty() {
            return Ok(Searched::NotFound);
        }
        if !self.catalog.replace_candidates(work, provider.provider(), &candidates).await? {
            return Ok(Searched::Stale);
        }
        Ok(Searched::Found(candidates))
    }

    /// Makes `work`, waiting in `library`, the movie the provider knows as
    /// `id`, chosen by the owner, and the works `alike` beside it with it.
    pub async fn choose(
        &self,
        library: Uuid,
        work: &Unmatched,
        id: &str,
        alike: &[Unmatched],
    ) -> Result<Chosen, MatchError> {
        let Some((provider, language)) = self.asked(library).await? else { return Ok(Chosen::NoProvider) };
        let Some(movie) = provider.movie(id, &language).await? else { return Ok(Chosen::Unknown) };
        let country = self.catalog.library(library).await?.map(|detail| detail.country).unwrap_or_default();
        let found = metadata(&movie, &country);
        let written = self.catalog.write_owners_match(work, provider.provider(), &found).await?;
        let mut went = 0;
        if matches!(written, Written::Matched | Written::Merged { .. }) {
            for other in alike {
                if matches!(
                    self.catalog.write_owners_match(other, provider.provider(), &found).await?,
                    Written::Matched | Written::Merged { .. }
                ) {
                    went += 1;
                }
            }
        }
        Ok(Chosen::Written { written, alike: went })
    }
}
