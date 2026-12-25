//! Matching a show library's shows (scanning.md#identifying): a show
//! waiting to be identified is matched as a movie is, by an id its folder
//! or `tvshow.nfo` gave (TMDB's, or TheTVDB's or IMDb's looked up), else by
//! searching for its title and year and scoring the candidates as movies'
//! are (without runtimes, which a show's files don't tell apart). A show
//! matched takes the provider's metadata, then its seasons and episodes,
//! as many seasons a request as the provider answers for (catalog.md#kinds): episodes the files
//! don't have yet are listed, and those numbered absolutely or by date move
//! to their seasons.
//!
//! A matched show is asked for again when a file brings an episode that
//! isn't identified ([`catalog::Catalog::shows_to_fill`]): a new episode,
//! or one the provider didn't list before.

use catalog::{
    CloseCall, EpisodeFound, MatchCandidate, Metadata, NewArtwork, NewCredit, SeasonFound, ShowFacts, Unmatched,
    Written,
};
use futures_util::{StreamExt, stream};
use metadata_api::{
    Credit, Episode, MetadataProvider, MovieSearch, ProviderError, SEASONS_AT_MOST, Season, SeasonSummary, Show,
};
use uuid::Uuid;

use crate::score::{self, Decision};
use crate::{
    AT_ONCE, BATCH, CANDIDATES_KEPT, MatchError, Matched, Matcher, candidate_with, choose_rating, provider_language,
};

/// A show, with its seasons, as the provider knows it.
pub struct FoundShow {
    pub show: Show,
    pub seasons: Vec<Season>,
}

/// What the provider said of one show.
enum Outcome {
    Found(Box<FoundShow>, Option<CloseCall>),
    Waiting(Vec<MatchCandidate>),
    Unreadable,
}

