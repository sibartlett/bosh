//! The `MetadataProvider` role's traits
//! ([integrations.md](../../../specs/integrations.md#roles),
//! [scanning.md](../../../specs/scanning.md#providers)): finding a work by
//! an id or by searching, and fetching what it is. How a provider talks to
//! its service is its own; which work a copy is, and what's written where,
//! are the `metadata` part's and the catalog's.
//!
//! A connection with the role hands out a [`MetadataProvider`]
//! ([`provider_of`]). So far, movies and the people credited in them.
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
/// The most pictures of a kind a movie lists, to choose from.
pub const PICTURES_AT_MOST: usize = 24;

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

/// A movie found by a search, as the provider ranks them.
#[derive(Debug, Clone, PartialEq)]
pub struct MovieCandidate {
    /// The provider's own id for it.
    pub id: String,
    pub title: String,
    pub original_title: Option<String>,
    /// Its first release's year.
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
    /// `cast`, `director`, `writer`, `producer` or `composer`.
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

/// What a search asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieSearch {
    pub title: String,
    /// Only movies released this year, when given.
    pub year: Option<i32>,
    /// BCP 47, with the region: `en-US`, `pt-BR`.
    pub language: String,
}

/// A picture of a work, where the provider keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// `poster`, `backdrop` (catalog.md#artwork).
    pub kind: &'static str,
    /// Where to fetch it, at the size the server serves from.
    pub url: String,
    /// The language of its text; `None` for a picture without any.
    pub language: Option<String>,
}

/// A movie, as the provider knows it, in the language asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Movie {
    /// Every provider id it gives: its own first (`tmdb`, `949`), then
    /// others it knows (`imdb`, `tt0113277`).
    pub ids: Vec<(&'static str, String)>,
    pub title: String,
    pub original_title: Option<String>,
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
}

/// A connection's `MetadataProvider` role.
pub trait MetadataProvider: Send + Sync {
    /// The name its ids go by in the catalog: `tmdb`.
    fn provider(&self) -> &'static str;

    /// The movie with the provider's own `id`; `None` if it has none.
    fn movie<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Movie>>>;

    /// The person with the provider's own `id`; `None` if it has none.
    fn person<'a>(&'a self, id: &'a str, language: &'a str) -> BoxFuture<'a, Result<Option<Person>>>;

    /// The provider's own id for the movie another provider calls `id`
    /// (`imdb`, `tt0113277`); `None` if it doesn't know it, or can't look
    /// that provider's ids up.
    fn find_movie<'a>(&'a self, provider: &'a str, id: &'a str) -> BoxFuture<'a, Result<Option<String>>>;

    /// Movies that may be the one `search` describes, best first, at most
    /// a page of them.
    fn search_movies<'a>(&'a self, search: &'a MovieSearch) -> BoxFuture<'a, Result<Vec<MovieCandidate>>>;

    /// Where the provider keeps the picture named `file` (the last part of
    /// a picture's address, `abc.jpg`), small, for choosing among
    /// candidates; `None` for a name it doesn't give.
    fn small_picture(&self, file: &str) -> Option<String>;
}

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
