//! What recordings read of the guide: a program's airings, the key that
//! tells one program from another across its airings, whether it's a
//! movie, and what the catalog is told to find or make its work.

use catalog::{EpisodeGuess, Guess};
use uuid::Uuid;

/// A program on one of the channels shown, as recordings need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AiringRow {
    pub channel: Uuid,
    pub channel_name: String,
    pub group: Option<Uuid>,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub year: Option<i64>,
    pub series_id: Option<String>,
    pub episode_id: Option<String>,
    pub original_air_date: Option<String>,
    pub new: bool,
    /// The work matching found, where it found one.
    pub work: Option<Uuid>,
}

/// A title as compared: lower case, letters and digits only.
pub fn title_key(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether a series rule, made with the guide's series id `rule_series`
/// (where it gave one) and title `rule_title`, records a program with
/// `series_id` and `title`: by the series ids where both have one, else
/// by the title, the same but for case (ASCII's, as the schedule's query
/// compares titles).
pub fn same_series(rule_series: Option<&str>, rule_title: &str, series_id: Option<&str>, title: &str) -> bool {
    match (rule_series.filter(|s| !s.is_empty()), series_id.filter(|s| !s.is_empty())) {
        (Some(rule), Some(program)) => rule == program,
        _ => title.eq_ignore_ascii_case(rule_title),
    }
}

/// Whether a program is a movie: the guide says so in its categories, or by
/// a Schedules Direct movie's id.
pub(crate) fn is_movie(episode_id: Option<&str>, categories: &[String]) -> bool {
    episode_id.is_some_and(|id| id.starts_with("MV"))
        || categories.iter().any(|c| {
            let c = c.to_lowercase();
            c == "movie" || c == "movies" || c == "film" || c == "feature film"
        })
}

/// Whether [`AiringRow::program_key`] made `key` of a movie, as far as it
/// says: one known by an id that isn't Schedules Direct's doesn't.
pub(super) fn is_movie_key(key: &str) -> bool {
    key.starts_with("m:") || key.starts_with("id:MV")
}

impl AiringRow {
    /// Whether it's a movie: the guide says so in its categories, or by a
    /// Schedules Direct movie's id.
    pub fn is_movie(&self) -> bool {
        is_movie(self.episode_id.as_deref(), &self.categories)
    }

    /// Its own episode id, unless it's a whole show's (Schedules Direct's
    /// `SH…` ids are a show's, the same at every airing).
    fn own_id(&self) -> Option<&str> {
        self.episode_id
            .as_deref()
            .filter(|id| !id.is_empty() && !id.starts_with("SH") && Some(*id) != self.series_id.as_deref())
    }

    /// The series it's of: the guide's series id, else its title's key.
    pub fn series_key(&self) -> String {
        self.series_id.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| title_key(&self.title))
    }

    /// What tells this program from others across its airings: its own id,
    /// else a movie's title and year, an episode's numbers, title or first
    /// air date; else this airing alone.
    pub fn program_key(&self) -> String {
        if let Some(id) = self.own_id() {
            return format!("id:{id}");
        }
        if self.is_movie() {
            return format!("m:{}:{}", title_key(&self.title), self.year.map(|y| y.to_string()).unwrap_or_default());
        }
        let series = self.series_key();
        if let (Some(season), Some(episode)) = (self.season, self.episode) {
            return format!("se:{series}:{season}:{episode}");
        }
        if let Some(subtitle) = self.subtitle.as_deref().map(title_key).filter(|s| !s.is_empty()) {
            return format!("t:{series}:{subtitle}");
        }
        if let Some(date) = &self.original_air_date {
            return format!("d:{series}:{date}");
        }
        format!("a:{series}:{}", self.start)
    }

    /// What the catalog finds or makes its work by: a movie's title and
    /// year; an episode's show, numbers, title, or its air date (this
    /// airing's day in `zone` when the guide gives none).
    pub fn guess(&self, zone: &context::Zone) -> Guess {
        let year = self.year.and_then(|y| i32::try_from(y).ok());
        if self.is_movie() {
            return Guess {
                kind: "movie",
                title: self.title.clone(),
                year,
                ids: Vec::new(),
                edition: None,
                episode: None,
            };
        }
        let numbers: Vec<i64> = self.episode.into_iter().collect();
        let title = self.subtitle.clone().filter(|s| !s.trim().is_empty());
        let date = if numbers.is_empty() && title.is_none() {
            Some(self.original_air_date.clone().unwrap_or_else(|| day_of(self.start, zone)))
        } else {
            None
        };
        Guess {
            kind: "episode",
            title: self.title.clone(),
            year: None,
            ids: Vec::new(),
            edition: None,
            episode: Some(EpisodeGuess {
                season: self.season,
                numbers,
                absolute: false,
                date,
                title,
                show_folder: String::new(),
                folder: String::new(),
            }),
        }
    }
}