impl Matcher {
    /// Matches the shows waiting in `library`, then asks again for the
    /// episodes of those matched that files brought new ones to.
    pub(crate) async fn match_shows(
        &self,
        provider: &dyn MetadataProvider,
        detail: &catalog::LibraryDetail,
        title: Option<Uuid>,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let library = detail.library.id;
        let (language, country) = (detail.language.as_str(), detail.country.as_str());
        let asked_in = provider_language(language, country);
        let tried_before = self.context.now_ms().saturating_sub(context::ms(crate::TRY_AGAIN_AFTER));
        let mut after = None;
        // As a movie's ([`Matcher::match_in`]).
        let mut again = false;
        loop {
            if stop() {
                matched.stopped = true;
                return Ok(());
            }
            let works = match title {
                Some(work) => self.catalog.unmatched_title(library, work, "show", tried_before).await?,
                None => self.catalog.unmatched_works(library, "show", tried_before, after, BATCH).await?,
            };
            let Some(last) = works.last() else {
                if std::mem::take(&mut again) {
                    after = None;
                    continue;
                }
                break;
            };
            let found_before = matched.matched + matched.merged;
            after = Some((last.added, last.id));
            let (works, asked_in) = (&works, asked_in.as_str());
            let outcomes: Vec<(usize, Result<Outcome, MatchError>)> = stream::iter(0..works.len())
                .map(|n| async move {
                    match works.get(n) {
                        Some(work) => (n, identify(provider, work, asked_in).await),
                        None => (n, Ok(Outcome::Waiting(Vec::new()))),
                    }
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            let mut failed = None;
            for (n, outcome) in outcomes {
                let Some(work) = works.get(n) else { continue };
                match outcome {
                    Ok(Outcome::Found(found, close)) => {
                        let meta =
                            Metadata { language: Some(detail.language.clone()), ..show_metadata(&found.show, country) };
                        let written =
                            self.catalog.write_match_with(work, provider.provider(), &meta, close.as_ref()).await?;
                        let show = match written {
                            Written::Matched => {
                                matched.matched += 1;
                                Some(work.id)
                            }
                            Written::Merged { into } => {
                                matched.merged += 1;
                                Some(into)
                            }
                            Written::KeptApart => {
                                matched.waiting += 1;
                                None
                            }
                            Written::Stale => {
                                matched.stale += 1;
                                None
                            }
                        };
                        if let Some(show) = show {
                            self.write_seasons(provider, show, &found, &detail.language).await?;
                        }
                    }
                    Ok(Outcome::Waiting(none))
                        if none.is_empty() && self.catalog.take_back_ids(work, provider.provider()).await? =>
                    {
                        again = true;
                    }
                    Ok(outcome @ (Outcome::Waiting(_) | Outcome::Unreadable)) => {
                        let candidates = match &outcome {
                            Outcome::Waiting(candidates) => Some(candidates.as_slice()),
                            _ => None,
                        };
                        if self.catalog.match_failed(work, provider.provider(), candidates).await? {
                            matched.waiting += 1;
                        } else {
                            matched.stale += 1;
                        }
                    }
                    Err(err) => failed = failed.or(Some(err)),
                }
            }
            if matched.matched + matched.merged > found_before {
                self.pictures_due().await;
            }
            if let Some(err) = failed {
                return Err(err);
            }
            if title.is_some() && !std::mem::take(&mut again) {
                return Ok(());
            }
        }
        if title.is_some() {
            return Ok(());
        }
        self.fill_shows(provider, library, &asked_in, country, &detail.language, stop, matched).await
    }

    /// Asks again for the matched shows in `library` whose files brought
    /// episodes not yet identified, and writes what the provider has.
    #[allow(clippy::too_many_arguments, reason = "a run's state, passed down")]
    async fn fill_shows(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        asked_in: &str,
        country: &str,
        language: &str,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let own = provider.provider();
        let mut after = None;
        loop {
            if stop() {
                matched.stopped = true;
                return Ok(());
            }
            let shows = self.catalog.shows_to_fill(library, after, BATCH).await?;
            let Some(last) = shows.last() else { return Ok(()) };
            after = Some(last.id);
            for show in &shows {
                let Some((_, id)) = show.ids.iter().find(|(p, _)| p == own) else { continue };
                let found = match fetch(provider, id, asked_in).await {
                    Ok(Some(found)) => found,
                    // Not asked again until a file brings another episode,
                    // or the show is refreshed.
                    Ok(None) | Err(ProviderError::Malformed(_)) => {
                        self.catalog.show_filled(show.id).await?;
                        continue;
                    }
                    Err(err) => return Err(err.into()),
                };
                let meta = Metadata { language: Some(language.to_owned()), ..show_metadata(&found.show, country) };
                let target = match self.catalog.write_metadata(show.id, show.revision, own, &meta, false).await? {
                    Written::Matched | Written::KeptApart => Some(show.id),
                    Written::Merged { into } => Some(into),
                    Written::Stale => None,
                };
                if let Some(target) = target {
                    self.write_seasons(provider, target, &found, language).await?;
                    matched.credited += 1;
                }
            }
        }
    }

    async fn write_seasons(
        &self,
        provider: &dyn MetadataProvider,
        show: Uuid,
        found: &FoundShow,
        language: &str,
    ) -> Result<(), MatchError> {
        let (facts, seasons) = to_write(found, language);
        self.catalog.write_seasons(show, provider.provider(), &facts, &seasons).await?;
        Ok(())
    }
}

/// What the catalog writes of `found`'s seasons and episodes, in `language`.
pub(crate) fn to_write(found: &FoundShow, language: &str) -> (ShowFacts, Vec<SeasonFound>) {
    let facts = ShowFacts { status: found.show.status.map(str::to_owned) };
    (facts, seasons_found(&found.seasons, &found.show.seasons, language))
}

/// Which show `work` is, and what the provider knows of it, its seasons
/// too. An answer about this show alone that can't be read leaves it
/// waiting; only what's wrong with the provider as a whole fails the run.
async fn identify(provider: &dyn MetadataProvider, work: &Unmatched, language: &str) -> Result<Outcome, MatchError> {
    match find(provider, work, language).await {
        Err(MatchError::Provider(ProviderError::Malformed(why))) => {
            tracing::warn!(work = %work.id, "the provider's answer can't be read: {why}");
            Ok(Outcome::Unreadable)
        }
        outcome => outcome,
    }
}

async fn find(provider: &dyn MetadataProvider, work: &Unmatched, language: &str) -> Result<Outcome, MatchError> {
    let own = provider.provider();
    let named = |name: &str| work.ids.iter().find(|(p, _)| p == name).map(|(_, v)| v.as_str());
    // An id from the show's folder or NFO is taken as certain: looked up,
    // never searched past (scanning.md#identifying).
    let by_id = match (named(own), named("tvdb"), named("imdb")) {
        (Some(id), _, _) => Some(Some(id.to_owned())),
        (None, tvdb, imdb) if tvdb.is_some() || imdb.is_some() => {
            let mut found = None;
            if let Some(tvdb) = tvdb {
                found = provider.find_show("tvdb", tvdb).await?;
            }
            if found.is_none()
                && let Some(imdb) = imdb
            {
                found = provider.find_show("imdb", imdb).await?;
            }
            Some(found)
        }
        _ => None,
    };
    let (id, close) = match by_id {
        Some(Some(id)) => (id, None),
        Some(None) => return Ok(Outcome::Waiting(Vec::new())),
        None => match search(provider, work, language).await? {
            Ok(found) => found,
            Err(candidates) => return Ok(Outcome::Waiting(candidates)),
        },
    };
    Ok(match fetch(provider, &id, language).await? {
        Some(found) => Outcome::Found(Box::new(found), close),
        None => Outcome::Waiting(Vec::new()),
    })
}

/// The show with the provider's `id`, and each season it lists.
pub async fn fetch(
    provider: &dyn MetadataProvider,
    id: &str,
    language: &str,
) -> Result<Option<FoundShow>, ProviderError> {
    let Some(show) = provider.show(id, language).await? else { return Ok(None) };
    let numbers: Vec<u32> = show.seasons.iter().take(SEASONS_AT_MOST).map(|s| s.number).collect();
    let seasons = provider.seasons(id, &numbers, language).await?;
    Ok(Some(FoundShow { show, seasons }))
}

/// Searches for `work` by its title and year, and decides which show it
/// is, as movies are decided: with the year first, then without it. The
/// provider's id and the close call it was, or the best candidates.
async fn search(
    provider: &dyn MetadataProvider,
    work: &Unmatched,
    language: &str,
) -> Result<Result<(String, Option<CloseCall>), Vec<MatchCandidate>>, MatchError> {
    let year = work.year.and_then(|y| i32::try_from(y).ok());
    let mut search = MovieSearch { title: work.title.clone(), year, language: language.to_owned() };
    let mut candidates = provider.search_shows(&search).await?;
    let unknown = |_: &str| None;
    if let Decision::Take(found) = score::decide(&work.title, year, &candidates, score::Known::default(), &unknown) {
        return Ok(Ok((found.id.clone(), None)));
    }
    if year.is_some() {
        search.year = None;
        for candidate in provider.search_shows(&search).await? {
            if !candidates.iter().any(|known| known.id == candidate.id) {
                candidates.push(candidate);
            }
        }
    }
    Ok(match score::decide(&work.title, year, &candidates, score::Known::default(), &unknown) {
        Decision::Take(found) => Ok((found.id.clone(), None)),
        Decision::Close(found, call) => {
            let close = CloseCall {
                settled: call.settled.name().to_owned(),
                chosen: candidate_with(&score::explained(&work.title, year, found), None),
                runners_up: call.runners_up.iter().take(CANDIDATES_KEPT).map(|s| candidate_with(s, None)).collect(),
                revisit: false,
            };
            Ok((found.id.clone(), Some(close)))
        }
        Decision::Unsure(scored) => Err(scored.iter().take(CANDIDATES_KEPT).map(|s| candidate_with(s, None)).collect()),
    })
}

fn credits(credits: &[Credit]) -> Vec<NewCredit> {
    credits
        .iter()
        .map(|c| NewCredit {
            person: c.person.clone(),
            name: c.name.clone(),
            role: c.role.to_owned(),
            character: c.character.clone(),
            order: i64::from(c.order),
            photo_url: c.photo.clone(),
        })
        .collect()
}

/// A provider's show, as the catalog writes it, with its age rating in
/// `country`, or another country's when it has none there
/// ([`catalog::ratings::choose`]).
pub fn show_metadata(show: &Show, country: &str) -> Metadata {
    Metadata {
        ids: show.ids.iter().map(|(provider, id)| ((*provider).to_owned(), id.clone())).collect(),
        title: show.title.clone(),
        original_title: show.original_title.clone(),
        original_language: show.original_language.clone(),
        summary: show.summary.clone(),
        tagline: show.tagline.clone(),
        date: show.date.clone(),
        year: show.year.map(i64::from),
        runtime: show.runtime.map(|minutes| i64::from(minutes) * 60_000),
        genres: show.genres.clone(),
        studios: show.studios.clone(),
        countries: show.countries.clone(),
        rating: show.rating,
        votes: show.votes.map(i64::from),
        artwork: show
            .pictures
            .iter()
            .map(|p| NewArtwork {
                kind: p.kind.to_owned(),
                url: p.url.clone(),
                language: p.language.clone(),
                tier: p.tier,
            })
            .collect(),
        content_rating: choose_rating(&show.content_ratings, country, "show"),
        rating_wanted: Some(country.to_owned()),
        content_ratings: show.content_ratings.clone(),
        credits: credits(&show.credits),
        language: None,
        box_set: None,
        related: crate::related::of(show.related.as_ref()),
    }
}

/// A provider's seasons, as the catalog writes them: each episode with its
/// absolute number, counted across the seasons after the specials. A
/// season the show lists (`listed`) that wasn't fetched counts as many
/// episodes as the listing says, so the seasons after it keep their
/// numbers.
pub fn seasons_found(seasons: &[Season], listed: &[SeasonSummary], language: &str) -> Vec<SeasonFound> {
    let mut counts: std::collections::BTreeMap<u32, i64> =
        listed.iter().filter(|s| s.number > 0).map(|s| (s.number, i64::from(s.episodes))).collect();
    for season in seasons.iter().filter(|s| s.number > 0) {
        counts.insert(season.number, i64::try_from(season.episodes.len()).unwrap_or(i64::MAX));
    }
    let mut ordered: Vec<&Season> = seasons.iter().collect();
    ordered.sort_by_key(|s| s.number);
    ordered
        .into_iter()
        .map(|season| {
            let number = i64::from(season.number);
            let mut absolute: i64 =
                if season.number > 1 { counts.range(1..season.number).map(|(_, n)| n).sum() } else { 0 };
            SeasonFound {
                number,
                metadata: Metadata {
                    title: season.title.clone().unwrap_or_else(|| catalog::season_title(number)),
                    summary: season.summary.clone(),
                    year: season.date.as_deref().and_then(year_of),
                    date: season.date.clone(),
                    artwork: season
                        .pictures
                        .iter()
                        .map(|p| NewArtwork {
                            kind: p.kind.to_owned(),
                            url: p.url.clone(),
                            language: p.language.clone(),
                            tier: p.tier,
                        })
                        .collect(),
                    language: Some(language.to_owned()),
                    ..Metadata::default()
                },
                episodes: season
                    .episodes
                    .iter()
                    .map(|episode| {
                        let counted = (number > 0).then(|| {
                            absolute += 1;
                            absolute
                        });
                        episode_found(episode, counted, language)
                    })
                    .collect(),
            }
        })
        .collect()
}

fn episode_found(episode: &Episode, absolute: Option<i64>, language: &str) -> EpisodeFound {
    let number = i64::from(episode.number);
    EpisodeFound {
        number,
        absolute,
        metadata: Metadata {
            ids: episode.ids.iter().map(|(provider, id)| ((*provider).to_owned(), id.clone())).collect(),
            title: episode.title.clone().unwrap_or_else(|| format!("Episode {number}")),
            summary: episode.summary.clone(),
            year: episode.date.as_deref().and_then(year_of),
            date: episode.date.clone(),
            runtime: episode.runtime.map(|minutes| i64::from(minutes) * 60_000),
            rating: episode.rating,
            votes: episode.votes.map(i64::from),
            artwork: episode
                .still
                .iter()
                .map(|url| NewArtwork { kind: "thumb".to_owned(), url: url.clone(), language: None, tier: None })
                .collect(),
            credits: credits(&episode.credits),
            language: Some(language.to_owned()),
            ..Metadata::default()
        },
    }
}

fn year_of(date: &str) -> Option<i64> {
    date.get(..4).and_then(|y| y.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn season(number: u32, episodes: u32) -> Season {
        Season {
            number,
            title: None,
            summary: None,
            date: None,
            pictures: Vec::new(),
            episodes: (1..=episodes)
                .map(|n| Episode {
                    ids: Vec::new(),
                    number: n,
                    title: None,
                    summary: None,
                    date: None,
                    runtime: None,
                    rating: None,
                    votes: None,
                    still: None,
                    credits: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn absolute_numbers_count_across_seasons_after_the_specials() {
        let found = seasons_found(&[season(2, 2), season(0, 3), season(1, 3)], &[], "en");
        let numbers: Vec<(i64, i64, Option<i64>)> =
            found.iter().flat_map(|s| s.episodes.iter().map(move |e| (s.number, e.number, e.absolute))).collect();
        assert_eq!(
            numbers,
            [
                (0, 1, None),
                (0, 2, None),
                (0, 3, None),
                (1, 1, Some(1)),
                (1, 2, Some(2)),
                (1, 3, Some(3)),
                (2, 1, Some(4)),
                (2, 2, Some(5))
            ]
        );
        assert_eq!(found[0].metadata.title, "Specials");
        // A season listed but not fetched still counts its episodes.
        let listed = [SeasonSummary { number: 1, episodes: 3 }, SeasonSummary { number: 2, episodes: 4 }];
        let found = seasons_found(&[season(1, 3), season(3, 1)], &listed, "en");
        assert_eq!(found[1].episodes[0].absolute, Some(8), "after 3 and 4");
        assert_eq!(found[1].episodes[0].metadata.title, "Episode 1");
    }
}
