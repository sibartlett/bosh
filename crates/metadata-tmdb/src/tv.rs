//! TMDB's shows: a search, a show with its credits, age ratings, pictures,
//! other ids and related shows (`append_to_response`), and its seasons one by one, each
//! with its episodes, their guest stars and stills.

use metadata_api::{
    CAST_AT_MOST, Credit, EPISODES_AT_MOST, Episode, GUESTS_AT_MOST, LONG_TEXT_AT_MOST, MovieCandidate, Picture,
    SEASONS_AT_MOST, Season, SeasonSummary, Show, TEXT_AT_MOST, bounded,
};
use serde::Deserialize;

use crate::{
    CastMember, Credits, CrewMember, IMAGES, Images, Named, RelatedPage, crew_role, is_imdb, is_picture_path,
    photo_url, work_pictures, year_of,
};

/// A page of shows found.
#[derive(Deserialize)]
pub(crate) struct ShowPage {
    #[serde(default, deserialize_with = "crate::whole_entries")]
    pub results: Vec<ShowResult>,
}

/// What `/find` gives of shows.
#[derive(Deserialize)]
pub(crate) struct FoundShows {
    #[serde(default, deserialize_with = "crate::whole_entries")]
    pub tv_results: Vec<ShowResult>,
}

#[derive(Deserialize)]
pub(crate) struct ShowResult {
    pub id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    vote_count: Option<u32>,
    #[serde(default)]
    poster_path: Option<String>,
}

