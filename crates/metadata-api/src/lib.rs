//! The `MetadataProvider` role's traits
//! ([integrations.md](../../../specs/integrations.md#roles),
//! [scanning.md](../../../specs/scanning.md#providers)): finding a work by
//! an id or by searching, and fetching what it is. How a provider talks to
//! its service is its own; which work a copy is, and what's written where,
//! are the `metadata` part's and the catalog's.
//!
//! A connection with the role hands out a [`MetadataProvider`]
//! ([`provider_of`]). So far, movies and shows, their seasons and episodes,
//! and the people credited in them.
//!
//! Everything a provider gives is untrusted: it bounds what it reads, and
//! the types here carry text already trimmed to [`TEXT_AT_MOST`] and
//! [`LONG_TEXT_AT_MOST`].

use std::sync::Arc;

use integrations::{BoxFuture, Connection, RoleHandle};

/// The most characters a short field (a title, a genre, a tagline) keeps.
pub const TEXT_AT_MOST: usize = 500;
/// The most characters a long field (a summary) keeps.
pub const LONG_TEXT_AT_MOST: usize = 10_000;
/// The most names a list (genres, studios, countries) keeps.
pub const LIST_AT_MOST: usize = 32;
/// The most cast a movie's credits keep, in the provider's order.
pub const CAST_AT_MOST: usize = 50;
/// The most crew credits a movie keeps: its directors, writers, producers
/// and composers.
pub const CREW_AT_MOST: usize = 30;
/// The most titles each of a work's related lists keeps: a page of TMDB's.
pub const RELATED_AT_MOST: usize = 20;
/// The most pictures of a kind a movie lists, to choose from.
pub const PICTURES_AT_MOST: usize = 24;
/// The most seasons a show lists: past this, a show is misread.
pub const SEASONS_AT_MOST: usize = 100;
/// The most episodes a season lists (a daily show's year has a few
/// hundred).
pub const EPISODES_AT_MOST: usize = 500;
/// The most guest stars an episode's credits keep.
pub const GUESTS_AT_MOST: usize = 20;
/// The most titles a person's other credits keep: a long career's films
/// and shows, past their guest spots.
pub const PERSON_TITLES_AT_MOST: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    /// The service refused the connection's key.
    #[error("the service refused the key")]
    Refused,
    /// The service asked to slow down; the connection's budget waits.
    #[error("the service asked to slow down")]
    RateLimited,
    /// The service couldn't be reached, or failed: worth trying later.
    #[error("the service can't be reached: {0}")]
    Unavailable(String),
    /// The service answered this request with something that isn't what
    /// it should be, or refused it alone: asking again won't help.
    #[error("the service's answer can't be read: {0}")]
    Malformed(String),
}

pub type Result<T, E = ProviderError> = std::result::Result<T, E>;

/// A movie or show found by a search, as the provider ranks them.
#[derive(Debug, Clone, PartialEq)]
pub struct MovieCandidate {
    /// The provider's own id for it.
    pub id: String,
    pub title: String,
    pub original_title: Option<String>,
    /// Its first release's year; a show's first episode's.
    pub year: Option<i32>,
    /// The provider's measure of interest in it, for ties.
    pub popularity: f64,
    /// How many have rated it on the provider: steadier than popularity,
    /// for ties.
    pub votes: u32,
    /// Where its poster is, small, for choosing among candidates.
    pub poster: Option<String>,
}

/// A person's part in a movie (catalog.md#people).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    /// The provider's own id for the person.
    pub person: String,
    pub name: String,
    /// `cast`, `director`, `writer`, `producer` or `composer`; for a show,
    /// `creator` too, and for an episode, `guest`.
    pub role: &'static str,
    /// Whom they play, for cast.
    pub character: Option<String>,
    /// Where they come in the provider's list of the role, first first.
    pub order: u32,
    /// Where their photo is, at the size the server serves from.
    pub photo: Option<String>,
}

/// A person, as the provider knows them, in the language asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// Every provider id they have: the provider's own first.
    pub ids: Vec<(&'static str, String)>,
    pub name: String,
    pub biography: Option<String>,
    /// `YYYY-MM-DD`.
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
    pub photo: Option<String>,
}

/// What a search asks for, of movies or of shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieSearch {
    pub title: String,
    /// Only movies released this year, or shows first aired in it, when
    /// given.
    pub year: Option<i32>,
    /// BCP 47, with the region: `en-US`, `pt-BR`.
    pub language: String,
}