/// The day of `ms` in `zone`, as `YYYY-MM-DD`.
pub(crate) fn day_of(ms: i64, zone: &context::Zone) -> String {
    zone.date_at(ms).strftime("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn airing() -> AiringRow {
        AiringRow {
            channel: Uuid::nil(),
            channel_name: "One".into(),
            group: None,
            start: 1_800_000_000_000,
            stop: 1_800_003_600_000,
            title: "The Show".into(),
            subtitle: None,
            description: None,
            categories: Vec::new(),
            season: None,
            episode: None,
            year: None,
            series_id: None,
            episode_id: None,
            original_air_date: None,
            new: false,
            work: None,
        }
    }

    #[test]
    fn a_program_is_known_by_its_id_then_its_numbers_then_its_title() {
        let mut a = airing();
        a.season = Some(2);
        a.episode = Some(3);
        assert_eq!(a.program_key(), "se:theshow:2:3");
        a.episode_id = Some("EP012599310061".into());
        assert_eq!(a.program_key(), "id:EP012599310061");
        // A show's own id is the same at every airing: not an episode's.
        a.episode_id = Some("SH012599310000".into());
        assert_eq!(a.program_key(), "se:theshow:2:3");
        let mut b = airing();
        b.subtitle = Some("The Pilot!".into());
        assert_eq!(b.program_key(), "t:theshow:thepilot");
        let c = airing();
        assert_eq!(c.program_key(), "a:theshow:1800000000000");
    }

    #[test]
    fn a_series_is_matched_by_its_id_where_both_have_one_else_by_title() {
        // Two series of one title, told apart by their ids.
        assert!(same_series(Some("SH1"), "The Office", Some("SH1"), "The Office"));
        assert!(!same_series(Some("SH1"), "The Office", Some("SH2"), "The Office"));
        // One series' id across a changed title.
        assert!(same_series(Some("SH1"), "The Office", Some("SH1"), "The Office (US)"));
        // Without an id on either side, by title, whatever its case.
        assert!(same_series(None, "The Office", Some("SH2"), "THE OFFICE"));
        assert!(same_series(Some("SH1"), "The Office", None, "the office"));
        assert!(same_series(Some(""), "The Office", Some("SH2"), "The Office"));
        // Not one the schedule wouldn't find by its title.
        assert!(!same_series(None, "The Office", None, "The Office!"));
        assert!(!same_series(None, "The Office", None, "Parks"));
    }

    #[test]
    fn a_movie_is_known_by_its_title_and_year() {
        let mut a = airing();
        a.title = "Heat".into();
        a.year = Some(1995);
        a.categories = vec!["Movie".into()];
        assert!(a.is_movie());
        assert_eq!(a.program_key(), "m:heat:1995");
        let guess = a.guess(&context::Zone::utc());
        assert_eq!((guess.kind, guess.year, guess.episode.is_none()), ("movie", Some(1995), true));
    }

    #[test]
    fn an_episode_without_numbers_or_title_is_known_by_its_day() {
        let guess = airing().guess(&context::Zone::utc());
        let episode = guess.episode.unwrap();
        assert_eq!(episode.date.as_deref(), Some("2027-01-15"));
        // 08:00 UTC is the evening before in Honolulu.
        let honolulu = context::Zone::named("Pacific/Honolulu").unwrap();
        assert_eq!(airing().guess(&honolulu).episode.unwrap().date.as_deref(), Some("2027-01-14"));
        assert!(episode.numbers.is_empty());
    }
}