impl ShowResult {
    pub(crate) fn into_candidate(self) -> Option<MovieCandidate> {
        let title = bounded(self.name.as_deref()?, TEXT_AT_MOST)?;
        Some(MovieCandidate {
            id: self.id.to_string(),
            original_title: self.original_name.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            year: self.first_air_date.as_deref().and_then(year_of),
            popularity: self.popularity.filter(|p| p.is_finite()).unwrap_or(0.0),
            votes: self.vote_count.unwrap_or(0),
            poster: self
                .poster_path
                .as_deref()
                .filter(|p| is_picture_path(p))
                .map(|path| format!("{IMAGES}w185{path}")),
            title,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct TmdbShow {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    pub(crate) original_language: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    last_air_date: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    episode_run_time: Vec<u32>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    genres: Vec<Named>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    networks: Vec<Named>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    origin_country: Vec<String>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<u32>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    created_by: Vec<Creator>,
    /// One that can't be read makes the show unreadable, and isn't left out:
    /// the catalog lets go of the episodes of one that isn't listed.
    #[serde(default)]
    seasons: Vec<SeasonEntry>,
    #[serde(default)]
    credits: Option<Credits>,
    #[serde(default)]
    content_ratings: Option<ContentRatings>,
    #[serde(default)]
    pub(crate) images: Option<Images>,
    #[serde(default)]
    external_ids: Option<ExternalIds>,
    #[serde(default)]
    recommendations: Option<RelatedPage>,
    #[serde(default)]
    similar: Option<RelatedPage>,
}

#[derive(Deserialize)]
struct Creator {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct SeasonEntry {
    #[serde(default)]
    season_number: Option<u32>,
    #[serde(default)]
    episode_count: Option<u32>,
}

#[derive(Deserialize, Default)]
struct ContentRatings {
    #[serde(default, deserialize_with = "crate::whole_entries")]
    results: Vec<ContentRating>,
}

#[derive(Deserialize)]
struct ContentRating {
    #[serde(default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    rating: Option<String>,
}

#[derive(Deserialize, Default)]
struct ExternalIds {
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    tvdb_id: Option<u64>,
}

/// A country code as TMDB gives it: two capitals.
fn is_country(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())
}

/// Each name once, bounded, at most a list's worth.
fn names(list: Vec<Named>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in list.into_iter().filter_map(|n| n.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST))) {
        if names.len() < metadata_api::LIST_AT_MOST && !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    names
}

/// A `YYYY-MM-DD` date, else none.
fn date(d: Option<String>) -> Option<String> {
    d.filter(|d| d.len() == 10 && year_of(d).is_some())
}

/// The status a show's is called in the catalog (catalog.md#kinds).
fn status(status: &str) -> Option<&'static str> {
    match status {
        "Returning Series" | "In Production" | "Planned" | "Pilot" => Some("continuing"),
        "Ended" => Some("ended"),
        "Canceled" | "Cancelled" => Some("canceled"),
        _ => None,
    }
}

impl TmdbShow {
    /// The show, its pictures ordered for a library in `primary`'s
    /// language and the show's `original` one, as pictures are tagged.
    pub(crate) fn into_show(self, primary: &str, original: Option<&str>) -> Show {
        let mut ids = vec![("tmdb", self.id.to_string())];
        let external = self.external_ids.unwrap_or_default();
        if let Some(tvdb) = external.tvdb_id.filter(|id| *id > 0) {
            ids.push(("tvdb", tvdb.to_string()));
        }
        if let Some(imdb) = external.imdb_id.filter(|id| is_imdb(id)) {
            ids.push(("imdb", imdb));
        }
        let pictures = work_pictures(
            self.poster_path.as_ref(),
            self.backdrop_path.as_ref(),
            self.images.unwrap_or_default(),
            primary,
            original,
        );
        let mut credits = self.credits.map(Credits::into_credits).unwrap_or_default();
        // Its creators, after its cast, before the rest of its crew.
        let at = credits.iter().position(|c| c.role != "cast").unwrap_or(credits.len());
        let mut creators: Vec<Credit> = Vec::new();
        for creator in self.created_by {
            let Some(name) = creator.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)) else { continue };
            let person = creator.id.to_string();
            if creators.iter().any(|c| c.person == person) || creators.len() >= 10 {
                continue;
            }
            creators.push(Credit {
                order: u32::try_from(creators.len()).unwrap_or(u32::MAX),
                person,
                name,
                role: "creator",
                character: None,
                photo: photo_url(creator.profile_path.as_deref()),
            });
        }
        credits.splice(at..at, creators);
        let mut content_ratings: Vec<(String, String)> = Vec::new();
        for rating in self.content_ratings.unwrap_or_default().results {
            let (Some(code), Some(value)) = (rating.iso_3166_1, rating.rating.as_deref().and_then(|r| bounded(r, 16)))
            else {
                continue;
            };
            if is_country(&code) && !content_ratings.iter().any(|(c, _)| *c == code) && content_ratings.len() < 100 {
                content_ratings.push((code, value));
            }
        }
        let mut seasons: Vec<SeasonSummary> = Vec::new();
        for season in self.seasons {
            let Some(number) = season.season_number.filter(|n| *n < 10_000) else { continue };
            if !seasons.iter().any(|s| s.number == number) && seasons.len() < SEASONS_AT_MOST {
                seasons.push(SeasonSummary { number, episodes: season.episode_count.unwrap_or(0) });
            }
        }
        seasons.sort_by_key(|s| s.number);
        let first = date(self.first_air_date);
        let title = self.name.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST));
        let original_title = self.original_name.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST));
        let mut countries: Vec<String> = Vec::new();
        for code in self.origin_country {
            if is_country(&code) && !countries.contains(&code) && countries.len() < metadata_api::LIST_AT_MOST {
                countries.push(code);
            }
        }
        Show {
            ids,
            title: title.or_else(|| original_title.clone()).unwrap_or_else(|| self.id.to_string()),
            original_title,
            original_language: crate::original_language(self.original_language.as_deref()),
            summary: self.overview.as_deref().and_then(|t| bounded(t, LONG_TEXT_AT_MOST)),
            tagline: self.tagline.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            year: first.as_deref().and_then(year_of),
            date: first,
            last_aired: date(self.last_air_date),
            status: self.status.as_deref().and_then(status),
            runtime: self.episode_run_time.into_iter().find_map(crate::runtime),
            genres: names(self.genres),
            studios: names(self.networks),
            countries,
            rating: self.vote_average.filter(|r| r.is_finite() && (0.0..=10.0).contains(r)),
            votes: self.vote_count,
            pictures,
            content_ratings,
            credits,
            seasons,
            related: crate::related("show", self.recommendations, self.similar),
        }
    }
}

