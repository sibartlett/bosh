//! What a library's kind changes in a scan: how a file's name is read, the
//! stack it's in, the work it guesses and the NFOs it takes
//! (scanning.md#names, #sidecars).

use catalog::{EpisodeGuess, Guess, NfoSidecar};
use unicode_normalization::UnicodeNormalization;

use crate::episodes::{self, EpisodeName};
use crate::names::{self, MovieName};
use crate::nfo;

/// The kinds of library scanned so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Movies,
    Shows,
}

impl Kind {
    /// The kind of a library of `kind` (catalog's `KINDS`), when it's
    /// scanned.
    pub(crate) fn of(kind: &str) -> Option<Self> {
        match kind {
            "movies" => Some(Self::Movies),
            "shows" => Some(Self::Shows),
            _ => None,
        }
    }

    /// What `path`'s name says.
    pub(crate) fn parse(self, path: &str, max_year: i32) -> Name {
        match self {
            Self::Movies => Name::Movie(names::parse_movie(path, max_year)),
            Self::Shows => Name::Episode(episodes::parse_episode(path, max_year)),
        }
    }

    /// The stack `path` is in: the files of one copy but for their parts.
    pub(crate) fn stack_key(self, path: &str) -> String {
        match self {
            Self::Movies => names::stack_key(path),
            Self::Shows => episodes::stack_key(path),
        }
    }

    /// The name `path`'s stack shares, in the case `path` has it in.
    pub(crate) fn stack_stem(self, path: &str) -> &str {
        match self {
            Self::Movies => names::stack_stem(path),
            Self::Shows => episodes::stack_stem(path),
        }
    }
}

/// What a file's name says, by its library's kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Name {
    Movie(MovieName),
    Episode(EpisodeName),
}

impl Name {
    /// Its number in a stack (`cd1`, `part2`), where it's one.
    pub(crate) fn part(&self) -> Option<u32> {
        match self {
            Self::Movie(name) => name.part,
            Self::Episode(name) => name.part,
        }
    }

    /// The work it names, and its NFO's word over it (catalog.md#identity-and-ids).
    pub(crate) fn guess(&self, nfo: Option<&NfoSidecar>) -> Guess {
        match self {
            Self::Movie(name) => movie_guess(name, nfo),
            Self::Episode(name) => episode_guess(name, nfo),
        }
    }

    /// Whether `other` names the same title, whatever else it says: the
    /// same title and year (a show's where both give one), and an episode's
    /// place in its show, or its own title without one; and the same ids
    /// where both give some.
    pub(crate) fn same_title(&self, other: &Self) -> bool {
        let (one, other) = (self.guess(None), other.guess(None));
        let place = |guess: &Guess| {
            guess.episode.as_ref().map(|e| {
                let own = e.title.clone().filter(|_| e.numbers.is_empty() && e.date.is_none());
                (e.season, e.numbers.clone(), e.date.clone(), own)
            })
        };
        let letters = |guess: &Guess| guess.title.nfc().filter(|c| c.is_alphanumeric()).collect::<String>();
        let title = catalog::same_but_case(&letters(&one), &letters(&other));
        let show = one.episode.is_some() && (one.year.is_none() || other.year.is_none());
        let ids = one.ids == other.ids || one.ids.is_empty() || other.ids.is_empty();
        ids && (show || one.year == other.year) && title && place(&one) == place(&other)
    }
}

