//! Telling which of a search's candidates a work is
//! ([scanning.md](../../../specs/scanning.md#identifying)): titles compared
//! after folding case, accents, punctuation and articles, and years the
//! same or one off. A candidate is taken only when it scores high and well
//! ahead of the next; otherwise the work waits in Needs a match. A guess is
//! never made for the person to undo.

use metadata_api::MovieCandidate;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A title that's the same once folded.
const SAME_TITLE: i64 = 60;
/// The most a title that isn't the same scores: by how many words it shares.
const LIKE_TITLE: i64 = 40;
const SAME_YEAR: i64 = 30;
/// Release dates differ by country.
const YEAR_OFF_BY_ONE: i64 = 20;
const OTHER_YEAR: i64 = -40;
/// What a candidate must score to be taken: the same title and a year at
/// most one off.
pub const TAKE_AT: i64 = SAME_TITLE + YEAR_OFF_BY_ONE;
/// How far ahead of the next it must be.
pub const AHEAD_BY: i64 = 15;
/// The most a candidate scores: the same title and year.
pub const BEST: i64 = SAME_TITLE + SAME_YEAR;

/// A candidate and its score, with why it scored so.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored<'a> {
    pub candidate: &'a MovieCandidate,
    pub score: i64,
    pub reasons: Vec<Reason>,
}

/// Why a candidate scored as it did, signal by signal, for Needs a match
/// (scanning.md#needs-a-match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The title is the same, once folded.
    TitleSame,
    /// Some of the title's words are the same.
    TitlePartly,
    /// None of the title's words are.
    TitleDifferent,
    YearSame,
    /// One year off: release dates differ by country.
    YearOneOff,
    /// More years off than that.
    YearOff(u32),
    /// The file's name or the candidate has no year.
    YearUnknown,
}

impl Reason {
    /// Its name in the catalog and the API: `title_same`, `year_off`…
    pub fn name(self) -> &'static str {
        match self {
            Self::TitleSame => "title_same",
            Self::TitlePartly => "title_partly",
            Self::TitleDifferent => "title_different",
            Self::YearSame => "year_same",
            Self::YearOneOff => "year_one_off",
            Self::YearOff(_) => "year_off",
            Self::YearUnknown => "year_unknown",
        }
    }

    /// Whether it counts for the candidate.
    pub fn good(self) -> bool {
        matches!(self, Self::TitleSame | Self::YearSame | Self::YearOneOff)
    }

    /// How many years off, where that's what it says.
    pub fn years_off(self) -> Option<u32> {
        match self {
            Self::YearOff(years) => Some(years),
            Self::YearOneOff => Some(1),
            _ => None,
        }
    }
}

/// A score as a share of [`BEST`]: 0 to 100.
pub fn percent(points: i64) -> u8 {
    u8::try_from((points.max(0) * 100 / BEST).min(100)).unwrap_or(100)
}

/// How `candidate` scores as the work titled `title`, of `year`, and why.
pub fn explain(title: &str, year: Option<i32>, candidate: &MovieCandidate) -> (i64, Vec<Reason>) {
    score(&fold(title), year, candidate)
}

/// What the candidates say.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision<'a> {
    /// This one, without doubt.
    Take(&'a MovieCandidate),
    /// None stands out: the candidates, best first.
    Unsure(Vec<Scored<'a>>),
}

/// Which of `candidates` a work titled `title`, of `year`, is.
///
/// With a year, the best must have the same title and a year at most one
/// off, and be [`AHEAD_BY`] ahead of the next. Without one, remakes and
/// namesakes ("Dune" 1984 and 2021) can't be told apart: a candidate is
/// taken only when it's the only one with the same title.
pub fn decide<'a>(title: &str, year: Option<i32>, candidates: &'a [MovieCandidate]) -> Decision<'a> {
    let scored = scored(title, year, candidates);
    let best = scored.first().map_or(i64::MIN, |s| s.score);
    let next = scored.get(1).map_or(i64::MIN, |s| s.score);
    let take = match year {
        Some(_) => best >= TAKE_AT && best.saturating_sub(next) >= AHEAD_BY,
        None => best >= SAME_TITLE && next < SAME_TITLE && best.saturating_sub(next) >= AHEAD_BY,
    };
    match scored.first() {
        Some(first) if take => Decision::Take(first.candidate),
        _ => Decision::Unsure(scored),
    }
}

/// `candidates` scored for a work titled `title`, of `year`, with why:
/// best first, equal scores in the provider's own order.
pub fn scored<'a>(title: &str, year: Option<i32>, candidates: &'a [MovieCandidate]) -> Vec<Scored<'a>> {
    let wanted = fold(title);
    let mut scored: Vec<Scored<'a>> = candidates
        .iter()
        .map(|candidate| {
            let (score, reasons) = score(&wanted, year, candidate);
            Scored { candidate, score, reasons }
        })
        .collect();
    scored.sort_by_key(|s| std::cmp::Reverse(s.score));
    scored
}