/// A picture of a work, where the provider keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// `poster`, `backdrop`, `logo` (catalog.md#artwork).
    pub kind: &'static str,
    /// Where to fetch it, at the size the server serves from.
    pub url: String,
    /// The language of its text; `None` for a picture without any.
    pub language: Option<String>,
    /// A logo's language tier: 0 the library's language, 1 the work's
    /// original one, 2 any (catalog.md#artwork). A light logo is preferred
    /// to dark ones ranked above it only within its tier. `None` for other
    /// kinds.
    pub tier: Option<u8>,
}

/// A movie, as the provider knows it, in the language asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Movie {
    /// Every provider id it gives: its own first (`tmdb`, `949`), then
    /// others it knows (`imdb`, `tt0113277`).
    pub ids: Vec<(&'static str, String)>,
    pub title: String,
    pub original_title: Option<String>,
    /// The language it was made in, ISO 639 (`en`, `ja`): the audio a
    /// profile on "The original language" hears (playback.md#audio).
    pub original_language: Option<String>,
    pub summary: Option<String>,
    pub tagline: Option<String>,
    /// Its first release, `YYYY-MM-DD`.
    pub date: Option<String>,
    pub year: Option<i32>,
    /// Minutes.
    pub runtime: Option<u32>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    /// ISO 3166 codes.
    pub countries: Vec<String>,
    /// 0 to 10, and how many voted.
    pub rating: Option<f64>,
    pub votes: Option<u32>,
    /// Its pictures: the provider's own choice of each kind first, then
    /// others to choose from, each with the language of its text.
    pub pictures: Vec<Picture>,
    /// Its age ratings, by ISO 3166 country: (`US`, `R`).
    pub content_ratings: Vec<(String, String)>,
    /// Who's in it and who made it: cast in order, then crew.
    pub credits: Vec<Credit>,
    /// The collection (box set) it belongs to: the provider's id for it,
    /// and its name.
    pub collection: Option<(String, String)>,
    /// The movies the provider relates it to; `None` when it didn't say.
    pub related: Option<Related>,
}

/// The works of its kind the provider relates a movie or show to
/// (catalog.md#more-like-this), each by the provider's own id, in the
/// provider's order, at most [`RELATED_AT_MOST`] of each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Related {
    /// What people who liked it liked too (TMDB's `recommendations`).
    pub recommended: Vec<String>,
    /// What's like it by its genres and keywords (TMDB's `similar`).
    pub similar: Vec<String>,
    /// What the list of recommendations says of each, in its order: kept
    /// for those that aren't here, at no further call
    /// (automation.md#titles-that-arent-here).
    pub recommended_titles: Vec<TitleFound>,
}

/// A movie or show as one of the provider's lists gives it (a search's
/// result, a recommendation, a person's credit): enough to show it, for
/// a title the server doesn't have (automation.md#titles-that-arent-here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleFound {
    /// `movie` or `show`.
    pub kind: &'static str,
    /// The provider's own id for it.
    pub id: String,
    pub title: String,
    /// Its first release, `YYYY-MM-DD`; a show's first episode's.
    pub date: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    /// Where its poster is, at the size the server serves from.
    pub poster: Option<String>,
    /// A show's seasons by number, specials (`0`) left out: only from
    /// [`MetadataProvider::title`], which asks for the show itself.
    pub seasons: Option<Vec<u32>>,
}

/// One of the provider's lists of what's watched now, for Requests' rows
/// (catalog.md#requests-rows): fetched once a day for the server, the same
/// for everyone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiscoverList {
    /// Movies and shows trending this week.
    Trending,
    /// Popular movies.
    PopularMovies,
    /// Popular shows.
    PopularShows,
    /// Films coming to cinemas.
    UpcomingMovies,
}

/// A page of one of the provider's lists ([`DiscoverList`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverPage {
    /// Its movies and shows, in the provider's order.
    pub titles: Vec<TitleFound>,
    /// Whether the list goes on past this page.
    pub more: bool,
}

/// A person's part in a title, as their own credits list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonTitle {
    pub title: TitleFound,
    /// `cast`, `director`, `writer`, `producer`, `composer` or `creator`.
    pub role: &'static str,
    /// Whom they play, for cast.
    pub character: Option<String>,
}

/// A box set (a film series) as the provider lists it, in the language
/// asked for (catalog.md#box-sets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSetFound {
    /// Its name as given, "Collection" and all; empty when none is.
    pub name: String,
    pub summary: Option<String>,
    /// Where its own poster and backdrop are.
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    /// Its films, in the provider's order: the provider's id for each, its
    /// title and its release date (`YYYY-MM-DD`).
    pub parts: Vec<(String, String, Option<String>)>,
}