/// The work and edition a movie's name says, and its NFO over it: the NFO's
/// ids instead of the name's, its title and year, and its `<edition>`.
fn movie_guess(name: &MovieName, nfo: Option<&NfoSidecar>) -> Guess {
    let mut ids: Vec<(&'static str, String)> = Vec::new();
    for (provider, value) in nfo.map(|nfo| nfo.ids.as_slice()).unwrap_or_default() {
        if let Some(provider) = nfo::provider(provider) {
            ids.push((provider, value.clone()));
        }
    }
    // An NFO's ids are taken whole: a name's could name another work.
    if ids.is_empty() {
        if let Some(tmdb) = name.tmdb_id {
            ids.push(("tmdb", tmdb.to_string()));
        }
        if let Some(imdb) = &name.imdb_id {
            ids.push(("imdb", imdb.clone()));
        }
    }
    let (title, year) = match nfo.and_then(|nfo| Some((nfo.title.clone()?, nfo.year))) {
        Some((title, year)) => (title, year.or(name.year)),
        None => (name.title.clone(), name.year),
    };
    let edition = nfo.and_then(|nfo| nfo.edition.clone()).or_else(|| name.edition.clone());
    Guess { kind: "movie", title, year, ids, edition, episode: None }
}

/// The episode a name says, with its show: the show's folder's title, year
/// and ids, or its `tvshow.nfo`'s over them, as a movie's NFO is over its
/// name. An episode's NFO holds its show's `tvshow.nfo`'s ids, title and
/// year, and none of its own.
fn episode_guess(name: &EpisodeName, nfo: Option<&NfoSidecar>) -> Guess {
    let show_nfo = nfo;
    let mut ids: Vec<(&'static str, String)> = Vec::new();
    for (provider, value) in show_nfo.map(|nfo| nfo.ids.as_slice()).unwrap_or_default() {
        if let Some(provider) = nfo::show_provider(provider) {
            ids.push((provider, value.clone()));
        }
    }
    if ids.is_empty() {
        if let Some(tmdb) = name.tmdb_id {
            ids.push(("tmdb", tmdb.to_string()));
        }
        if let Some(tvdb) = name.tvdb_id {
            ids.push(("tvdb", tvdb.to_string()));
        }
        if let Some(imdb) = &name.imdb_id {
            ids.push(("imdb", imdb.clone()));
        }
    }
    let (title, year) = match show_nfo.and_then(|nfo| Some((nfo.title.clone()?, nfo.year))) {
        Some((title, year)) => (title, year.or(name.year)),
        None => (name.show.clone(), name.year),
    };
    let episode = EpisodeGuess {
        season: name.season.map(i64::from),
        numbers: name.episodes.iter().copied().map(i64::from).collect(),
        absolute: name.absolute,
        date: name.date.clone(),
        title: name.title.clone(),
        show_folder: name.show_folder.clone(),
        folder: name.folder.clone(),
    };
    Guess { kind: "episode", title, year, ids, edition: None, episode: Some(episode) }
}

/// For a location that is the show (its seasons' folders at its root),
/// whose files' names don't name it: the show's title and year from the
/// location's folder (`root`), and the ids in its name where the guess has
/// none of its own (a `tvshow.nfo`'s).
pub(crate) fn name_from_location(guess: &mut Guess, root: &str, max_year: i32) {
    let Some(episode) = &guess.episode else { return };
    if !guess.title.is_empty() || !episode.show_folder.is_empty() {
        return;
    }
    let location = episodes::location_name(root, max_year);
    guess.title = location.title;
    guess.year = guess.year.or(location.year);
    if guess.ids.is_empty() {
        guess.ids.extend(location.tmdb_id.map(|id| ("tmdb", id.to_string())));
        guess.ids.extend(location.tvdb_id.map(|id| ("tvdb", id.to_string())));
        guess.ids.extend(location.imdb_id.map(|id| ("imdb", id)));
    }
}

/// Whether the NFO at `path` is a show folder's `tvshow.nfo`.
pub(crate) fn is_show_nfo(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| name.eq_ignore_ascii_case("tvshow.nfo"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_same_title() {
        let same = |kind: Kind, one: &str, other: &str| kind.parse(one, 2030).same_title(&kind.parse(other, 2030));
        assert!(same(Kind::Movies, "Heat (1995).mkv", "Heat (1995)/Heat (1995) {tmdb-949} 4k.mkv"));
        for (one, other) in [
            ("ΟΔΥΣΣΕΥΣ (1954).mkv", "Οδυσσευς (1954).mkv"),
            ("ΟΔΥΣΣΕΎΣ (1954).mkv", "Οδυσσευ\u{301}ς (1954).mkv"),
            ("KADIN-ERKEK (2001).mkv", "Kadın Erkek (2001).mkv"),
            ("Spider-Man (2002).mkv", "SPIDERMAN (2002).mkv"),
        ] {
            assert!(same(Kind::Movies, one, other) && same(Kind::Movies, other, one), "{one} and {other}");
        }
        assert!(!same(Kind::Movies, "ΟΔΥΣΣΕΥΣ (1954).mkv", "Οδυσσεια (1954).mkv"));
        assert!(!same(Kind::Movies, "Sınır (2001).mkv", "Sinir (2001).mkv"));
        assert!(!same(Kind::Movies, "Heat (1995).mkv", "Heat (1986).mkv"));
        assert!(!same(Kind::Movies, "Wish (2023) {tmdb-1}.mkv", "Wish (2023) {tmdb-2}.mkv"));
        assert!(same(Kind::Shows, "Lost/Season 1/Lost S01E02.mkv", "Lost (2004)/Lost S01E02 1080p.mkv"));
        assert!(!same(Kind::Shows, "Lost/Season 1/Lost S01E02.mkv", "Lost/Season 1/Lost S01E03.mkv"));
        assert!(!same(Kind::Shows, "Lost/Season 1/Pilot.mkv", "Lost/Season 1/Exodus.mkv"));
    }

    #[test]
    fn an_episode_guesses_its_show_from_its_folder_and_its_show_nfo() {
        let name =
            Kind::Shows.parse("Severance (2022) {tvdb-371980}/Season 01/Severance - S01E02 - Half Loop.mkv", 2028);
        let guess = name.guess(None);
        assert_eq!(guess.kind, "episode");
        assert_eq!(guess.title, "Severance");
        assert_eq!(guess.year, Some(2022));
        assert_eq!(guess.ids, vec![("tvdb", "371980".to_owned())]);
        let episode = guess.episode.unwrap();
        assert_eq!((episode.season, episode.numbers.as_slice()), (Some(1), [2].as_slice()));
        assert_eq!(episode.title.as_deref(), Some("Half Loop"));

        let nfo = NfoSidecar {
            path: "Severance (2022) {tvdb-371980}/tvshow.nfo".into(),
            ids: vec![("tmdb".into(), "95396".into())],
            title: Some("Severance".into()),
            year: Some(2022),
            ..NfoSidecar::default()
        };
        assert_eq!(name.guess(Some(&nfo)).ids, vec![("tmdb", "95396".to_owned())]);
        // An episode's own NFO, without its show's, leaves the folder's.
        let own = NfoSidecar { path: "x/Severance - S01E02.nfo".into(), ..NfoSidecar::default() };
        assert_eq!(name.guess(Some(&own)).ids, vec![("tvdb", "371980".to_owned())]);
    }

    #[test]
    fn a_location_that_is_the_show_names_it() {
        let mut guess = Kind::Shows.parse("Season 1/S01E02.mkv", 2028).guess(None);
        name_from_location(&mut guess, "/media/Severance (2022) {tmdb-95396}/", 2028);
        assert_eq!((guess.title.as_str(), guess.year), ("Severance", Some(2022)));
        assert_eq!(guess.ids, vec![("tmdb", "95396".to_owned())]);
    }
}