fn score(wanted: &str, year: Option<i32>, candidate: &MovieCandidate) -> (i64, Vec<Reason>) {
    let titles = std::iter::once(candidate.title.as_str()).chain(candidate.original_title.as_deref()).map(fold);
    let title = titles
        .map(|title| {
            if !wanted.is_empty() && title == wanted {
                SAME_TITLE
            } else {
                // Words in common (each word of theirs counted once), as
                // a share of both titles' words: never as much as the
                // same title.
                let ours: Vec<&str> = wanted.split(' ').filter(|w| !w.is_empty()).collect();
                let mut theirs: Vec<&str> = title.split(' ').filter(|w| !w.is_empty()).collect();
                let all = ours.len() + theirs.len();
                let mut shared: usize = 0;
                for word in &ours {
                    if let Some(at) = theirs.iter().position(|w| w == word) {
                        theirs.swap_remove(at);
                        shared += 1;
                    }
                }
                if all == 0 {
                    0
                } else {
                    let like = i64::try_from(shared * 2).unwrap_or(0) * LIKE_TITLE / i64::try_from(all).unwrap_or(1);
                    like.min(LIKE_TITLE)
                }
            }
        })
        .max()
        .unwrap_or(0);
    let title_reason = match title {
        SAME_TITLE => Reason::TitleSame,
        0 => Reason::TitleDifferent,
        _ => Reason::TitlePartly,
    };
    let (year, year_reason) = match (year, candidate.year) {
        (Some(ours), Some(theirs)) => match ours.abs_diff(theirs) {
            0 => (SAME_YEAR, Reason::YearSame),
            1 => (YEAR_OFF_BY_ONE, Reason::YearOneOff),
            off => (OTHER_YEAR, Reason::YearOff(off)),
        },
        _ => (0, Reason::YearUnknown),
    };
    (title + year, vec![title_reason, year_reason])
}

/// A title folded for comparing: lower case, without accents or
/// punctuation, `&` as "and", and without a leading article.
pub fn fold(title: &str) -> String {
    let mut plain = String::with_capacity(title.len());
    for c in title.nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase) {
        match c {
            c if c.is_alphanumeric() => plain.push(c),
            '&' => plain.push_str(" and "),
            _ => plain.push(' '),
        }
    }
    let mut words: Vec<&str> = plain.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() > 1 && matches!(words.first(), Some(&("the" | "a" | "an"))) {
        words.remove(0);
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(id: &str, title: &str, year: Option<i32>) -> MovieCandidate {
        MovieCandidate { id: id.into(), title: title.into(), original_title: None, year, popularity: 0.0, poster: None }
    }

    fn taken<'a>(decision: &Decision<'a>) -> Option<&'a str> {
        match decision {
            Decision::Take(c) => Some(c.id.as_str()),
            Decision::Unsure(_) => None,
        }
    }

    #[test]
    fn titles_fold_case_accents_punctuation_and_articles() {
        assert_eq!(fold("The Matrix"), "matrix");
        assert_eq!(fold("Amélie"), "amelie");
        assert_eq!(fold("Léon: The Professional"), "leon the professional");
        assert_eq!(fold("Fast & Furious"), "fast and furious");
        assert_eq!(fold("Fast&Furious"), "fast and furious");
        assert_eq!(fold("Se7en"), "se7en");
        assert_eq!(fold("The"), "the");
        assert_eq!(fold("Wall·E"), "wall e");
    }

    #[test]
    fn remakes_are_told_apart_by_the_year() {
        let dune = [movie("841", "Dune", Some(1984)), movie("438631", "Dune", Some(2021))];
        assert_eq!(taken(&decide("Dune", Some(2021), &dune)), Some("438631"));
        assert_eq!(taken(&decide("Dune", Some(1984), &dune)), Some("841"));
        assert_eq!(taken(&decide("Dune", Some(1985), &dune)), Some("841"), "a year off by one");
        assert_eq!(taken(&decide("Dune", None, &dune)), None, "without a year, it waits");
        assert_eq!(taken(&decide("Dune", Some(2000), &dune)), None, "neither year");
    }

    #[test]
    fn only_a_clear_winner_is_taken() {
        let heat = [movie("949", "Heat", Some(1995)), movie("1", "Heat Wave", Some(1995))];
        assert_eq!(taken(&decide("Heat", Some(1995), &heat)), Some("949"));
        assert_eq!(taken(&decide("heat", None, &heat)), Some("949"), "the only one of that title");
        let twins = [movie("1", "Twins", Some(1988)), movie("2", "Twins", Some(1988))];
        assert_eq!(taken(&decide("Twins", Some(1988), &twins)), None, "two alike");
        assert_eq!(taken(&decide("Heat", Some(1995), &[])), None);
        let tora = [movie("4", "Tora", Some(1970))];
        assert_eq!(
            taken(&decide("Tora! Tora! Tora!", Some(1970), &tora)),
            None,
            "a word said thrice is still one word"
        );
        let unlike = [movie("3", "Something Else", Some(1995))];
        assert_eq!(taken(&decide("Heat", Some(1995), &unlike)), None, "a year alone isn't enough");
    }

    #[test]
    fn each_score_says_why() {
        let beast = movie("1", "Beast", Some(2022));
        assert_eq!(
            explain("Beast", Some(2026), &beast),
            (SAME_TITLE + OTHER_YEAR, vec![Reason::TitleSame, Reason::YearOff(4)])
        );
        assert_eq!(explain("The Beast", Some(2023), &beast).1, vec![Reason::TitleSame, Reason::YearOneOff]);
        assert_eq!(explain("Beast Mode", None, &beast).1, vec![Reason::TitlePartly, Reason::YearUnknown]);
        assert_eq!(explain("Heat", Some(2022), &beast).1, vec![Reason::TitleDifferent, Reason::YearSame]);
        assert!(Reason::YearOneOff.good() && !Reason::YearOff(4).good());
        assert_eq!(Reason::YearOff(4).years_off(), Some(4));
        assert_eq!(Reason::TitlePartly.name(), "title_partly");
    }

    #[test]
    fn the_original_title_counts_too() {
        let mut amelie = movie("194", "Amélie", Some(2001));
        amelie.original_title = Some("Le Fabuleux Destin d'Amélie Poulain".into());
        assert_eq!(taken(&decide("Le Fabuleux Destin d'Amelie Poulain", Some(2001), &[amelie])), Some("194"));
    }
}