/// A show, as the provider knows it, in the language asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Show {
    /// Every provider id it gives: its own first (`tmdb`, `1396`), then
    /// others it knows (`tvdb`, `81189`; `imdb`, `tt0903747`).
    pub ids: Vec<(&'static str, String)>,
    pub title: String,
    pub original_title: Option<String>,
    /// The language it was made in, ISO 639 (`en`, `ja`): the audio a
    /// profile on "The original language" hears (playback.md#audio).
    pub original_language: Option<String>,
    pub summary: Option<String>,
    pub tagline: Option<String>,
    /// Its first episode's air date, `YYYY-MM-DD`, and its last's.
    pub date: Option<String>,
    pub year: Option<i32>,
    pub last_aired: Option<String>,
    /// `continuing`, `ended` or `canceled` (catalog.md#kinds).
    pub status: Option<&'static str>,
    /// An episode's usual minutes.
    pub runtime: Option<u32>,
    pub genres: Vec<String>,
    /// Its networks, as a movie's studios.
    pub studios: Vec<String>,
    pub countries: Vec<String>,
    pub rating: Option<f64>,
    pub votes: Option<u32>,
    pub pictures: Vec<Picture>,
    pub content_ratings: Vec<(String, String)>,
    /// Its regular cast in order, then its creators and crew.
    pub credits: Vec<Credit>,
    /// Its seasons, by number: `0` for specials.
    pub seasons: Vec<SeasonSummary>,
    /// The shows the provider relates it to; `None` when it didn't say.
    pub related: Option<Related>,
}

/// A season as its show lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonSummary {
    pub number: u32,
    pub episodes: u32,
}

/// A season, with its episodes, as the provider knows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Season {
    pub number: u32,
    pub title: Option<String>,
    pub summary: Option<String>,
    /// Its first episode's air date.
    pub date: Option<String>,
    /// Its posters, the provider's choice first.
    pub pictures: Vec<Picture>,
    pub episodes: Vec<Episode>,
}

/// An episode, as its season lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    /// The provider's own id for it, where it gives one.
    pub ids: Vec<(&'static str, String)>,
    /// Its number in its season.
    pub number: u32,
    pub title: Option<String>,
    pub summary: Option<String>,
    /// Its air date, `YYYY-MM-DD`.
    pub date: Option<String>,
    pub runtime: Option<u32>,
    pub rating: Option<f64>,
    pub votes: Option<u32>,
    /// A picture from it (`thumb`), the provider's choice.
    pub still: Option<String>,
    /// Its guest stars, then its directors and writers.
    pub credits: Vec<Credit>,
}

/// A connection's `MetadataProvider` role.
pub trait MetadataProvider: Send + Sync {
    /// The name its ids go by in the catalog: `tmdb`.
    fn provider(&self) -> &'static str;

    /// The movie with the provider's own `id`; `None` if it has none.
    fn movie<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Movie>>>;

    /// The runtime in minutes of the movie with the provider's own `id`,
    /// as [`Self::movie`] gives it: what matching tells tied candidates
    /// apart by. `None` if it has none, or no such movie. A provider that
    /// can answer with less than the whole movie (its pictures, its
    /// credits) does.
    fn movie_runtime<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<u32>>> {
        Box::pin(async move { Ok(self.movie(id, language).await?.and_then(|movie| movie.runtime)) })
    }

    /// The box set with the provider's own `id`, with its films; `None` if
    /// it has none.
    fn box_set<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<BoxSetFound>>>;

    /// The person with the provider's own `id`; `None` if it has none.
    fn person<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Person>>>;