/// A show's answer with seasons appended (`append_to_response=season/1,…`):
/// only the seasons are read, each as its own answer would be, and the
/// rest passed over unread.
pub(crate) struct AppendedSeasons(pub(crate) Vec<(u32, TmdbSeason)>);

impl<'de> Deserialize<'de> for AppendedSeasons {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Seasons;
        impl<'de> serde::de::Visitor<'de> for Seasons {
            type Value = AppendedSeasons;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a show")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seasons = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.strip_prefix("season/").and_then(|n| n.parse::<u32>().ok()) {
                        Some(number) => {
                            // One without its number isn't a season: an
                            // error in its place, say.
                            if let Some(season) = map.next_value::<Option<TmdbSeason>>()?
                                && season.season_number.is_some()
                            {
                                seasons.push((number, season));
                            }
                        }
                        None => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AppendedSeasons(seasons))
            }
        }
        deserializer.deserialize_map(Seasons)
    }
}

#[derive(Deserialize)]
pub(crate) struct TmdbSeason {
    #[serde(default)]
    season_number: Option<u32>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    /// One that can't be read makes the season unreadable, and isn't left
    /// out: the catalog lets go of one that isn't listed.
    #[serde(default)]
    episodes: Vec<TmdbEpisode>,
}

#[derive(Deserialize)]
struct TmdbEpisode {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    episode_number: Option<u32>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
    #[serde(default)]
    runtime: Option<u32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<u32>,
    #[serde(default)]
    still_path: Option<String>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    guest_stars: Vec<CastMember>,
    #[serde(default, deserialize_with = "crate::whole_entries")]
    crew: Vec<CrewMember>,
}

impl TmdbSeason {
    pub(crate) fn into_season(self, number: u32) -> Season {
        let mut episodes: Vec<Episode> = Vec::new();
        for episode in self.episodes {
            let Some(n) = episode.episode_number.filter(|n| *n < 100_000) else { continue };
            if episodes.iter().any(|e| e.number == n) || episodes.len() >= EPISODES_AT_MOST {
                continue;
            }
            episodes.push(episode.into_episode(n));
        }
        episodes.sort_by_key(|e| e.number);
        let poster = self.poster_path.filter(|p| is_picture_path(p));
        Season {
            number: self.season_number.unwrap_or(number),
            title: self.name.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            summary: self.overview.as_deref().and_then(|t| bounded(t, LONG_TEXT_AT_MOST)),
            date: date(self.air_date),
            pictures: poster
                .into_iter()
                .map(|path| Picture { kind: "poster", url: format!("{IMAGES}w780{path}"), language: None, tier: None })
                .collect(),
            episodes,
        }
    }
}

/// Whether `name` is one TMDB makes up for an episode it has no name for
/// in a language: its number after or before a word ("Episode 3", "3화"),
/// as an ordinal ("3. epizód"), or as Chinese and Japanese count ("第 3
/// 集"). More words, or punctuation ("Pilot (1)"), make it a title.
fn is_made_up(name: &str, number: u32) -> bool {
    let digits = number.to_string();
    let name = name.trim();
    let name = name.strip_prefix('第').map_or(name, str::trim_start);
    let word = match (name.strip_prefix(&digits), name.strip_suffix(&digits)) {
        (Some(rest), _) => rest.strip_prefix('.').unwrap_or(rest),
        (None, Some(rest)) => rest,
        (None, None) => return false,
    };
    let word = word.trim();
    !word.chars().any(|c| c.is_whitespace() || c.is_ascii_digit() || c.is_ascii_punctuation())
        && word.chars().count() <= 12
}