    /// The provider's own id for the movie another provider calls `id`
    /// (`imdb`, `tt0113277`); `None` if it doesn't know it, or can't look
    /// that provider's ids up.
    fn find_movie<'a>(&'a self, provider: &'a str, id: &'a str) -> BoxFuture<'a, Result<Option<String>>>;

    /// Movies that may be the one `search` describes, best first, at most
    /// a page of them.
    fn search_movies<'a>(&'a self, search: &'a MovieSearch) -> BoxFuture<'a, Result<Vec<MovieCandidate>>>;

    /// The show with the provider's own `id`; `None` if it has none.
    fn show<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Show>>>;

    /// Season `number` of the show with the provider's own `id`, with its
    /// episodes; `None` if it has none.
    fn season<'a>(&'a self, show: &'a str, number: u32, language: &'a str) -> BoxFuture<'a, Result<Option<Season>>>;

    /// The seasons `numbers` of the show with the provider's own `id`, as
    /// [`Self::season`] gives each, in the order asked; those it hasn't are
    /// left out. A provider that can answer for several in one request
    /// does; otherwise each is asked for in turn.
    fn seasons<'a>(
        &'a self,
        show: &'a str,
        numbers: &'a [u32],
        language: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Season>>> {
        Box::pin(async move {
            let mut seasons = Vec::new();
            for number in numbers {
                if let Some(season) = self.season(show, *number, language).await? {
                    seasons.push(season);
                }
            }
            Ok(seasons)
        })
    }

    /// The provider's own id for the show another provider calls `id`
    /// (`tvdb`, `81189`; `imdb`, `tt0903747`); `None` if it doesn't know
    /// it, or can't look that provider's ids up.
    fn find_show<'a>(&'a self, provider: &'a str, id: &'a str) -> BoxFuture<'a, Result<Option<String>>>;

    /// Shows that may be the one `search` describes, best first, at most a
    /// page of them.
    fn search_shows<'a>(&'a self, search: &'a MovieSearch) -> BoxFuture<'a, Result<Vec<MovieCandidate>>>;

    /// What the provider relates the movie (`kind` `movie`) or show
    /// (`show`) with its own `id` to, on its own: for works matched before
    /// [`Movie::related`] and [`Show::related`] were kept, or asked again;
    /// the recommendations' titles in `language`. `None` if it has no such
    /// work, or keeps no such lists.
    fn related<'a>(&'a self, kind: &'a str, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Related>>> {
        let _ = (kind, id, language);
        Box::pin(async { Ok(None) })
    }

    /// Movies and shows `query` names, as the provider ranks them, at most
    /// a page of them, in `language`: one request (Search everywhere,
    /// automation.md#titles-that-arent-here). None from a provider that
    /// can't search both at once.
    fn search_titles<'a>(&'a self, query: &'a str, language: &'a str) -> BoxFuture<'a, Result<Vec<TitleFound>>> {
        let _ = (query, language);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The movie (`kind` `movie`) or show (`show`) with the provider's own
    /// `id`, as a page shows a title that isn't here: its own details,
    /// nothing appended. `None` if it has none.
    fn title<'a>(&'a self, kind: &'a str, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<TitleFound>>> {
        let _ = (kind, id, language);
        Box::pin(async { Ok(None) })
    }

    /// Page `page` (from 1) of `list`, in the provider's order, in
    /// `language`; upcoming films as released in `region` (a country's two
    /// letters, or none for anywhere): one request. None from a provider
    /// that keeps no such list.
    fn discover_list<'a>(
        &'a self,
        list: DiscoverList,
        page: u32,
        language: &'a str,
        region: Option<&'a str>,
    ) -> BoxFuture<'a, Result<DiscoverPage>> {
        let _ = (list, page, language, region);
        Box::pin(async { Ok(DiscoverPage::default()) })
    }

    /// The person with the provider's own `id`, with the movies and shows
    /// they're credited in, in one request; `None` if it has none. A
    /// provider that can't answer both at once gives the person alone.
    fn person_with_titles<'a>(
        &'a self,
        id: &'a str,
        language: &'a str,
    ) -> BoxFuture<'a, Result<Option<PersonWithTitles>>> {
        Box::pin(async move { Ok(self.person(id, language).await?.map(|person| (person, Vec::new()))) })
    }

    /// Where the provider keeps the picture named `file` (the last part of
    /// a picture's address, `abc.jpg`), small, for choosing among
    /// candidates; `None` for a name it doesn't give.
    fn small_picture(&self, file: &str) -> Option<String>;
}

/// A person, with the movies and shows they're credited in.
pub type PersonWithTitles = (Person, Vec<PersonTitle>);

/// The name a picture's address ends in: what
/// [`MetadataProvider::small_picture`] takes.
pub fn picture_file(url: &str) -> Option<&str> {
    url.rsplit_once('/').map(|(_, file)| file).filter(|file| !file.is_empty())
}

/// The [`MetadataProvider`] a connection hands out, if it takes the role.
pub fn provider_of(connection: &dyn Connection) -> Option<Arc<dyn MetadataProvider>> {
    let handle = connection.role(integrations::Role::MetadataProvider)?;
    handle.downcast_ref::<ProviderHandle>().map(|handle| handle.0.clone())
}

/// What a connection's [`Connection::role`] returns for the role.
pub fn provider_handle(provider: Arc<dyn MetadataProvider>) -> RoleHandle {
    Arc::new(ProviderHandle(provider))
}

struct ProviderHandle(Arc<dyn MetadataProvider>);

/// `text` trimmed, and cut to at most `chars` characters; `None` when
/// nothing is left.
pub fn bounded(text: &str, chars: usize) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(chars) {
        Some((at, _)) => text[..at].trim_end().to_owned(),
        None => text.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_trimmed_and_cut_by_characters() {
        assert_eq!(bounded("  Heat ", 10).as_deref(), Some("Heat"));
        assert_eq!(bounded("   ", 10), None);
        assert_eq!(bounded("Amélie", 3).as_deref(), Some("Amé"));
        assert_eq!(bounded("ab cd", 3).as_deref(), Some("ab"));
    }
}