/// An episode's title, if TMDB has one for it.
fn real_title(episode: &Episode) -> Option<&String> {
    episode.title.as_ref().filter(|title| !is_made_up(title, episode.number))
}

/// Whether TMDB lacks a summary or a title for an episode of `season`: it
/// answers without the one, and makes the other up, where nobody has
/// translated the episode yet.
pub(crate) fn untranslated(season: &Season) -> bool {
    season.episodes.iter().any(|e| e.summary.is_none() || real_title(e).is_none())
}

/// Fills the summaries `season` lacks, its own among them, and the titles
/// TMDB made up for its episodes, from the same season in English. A
/// made-up title stays where the English one is made up too.
pub(crate) fn fill(season: &mut Season, english: Season) {
    season.summary = season.summary.take().or(english.summary);
    for episode in &mut season.episodes {
        let Some(english) = english.episodes.iter().find(|e| e.number == episode.number) else { continue };
        if episode.summary.is_none() {
            episode.summary.clone_from(&english.summary);
        }
        if real_title(episode).is_none()
            && let Some(title) = real_title(english)
        {
            episode.title = Some(title.clone());
        }
    }
}

impl TmdbEpisode {
    fn into_episode(self, number: u32) -> Episode {
        let mut credits: Vec<Credit> = Vec::new();
        let mut guests = self.guest_stars;
        guests.sort_by_key(|g| g.order.unwrap_or(u32::MAX));
        for guest in guests {
            if credits.len() >= GUESTS_AT_MOST.min(CAST_AT_MOST) {
                break;
            }
            let Some(name) = guest.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)) else { continue };
            let person = guest.id.to_string();
            if credits.iter().any(|c| c.person == person) {
                continue;
            }
            credits.push(Credit {
                order: u32::try_from(credits.len()).unwrap_or(u32::MAX),
                person,
                name,
                role: "guest",
                character: guest.character.as_deref().and_then(|c| bounded(c, TEXT_AT_MOST)),
                photo: photo_url(guest.profile_path.as_deref()),
            });
        }
        // An episode's director and writers.
        for member in self.crew {
            let Some(role) = member.job.as_deref().and_then(crew_role).filter(|r| matches!(*r, "director" | "writer"))
            else {
                continue;
            };
            let Some(name) = member.name.as_deref().and_then(|n| bounded(n, TEXT_AT_MOST)) else { continue };
            let person = member.id.to_string();
            if credits.iter().any(|c| c.person == person && c.role == role) || credits.len() >= GUESTS_AT_MOST + 10 {
                continue;
            }
            let order = credits.iter().filter(|c| c.role == role).count();
            credits.push(Credit {
                order: u32::try_from(order).unwrap_or(u32::MAX),
                person,
                name,
                role,
                character: None,
                photo: photo_url(member.profile_path.as_deref()),
            });
        }
        Episode {
            ids: self.id.map(|id| vec![("tmdb", id.to_string())]).unwrap_or_default(),
            number,
            title: self.name.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
            summary: self.overview.as_deref().and_then(|t| bounded(t, LONG_TEXT_AT_MOST)),
            date: date(self.air_date),
            runtime: self.runtime.and_then(crate::runtime),
            rating: self.vote_average.filter(|r| r.is_finite() && (0.0..=10.0).contains(r)),
            votes: self.vote_count,
            still: self.still_path.filter(|p| is_picture_path(p)).map(|p| format!("{IMAGES}w780{p}")),
            credits,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_show_reads_its_ids_status_creators_ratings_and_seasons() {
        let show: TmdbShow = serde_json::from_value(serde_json::json!({
            "id": 1396, "name": "Breaking Bad", "first_air_date": "2008-01-20", "last_air_date": "2013-09-29",
            "status": "Ended", "episode_run_time": [0, 47], "networks": [{"name": "AMC"}], "origin_country": ["US", "x"],
            "created_by": [{"id": 66633, "name": "Vince Gilligan"}],
            "credits": {"cast": [{"id": 17419, "name": "Bryan Cranston", "character": "Walter White", "order": 0}],
                        "crew": [{"id": 9, "name": "M", "job": "Original Music Composer"}]},
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-MA"}, {"iso_3166_1": "usa", "rating": "X"}]},
            "external_ids": {"imdb_id": "tt0903747", "tvdb_id": 81189},
            "seasons": [{"season_number": 1, "episode_count": 7}, {"season_number": 0, "episode_count": 9}]
        }))
        .unwrap();
        let show = show.into_show("en", Some("en"));
        assert_eq!(
            show.ids,
            [("tmdb", "1396".to_owned()), ("tvdb", "81189".to_owned()), ("imdb", "tt0903747".to_owned())]
        );
        assert_eq!((show.year, show.status, show.runtime), (Some(2008), Some("ended"), Some(47)));
        assert_eq!(show.last_aired.as_deref(), Some("2013-09-29"));
        assert_eq!(show.studios, ["AMC"]);
        assert_eq!(show.countries, ["US"]);
        assert_eq!(show.content_ratings, [("US".to_owned(), "TV-MA".to_owned())]);
        let roles: Vec<&str> = show.credits.iter().map(|c| c.role).collect();
        assert_eq!(roles, ["cast", "creator", "composer"]);
        assert_eq!(show.seasons, [SeasonSummary { number: 0, episodes: 9 }, SeasonSummary { number: 1, episodes: 7 }]);
    }

    #[test]
    fn names_tmdb_makes_up_are_told_from_titles() {
        let made_up =
            ["Episode 3", "Épisode 3", "Folge 3", "Bölüm 3", "第 3 集", "第3話", "3화", "3. epizód", "3. Bölüm", "3"];
        for name in made_up {
            assert!(is_made_up(name, 3), "{name}");
        }
        let titles = [
            "Pilot (3)",
            "Episode 13",
            "Collision",
            "3 Days Later Than Planned",
            "Chapter Three",
            "Episode 3.5",
            "Épisode 3 : Le Pont",
            "Die 3 Zwerge",
        ];
        for name in titles {
            assert!(!is_made_up(name, 3), "{name}");
        }
    }

    #[test]
    fn a_season_reads_its_episodes_stills_and_guests() {
        let season: TmdbSeason = serde_json::from_value(serde_json::json!({
            "season_number": 1, "name": "Season 1", "air_date": "2008-01-20", "poster_path": "/s1.jpg",
            "episodes": [
                {"id": 62085, "episode_number": 2, "name": "Cat's in the Bag...", "air_date": "2008-01-27",
                 "runtime": 48, "still_path": "/e2.jpg",
                 "guest_stars": [{"id": 5, "name": "G", "character": "Krazy-8", "order": 0}],
                 "crew": [{"id": 6, "name": "D", "job": "Director"}, {"id": 7, "name": "Grip", "job": "Grip"}]},
                {"id": 62084, "episode_number": 1, "name": "Pilot", "still_path": "../x.jpg"},
                {"id": 1, "episode_number": 1, "name": "Twice"}
            ]
        }))
        .unwrap();
        let season = season.into_season(1);
        assert_eq!(season.pictures.len(), 1);
        let numbers: Vec<u32> = season.episodes.iter().map(|e| e.number).collect();
        assert_eq!(numbers, [1, 2]);
        assert_eq!(season.episodes[0].still, None, "a path that could lead elsewhere");
        let second = &season.episodes[1];
        assert_eq!(second.still.as_deref(), Some("https://image.tmdb.org/t/p/w780/e2.jpg"));
        let roles: Vec<(&str, Option<&str>)> =
            second.credits.iter().map(|c| (c.role, c.character.as_deref())).collect();
        assert_eq!(roles, [("guest", Some("Krazy-8")), ("director", None)]);
    }

    #[test]
    fn creators_and_an_episodes_credits_without_their_person_are_left_out() {
        let show: TmdbShow = serde_json::from_value(serde_json::json!({
            "id": 9003, "name": "Paper Lanterns", "created_by": [{"credit_id": "a"}, {"id": 2, "name": "Ines Varga"}],
        }))
        .unwrap();
        let people = |credits: &[Credit]| credits.iter().map(|c| (c.role, c.person.clone())).collect::<Vec<_>>();
        assert_eq!(people(&show.into_show("en", None).credits), [("creator", "2".to_owned())]);

        let season: TmdbSeason = serde_json::from_value(serde_json::json!({
            "season_number": 1,
            "episodes": [
                {"episode_number": 1, "name": "First Light",
                 "guest_stars": [{"character": "Nobody", "order": 0}, {"id": 14, "name": "Tom Asher", "order": 1}],
                 "crew": [{"job": "Director", "person_id": "b"}, {"id": 13, "name": "Ines Varga", "job": "Director"}]},
                {"episode_number": 2, "name": "Rain on Paper", "guest_stars": null, "crew": null},
            ]
        }))
        .unwrap();
        let season = season.into_season(1);
        assert_eq!(people(&season.episodes[0].credits), [("guest", "14".to_owned()), ("director", "13".to_owned())]);
        assert_eq!(season.episodes[1].title.as_deref(), Some("Rain on Paper"));
    }

    #[test]
    fn found_shows_without_an_id_are_left_out() {
        let shows = serde_json::json!([{"name": "No Number"}, {"id": 9003, "name": "Paper Lanterns"}]);
        let ids = |found: Vec<ShowResult>| found.into_iter().map(|r| r.id).collect::<Vec<_>>();
        let page: ShowPage = serde_json::from_value(serde_json::json!({"results": shows})).unwrap();
        assert_eq!(ids(page.results), [9003]);
        let found: FoundShows = serde_json::from_value(serde_json::json!({"tv_results": shows})).unwrap();
        assert_eq!(ids(found.tv_results), [9003]);
        let none: ShowPage = serde_json::from_value(serde_json::json!({"results": null})).unwrap();
        assert!(none.results.is_empty());
        let none: FoundShows = serde_json::from_value(serde_json::json!({"tv_results": null})).unwrap();
        assert!(none.tv_results.is_empty());
    }

    #[test]
    fn a_shows_null_lists_are_empty_ones() {
        let show: TmdbShow = serde_json::from_value(serde_json::json!({
            "id": 9003, "name": "Paper Lanterns",
            "episode_run_time": null, "genres": null, "networks": null, "origin_country": null,
            "content_ratings": {"results": null},
        }))
        .unwrap();
        let show = show.into_show("en", None);
        assert_eq!(show.title, "Paper Lanterns");
        assert!(show.genres.is_empty());
    }

    /// The catalog deletes the episodes a show's provider doesn't list.
    #[test]
    fn seasons_and_episodes_that_cant_be_read_are_not_left_out() {
        for seasons in [serde_json::json!(null), serde_json::json!([{"season_number": 1}, {"season_number": "2"}])] {
            let show = serde_json::json!({"id": 9003, "name": "Paper Lanterns", "seasons": seasons});
            assert!(serde_json::from_value::<TmdbShow>(show).is_err(), "{seasons}");
        }
        for episodes in [serde_json::json!(null), serde_json::json!([{"episode_number": 1}, {"episode_number": "2"}])] {
            let season = serde_json::json!({"season_number": 1, "episodes": episodes});
            assert!(serde_json::from_value::<TmdbSeason>(season).is_err(), "{episodes}");
        }
    }
}
