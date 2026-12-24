//! The age a content rating is for ([accounts.md](../../../specs/accounts.md#age-limits)):
//! read by the country the rating was given in, since one rating means
//! different ages in different countries ("A" is for all ages in Denmark
//! and adults in India), movies' and TV's apart where they differ
//! (Canada's PG is 10 for a movie and 8 on TV). A country not here goes by
//! the US's ratings, then by the number in the rating; a rating nothing
//! reads is unrated.
//!
//! The ages are each system's own: the youngest a work so rated is for,
//! 0 for all ages. An advisory rating ("PG", "12A") is the age it advises.
//!
//! **Keeping it up to date.** The table is written by hand, from each
//! country's classification board (the BBFC, the MPA, the FSK…), with the
//! spellings TMDB gives its certifications in (`/certification/movie/list`
//! and `/certification/tv/list`), since matching writes TMDB's. A rating
//! a board adds, or that shows up written another way, is a row added;
//! the tests hold the table's shape (codes, ages, no rating twice). A
//! rating is never taken out or renamed while a limit may name it: a
//! limit set to one Bosh no longer knows holds to works for all ages until
//! it's chosen again, so the ratings a limit is picked from are listed in
//! a test, and changing that list is a choice made on purpose. Works'
//! ages follow a changed table at the next start (`Catalog::rate_all`).

use std::collections::BTreeSet;

/// Where a row of the table applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Both,
    Movies,
    Tv,
}

use Scope::{Both, Movies, Tv};

/// The countries' ratings, in each system's order: a country, where the
/// rating applies, the rating as the system writes it, and its age.
#[rustfmt::skip]
const TABLE: &[(&str, Scope, &str, u8)] = &[
    ("US", Movies, "G", 0), ("US", Movies, "PG", 10), ("US", Movies, "PG-13", 13), ("US", Movies, "R", 17), ("US", Movies, "NC-17", 18),
    ("US", Tv, "TV-Y", 0), ("US", Tv, "TV-G", 0), ("US", Tv, "TV-Y7", 7), ("US", Tv, "TV-PG", 10), ("US", Tv, "TV-14", 14), ("US", Tv, "TV-MA", 17),
    ("GB", Both, "U", 0), ("GB", Both, "PG", 8), ("GB", Both, "12A", 12), ("GB", Both, "12", 12), ("GB", Both, "15", 15), ("GB", Both, "18", 18), ("GB", Both, "R18", 18),
    ("IE", Movies, "G", 0), ("IE", Movies, "PG", 8), ("IE", Movies, "12A", 12), ("IE", Movies, "15A", 15), ("IE", Movies, "16", 16), ("IE", Movies, "18", 18),
    ("IE", Tv, "GA", 0), ("IE", Tv, "CH", 0), ("IE", Tv, "PS", 15), ("IE", Tv, "MA", 18),
    ("CA", Movies, "G", 0), ("CA", Movies, "PG", 10), ("CA", Movies, "14A", 14), ("CA", Movies, "18A", 18), ("CA", Movies, "R", 18), ("CA", Movies, "A", 18),
    ("CA", Movies, "13+", 13), ("CA", Movies, "16+", 16), ("CA", Movies, "18+", 18),
    ("CA", Tv, "C", 0), ("CA", Tv, "C8", 8), ("CA", Tv, "G", 0), ("CA", Tv, "PG", 8), ("CA", Tv, "14+", 14), ("CA", Tv, "18+", 18),
    ("AU", Both, "G", 0), ("AU", Both, "PG", 8), ("AU", Both, "M", 15), ("AU", Both, "MA15+", 15), ("AU", Both, "R18+", 18), ("AU", Both, "X18+", 18),
    ("AU", Tv, "P", 0), ("AU", Tv, "C", 0), ("AU", Tv, "AV15+", 15),
    ("NZ", Both, "G", 0), ("NZ", Both, "PG", 8), ("NZ", Both, "M", 16), ("NZ", Both, "R13", 13), ("NZ", Both, "RP13", 13), ("NZ", Both, "R15", 15),
    ("NZ", Both, "R16", 16), ("NZ", Both, "RP16", 16), ("NZ", Both, "R18", 18), ("NZ", Both, "RP18", 18), ("NZ", Both, "R", 18),
    ("DE", Both, "0", 0), ("DE", Both, "6", 6), ("DE", Both, "12", 12), ("DE", Both, "16", 16), ("DE", Both, "18", 18),
    ("DE", Both, "FSK 0", 0), ("DE", Both, "FSK 6", 6), ("DE", Both, "FSK 12", 12), ("DE", Both, "FSK 16", 16), ("DE", Both, "FSK 18", 18),
    ("AT", Both, "0", 0), ("AT", Both, "6", 6), ("AT", Both, "10", 10), ("AT", Both, "12", 12), ("AT", Both, "14", 14), ("AT", Both, "16", 16), ("AT", Both, "18", 18),
    ("CH", Both, "0", 0), ("CH", Both, "6", 6), ("CH", Both, "8", 8), ("CH", Both, "10", 10), ("CH", Both, "12", 12), ("CH", Both, "14", 14), ("CH", Both, "16", 16), ("CH", Both, "18", 18),
    ("FR", Both, "U", 0), ("FR", Both, "TP", 0), ("FR", Both, "10", 10), ("FR", Both, "12", 12), ("FR", Both, "16", 16), ("FR", Both, "18", 18),
    ("BE", Both, "AL", 0), ("BE", Both, "KT", 0), ("BE", Both, "EA", 0), ("BE", Both, "6", 6), ("BE", Both, "9", 9), ("BE", Both, "12", 12),
    ("BE", Both, "14", 14), ("BE", Both, "16", 16), ("BE", Both, "KNT", 16), ("BE", Both, "ENA", 16), ("BE", Both, "18", 18),
    ("NL", Both, "AL", 0), ("NL", Both, "6", 6), ("NL", Both, "9", 9), ("NL", Both, "12", 12), ("NL", Both, "14", 14), ("NL", Both, "16", 16), ("NL", Both, "18", 18),
    ("DK", Both, "A", 0), ("DK", Both, "7", 7), ("DK", Both, "11", 11), ("DK", Both, "15", 15),
    ("SE", Both, "Btl", 0), ("SE", Both, "7", 7), ("SE", Both, "11", 11), ("SE", Both, "15", 15),
    ("NO", Both, "A", 0), ("NO", Both, "6", 6), ("NO", Both, "9", 9), ("NO", Both, "12", 12), ("NO", Both, "15", 15), ("NO", Both, "18", 18),
    ("FI", Both, "S", 0), ("FI", Both, "T", 0), ("FI", Both, "K-7", 7), ("FI", Both, "K-12", 12), ("FI", Both, "K-16", 16), ("FI", Both, "K-18", 18),
    ("ES", Both, "A", 0), ("ES", Both, "APTA", 0), ("ES", Both, "TP", 0), ("ES", Both, "Ai", 0), ("ES", Both, "7", 7), ("ES", Both, "12", 12),
    ("ES", Both, "16", 16), ("ES", Both, "18", 18), ("ES", Both, "X", 18),
    ("PT", Both, "M/3", 3), ("PT", Both, "M/4", 4), ("PT", Both, "M/6", 6), ("PT", Both, "M/12", 12), ("PT", Both, "M/14", 14), ("PT", Both, "M/16", 16), ("PT", Both, "M/18", 18),
    ("IT", Both, "T", 0), ("IT", Both, "6+", 6), ("IT", Both, "VM14", 14), ("IT", Both, "14+", 14), ("IT", Both, "VM18", 18), ("IT", Both, "18+", 18),
    ("BR", Both, "L", 0), ("BR", Both, "AL", 0), ("BR", Both, "10", 10), ("BR", Both, "12", 12), ("BR", Both, "14", 14), ("BR", Both, "16", 16), ("BR", Both, "18", 18),
    ("MX", Both, "AA", 0), ("MX", Both, "A", 0), ("MX", Both, "B", 12), ("MX", Both, "B-15", 15), ("MX", Both, "C", 18), ("MX", Both, "D", 18),
    ("AR", Both, "ATP", 0), ("AR", Both, "+13", 13), ("AR", Both, "+16", 16), ("AR", Both, "+18", 18), ("AR", Both, "C", 18),
    ("JP", Both, "G", 0), ("JP", Both, "PG12", 12), ("JP", Both, "R15+", 15), ("JP", Both, "R18+", 18),
    ("KR", Both, "ALL", 0), ("KR", Both, "12", 12), ("KR", Both, "15", 15), ("KR", Both, "18", 18), ("KR", Tv, "7", 7), ("KR", Tv, "19", 19),
    ("IN", Both, "U", 0), ("IN", Both, "U/A 7+", 7), ("IN", Both, "UA", 12), ("IN", Both, "U/A 13+", 13), ("IN", Both, "U/A 16+", 16), ("IN", Both, "A", 18), ("IN", Both, "S", 18),
    ("RU", Both, "0+", 0), ("RU", Both, "6+", 6), ("RU", Both, "12+", 12), ("RU", Both, "16+", 16), ("RU", Both, "18+", 18),
    ("PL", Both, "AL", 0), ("PL", Both, "7", 7), ("PL", Both, "12", 12), ("PL", Both, "15", 15), ("PL", Both, "16", 16), ("PL", Both, "18", 18),
    ("HK", Both, "I", 0), ("HK", Both, "IIA", 8), ("HK", Both, "IIB", 15), ("HK", Both, "III", 18),
    ("ZA", Both, "A", 0), ("ZA", Both, "PG", 10), ("ZA", Both, "7-9PG", 7), ("ZA", Both, "10-12PG", 10), ("ZA", Both, "13", 13), ("ZA", Both, "16", 16), ("ZA", Both, "18", 18), ("ZA", Both, "X18", 18),
];

/// Ratings no system gives an age: the work is unrated.
const UNRATED: &[&str] = &["NR", "UNRATED", "NOTRATED", "UR", "NONE", "NA"];

/// The oldest age a limit can be: past it, nothing is held back.
pub const AGE_AT_MOST: u8 = 21;

/// Whether `kind` reads TV's ratings: shows and theirs.
fn is_tv(kind: &str) -> bool {
    matches!(kind, "show" | "season" | "episode")
}

/// A rating as compared: in capitals, without spaces, dashes, slashes or
/// dots, and without a leading "Rated".
fn normal(rating: &str) -> String {
    let rating = rating.trim();
    let rating = match rating.get(..6) {
        Some(head) if head.eq_ignore_ascii_case("rated ") => rating.get(6..).unwrap_or(rating),
        _ => rating,
    };
    rating.chars().filter(|c| !matches!(c, ' ' | '-' | '_' | '/' | '.')).flat_map(char::to_uppercase).collect()
}

/// The age of `rating` in `country`'s table for a work of `kind`, if the
/// table has the country and the rating.
fn in_table(country: &str, kind: &str, rating: &str) -> Option<u8> {
    let tv = is_tv(kind);
    let wanted = normal(rating);
    let rows = || TABLE.iter().filter(|(c, _, r, _)| c.eq_ignore_ascii_case(country) && normal(r) == wanted);
    // The row for movies or TV first, where they differ; then one for
    // both; then the other's (a made-for-TV movie rated TV-MA, a show
    // rated R), rather than reading it as unrated.
    rows()
        .find(|(_, scope, _, _)| *scope == if tv { Tv } else { Movies })
        .or_else(|| rows().find(|(_, scope, _, _)| *scope == Both))
        .or_else(|| rows().next())
        .map(|(_, _, _, age)| *age)
}

/// The rating a work takes from those a source gives (`ratings`, each with
/// its country, which `country_of` reads, and its rating, `rating_of`):
/// `country`'s (the library's), else the US's, else the oldest age,
/// breaking ties by country code, so the same ratings always give the same
/// one, in whatever order they come; a rating without a country (an
/// NFO's bare one, in the owner's own system) comes before those
/// ([catalog.md](../../../specs/catalog.md#content-ratings)). A rating
/// is taken over one that says the work has none ("NR"), which is taken
/// only when there's nothing else; a blank one counts as none. Whichever
/// is taken is stored with its own country, so it's read by that
/// country's table.
pub fn choose<'a, T>(
    ratings: &'a [T],
    country: &str,
    kind: &str,
    country_of: impl Fn(&T) -> Option<&str>,
    rating_of: impl Fn(&T) -> &str,
) -> Option<&'a T> {
    let pick = |keep: fn(&str) -> bool| {
        let given = || ratings.iter().filter(|r| keep(rating_of(r)));
        let of = |wanted: &str| given().find(|r| country_of(r).is_some_and(|c| c.eq_ignore_ascii_case(wanted)));
        of(country).or_else(|| of("US")).or_else(|| {
            given().min_by_key(|r| {
                let code = country_of(r);
                let age = age_of(rating_of(r), code, country, kind);
                (code.is_some(), std::cmp::Reverse(age), code.map(str::to_ascii_uppercase))
            })
        })
    };
    pick(|r| !is_unrated(r)).or_else(|| pick(|r| !r.trim().is_empty()))
}

/// Whether a refresh puts `found` (the rating [`choose`] picked of what's
/// given now, and its country) in place of `current`'s, for a work wanted
/// in `wanted`: a rating over one saying there's none ("NR"), never the
/// other way; else unless `current` is from a country `choose` prefers.
/// Between two countries it prefers alike, the pick is taken whatever the
/// ages: the rating it replaces was lowered, or isn't given any more. A
/// current rating without a country is taken as the wanted country's, as
/// ratings were before they stood in from others.
pub fn prefers(found: (&str, &str), current: (Option<&str>, &str), wanted: &str) -> bool {
    let ((found_country, found_rating), (current_country, current_rating)) = (found, current);
    match (is_unrated(found_rating), is_unrated(current_rating)) {
        (false, true) => return true,
        (true, false) => return false,
        _ => {}
    }
    let current_country = current_country.filter(|c| !c.trim().is_empty()).unwrap_or(wanted);
    let rank = |country: &str| {
        if country.eq_ignore_ascii_case(wanted) {
            0
        } else if country.eq_ignore_ascii_case("US") {
            1
        } else {
            2
        }
    };
    rank(found_country) <= rank(current_country)
}

/// Whether the table has `country`'s ratings.
pub fn has_country(country: &str) -> bool {
    TABLE.iter().any(|(c, ..)| c.eq_ignore_ascii_case(country))
}

/// The age `rating`, given in `country` (or, without one, in `fallback`,
/// the server's country), is for, for a work of `kind`; `None` when it's
/// unrated or can't be read.
pub fn age_of(rating: &str, country: Option<&str>, fallback: &str, kind: &str) -> Option<u8> {
    let country = country.filter(|c| !c.trim().is_empty()).unwrap_or(fallback);
    let wanted = normal(rating);
    if wanted.is_empty() || UNRATED.contains(&wanted.as_str()) {
        return None;
    }
    if let Some(age) = in_table(country, kind, rating) {
        return Some(age);
    }
    if !has_country(country)
        && let Some(age) = in_table("US", kind, rating)
    {
        return Some(age);
    }
    number_in(rating)
}

/// The first number in `rating`, if it's an age.
fn number_in(rating: &str) -> Option<u8> {
    let digits: String =
        rating.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).take(3).collect();
    digits.parse::<u8>().ok().filter(|age| *age <= AGE_AT_MOST)
}

/// A rating of a country's system, as a limit offers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatingOption {
    /// As the system writes it: "12A".
    pub rating: String,
    pub age: u8,
}

/// The countries whose ratings a limit can be picked from, by code.
pub fn rating_countries() -> Vec<&'static str> {
    let countries: BTreeSet<&str> = TABLE.iter().map(|(c, ..)| *c).collect();
    countries.into_iter().collect()
}

/// `country`'s movie ratings, youngest first, each once: what a limit
/// picked as a rating offers. Empty for a country not in the table.
pub fn ratings_of(country: &str) -> Vec<RatingOption> {
    let mut options: Vec<RatingOption> = Vec::new();
    for (c, scope, rating, age) in TABLE {
        if c.eq_ignore_ascii_case(country)
            && *scope != Tv
            && !options.iter().any(|o| normal(&o.rating) == normal(rating))
        {
            options.push(RatingOption { rating: (*rating).to_owned(), age: *age });
        }
    }
    options.sort_by_key(|o| o.age);
    options
}

/// The age of `rating` picked from `country`'s system for a limit, if it's
/// one of the system's.
pub fn limit_age(country: &str, rating: &str) -> Option<u8> {
    ratings_of(country).into_iter().find(|o| normal(&o.rating) == normal(rating)).map(|o| o.age)
}

/// The highest of `country`'s movie ratings for `age` or younger: a plain
/// age said as a rating, where the system has one for it. Of several for
/// the same age, the one whose name carries it ("MA15+" over "M", "18A"
/// over "R"), else the first listed ("C" over "D" in Mexico).
pub fn rating_for(country: &str, age: u8) -> Option<String> {
    let fits: Vec<RatingOption> = ratings_of(country).into_iter().filter(|o| o.age <= age).collect();
    let oldest = fits.iter().map(|o| o.age).max()?;
    let at: Vec<RatingOption> = fits.into_iter().filter(|o| o.age == oldest).collect();
    let named = at.iter().position(|o| names_age(&o.rating, oldest)).unwrap_or(0);
    at.into_iter().nth(named).map(|o| o.rating)
}

/// Whether a rating's name carries `age` as a number of its own ("15",
/// "12A", "FSK 16", "MA15+"; not "R", nor "PG").
pub fn names_age(rating: &str, age: u8) -> bool {
    let age = age.to_string();
    rating.split(|c: char| !c.is_ascii_digit()).any(|n| n == age)
}

/// Whether `rating` says the work has none: "NR", "Not Rated", "N/A", or
/// nothing at all.
pub fn is_unrated(rating: &str) -> bool {
    let wanted = normal(rating);
    wanted.is_empty() || UNRATED.contains(&wanted.as_str())
}

/// Whether two ratings are written the same, as compared: "PG-13" is
/// "pg13".
pub fn same_rating(a: &str, b: &str) -> bool {
    normal(a) == normal(b)
}

/// `country`'s ratings for a work of `kind`, youngest first: every row,
/// another name for one ("FSK 12" beside "12") included, for telling
/// which ratings a list of them leaves out. Empty for a country not in
/// the table.
pub fn ratings_by_age(country: &str, kind: &str) -> Vec<RatingOption> {
    let wanted = if is_tv(kind) { Tv } else { Movies };
    let mut rows: Vec<RatingOption> = TABLE
        .iter()
        .filter(|(c, scope, _, _)| c.eq_ignore_ascii_case(country) && (*scope == Both || *scope == wanted))
        .map(|(_, _, rating, age)| RatingOption { rating: (*rating).to_owned(), age: *age })
        .collect();
    rows.sort_by_key(|o| o.age);
    rows
}

/// The oldest age any of `country`'s ratings is for, movies' and TV's.
pub fn oldest_of(country: &str) -> Option<u8> {
    TABLE.iter().filter(|(c, ..)| c.eq_ignore_ascii_case(country)).map(|(.., age)| *age).max()
}

/// The countries whose systems have `rating`, by code, each once.
pub fn countries_with(rating: &str) -> Vec<&'static str> {
    let wanted = normal(rating);
    let countries: BTreeSet<&str> = TABLE.iter().filter(|(_, _, r, _)| normal(r) == wanted).map(|(c, ..)| *c).collect();
    countries.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rating_is_chosen_by_the_librarys_country_then_the_us_then_the_oldest_age() {
        let pick = |ratings: &[(&str, &str)], country: &str| {
            choose(ratings, country, "movie", |(c, _)| Some(*c), |(_, r)| r)
                .map(|(c, r)| (c.to_string(), r.to_string()))
        };
        let both = [("US", "TV-14"), ("CA", "14+")];
        assert_eq!(pick(&both, "CA"), Some(("CA".into(), "14+".into())));
        assert_eq!(pick(&both, "ca"), Some(("CA".into(), "14+".into())));
        assert_eq!(pick(&[("GB", "15"), ("US", "TV-14")], "CA"), Some(("US".into(), "TV-14".into())));
        assert_eq!(pick(&[("GB", "15"), ("DE", "16")], "CA"), Some(("DE".into(), "16".into())));
        assert_eq!(pick(&[("DE", "6"), ("GB", "18")], "CA"), Some(("GB".into(), "18".into())));
        assert_eq!(pick(&[("US", "NR"), ("GB", "15")], "CA"), Some(("GB".into(), "15".into())), "a rating over NR");
        assert_eq!(pick(&[("GB", "NR"), ("US", "NR")], "CA"), Some(("US".into(), "NR".into())), "NR when that's all");
        assert_eq!(pick(&[("CA", " "), ("US", "TV-14")], "CA"), Some(("US".into(), "TV-14".into())), "blank is none");
        assert_eq!(pick(&[], "CA"), None);
        let local = [(None, "R"), (Some("DE"), "16")];
        assert_eq!(
            choose(&local, "CA", "movie", |(c, _)| *c, |(_, r)| r),
            Some(&(None, "R")),
            "one without a country, the owner's own, before another country's"
        );
    }

    #[test]
    fn a_rating_gives_way_only_to_one_preferred() {
        assert!(prefers(("CA", "14+"), (Some("US"), "TV-14"), "CA"));
        assert!(prefers(("US", "TV-14"), (Some("DE"), "16"), "CA"));
        assert!(prefers(("US", "TV-MA"), (Some("US"), "TV-14"), "CA"), "the same country's, as it changes");
        assert!(!prefers(("US", "TV-14"), (Some("CA"), "14+"), "CA"), "a library's country's rating stays");
        assert!(prefers(("DE", "16"), (Some("GB"), "15"), "CA"));
        assert!(prefers(("GB", "15"), (Some("DE"), "18"), "CA"), "picked now DE's is lower, or gone");
        assert!(!prefers(("DE", "16"), (Some("US"), "TV-14"), "CA"));
        assert!(prefers(("US", "TV-14"), (Some("CA"), "NR"), "CA"), "a rating over none");
        assert!(!prefers(("CA", "NR"), (Some("US"), "TV-14"), "CA"), "never none over a rating");
        assert!(!prefers(("US", "TV-14"), (None, "14+"), "CA"), "without a country: the wanted one's");
        assert!(prefers(("CA", "18+"), (None, "14+"), "CA"));
    }

    #[test]
    fn a_rating_is_read_by_the_country_it_was_given_in() {
        assert_eq!(age_of("A", Some("DK"), "US", "movie"), Some(0));
        assert_eq!(age_of("A", Some("IN"), "US", "movie"), Some(18));
        assert_eq!(age_of("12A", Some("GB"), "US", "movie"), Some(12));
        assert_eq!(age_of("PG-13", Some("US"), "GB", "movie"), Some(13));
        assert_eq!(age_of("pg13", Some("us"), "GB", "movie"), Some(13));
        assert_eq!(age_of("Rated R", Some("US"), "GB", "movie"), Some(17));
    }

    #[test]
    fn movies_and_tv_differ_where_the_system_does() {
        assert_eq!(age_of("PG", Some("CA"), "US", "movie"), Some(10));
        assert_eq!(age_of("PG", Some("CA"), "US", "show"), Some(8));
        assert_eq!(age_of("TV-MA", Some("US"), "US", "episode"), Some(17));
        // The other's rating where the system has none of its own for it.
        assert_eq!(age_of("TV-MA", Some("US"), "US", "movie"), Some(17));
        assert_eq!(age_of("R", Some("US"), "US", "show"), Some(17));
    }

    #[test]
    fn without_a_country_the_servers_is_read() {
        assert_eq!(age_of("PG", None, "GB", "movie"), Some(8));
        assert_eq!(age_of("PG", None, "US", "movie"), Some(10));
        assert_eq!(age_of("PG", Some(" "), "GB", "movie"), Some(8));
    }

    #[test]
    fn a_country_not_in_the_table_goes_by_the_us_then_the_number() {
        assert_eq!(age_of("PG-13", Some("XK"), "US", "movie"), Some(13));
        assert_eq!(age_of("K-15", Some("XK"), "US", "movie"), Some(15));
        // A known country's rating it doesn't have: its number.
        assert_eq!(age_of("FSK ab 12", Some("DE"), "US", "movie"), Some(12));
        assert_eq!(age_of("Banned", Some("XK"), "US", "movie"), None);
    }

    #[test]
    fn a_bare_age_is_that_age_however_written() {
        // As a Plex owner types them, without a country: read as the
        // server's (Canada's has no bare numbers), so by their number.
        for (rating, age) in
            [("05", 5), ("06", 6), ("07", 7), ("08", 8), ("12", 12), ("13", 13), ("16", 16), ("17", 17)]
        {
            assert_eq!(age_of(rating, None, "CA", "movie"), Some(age), "{rating}");
            assert_eq!(age_of(rating, None, "CA", "show"), Some(age), "{rating}");
            assert_eq!(age_of(rating, Some("US"), "CA", "movie"), Some(age), "{rating}");
        }
        // Where the table has the number, its age is the same.
        assert_eq!(age_of("06", None, "DE", "movie"), Some(6));
        assert_eq!(age_of("16", None, "DE", "movie"), Some(16));
    }

    #[test]
    fn unrated_and_unreadable_ratings_have_no_age() {
        assert_eq!(age_of("NR", Some("US"), "US", "movie"), None);
        assert_eq!(age_of("Not Rated", Some("US"), "US", "movie"), None);
        assert_eq!(age_of("", Some("US"), "US", "movie"), None);
        assert_eq!(age_of("99", Some("XK"), "US", "movie"), None);
    }

    #[test]
    fn the_table_is_well_formed() {
        for (country, scope, rating, age) in TABLE {
            let row = format!("{country} {rating}");
            assert!(country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase()), "{row}");
            assert!(*age <= AGE_AT_MOST, "{row}");
            let normal = normal(rating);
            assert!(!normal.is_empty() && !UNRATED.contains(&normal.as_str()), "{row}: read as unrated");
            assert_eq!(rating.trim(), *rating, "{row}");
            // Each rating once per country: for movies and TV apart, or
            // for both.
            let same: Vec<Scope> = TABLE
                .iter()
                .filter(|(c, _, r, _)| c == country && super::normal(r) == normal)
                .map(|(_, s, _, _)| *s)
                .collect();
            let once = match scope {
                Both => same == [Both],
                Movies | Tv => same.iter().filter(|s| *s == scope).count() == 1 && !same.contains(&Both),
            };
            assert!(once, "{row} is in the table more than once");
        }
        // A limit can be picked in every country's system.
        for country in rating_countries() {
            assert!(!ratings_of(country).is_empty(), "{country} has no movie ratings");
        }
    }

    /// The ratings a limit can be picked as. A limit names one of these;
    /// one taken out or renamed holds those limits to works for all ages
    /// until they're chosen again, so this list changes only on purpose
    /// (adding is fine).
    #[test]
    fn no_rating_a_limit_can_name_goes() {
        #[rustfmt::skip]
        let offered: &[(&str, &[&str])] = &[
            ("AR", &["ATP", "+13", "+16", "+18", "C"]),
            ("AT", &["0", "6", "10", "12", "14", "16", "18"]),
            ("AU", &["G", "PG", "M", "MA15+", "R18+", "X18+"]),
            ("BE", &["AL", "KT", "EA", "6", "9", "12", "14", "16", "KNT", "ENA", "18"]),
            ("BR", &["L", "AL", "10", "12", "14", "16", "18"]),
            ("CA", &["G", "PG", "13+", "14A", "16+", "18A", "R", "A", "18+"]),
            ("CH", &["0", "6", "8", "10", "12", "14", "16", "18"]),
            ("DE", &["0", "FSK 0", "6", "FSK 6", "12", "FSK 12", "16", "FSK 16", "18", "FSK 18"]),
            ("DK", &["A", "7", "11", "15"]),
            ("ES", &["A", "APTA", "TP", "Ai", "7", "12", "16", "18", "X"]),
            ("FI", &["S", "T", "K-7", "K-12", "K-16", "K-18"]),
            ("FR", &["U", "TP", "10", "12", "16", "18"]),
            ("GB", &["U", "PG", "12A", "12", "15", "18", "R18"]),
            ("HK", &["I", "IIA", "IIB", "III"]),
            ("IE", &["G", "PG", "12A", "15A", "16", "18"]),
            ("IN", &["U", "U/A 7+", "UA", "U/A 13+", "U/A 16+", "A", "S"]),
            ("IT", &["T", "6+", "VM14", "14+", "VM18", "18+"]),
            ("JP", &["G", "PG12", "R15+", "R18+"]),
            ("KR", &["ALL", "12", "15", "18"]),
            ("MX", &["AA", "A", "B", "B-15", "C", "D"]),
            ("NL", &["AL", "6", "9", "12", "14", "16", "18"]),
            ("NO", &["A", "6", "9", "12", "15", "18"]),
            ("NZ", &["G", "PG", "R13", "RP13", "R15", "M", "R16", "RP16", "R18", "RP18", "R"]),
            ("PL", &["AL", "7", "12", "15", "16", "18"]),
            ("PT", &["M/3", "M/4", "M/6", "M/12", "M/14", "M/16", "M/18"]),
            ("RU", &["0+", "6+", "12+", "16+", "18+"]),
            ("SE", &["Btl", "7", "11", "15"]),
            ("US", &["G", "PG", "PG-13", "R", "NC-17"]),
            ("ZA", &["A", "7-9PG", "PG", "10-12PG", "13", "16", "18", "X18"]),
        ];
        for (country, ratings) in offered {
            let now: Vec<String> = ratings_of(country).into_iter().map(|o| o.rating).collect();
            for rating in *ratings {
                assert!(now.iter().any(|r| r == rating), "{country}'s {rating} went from the table");
            }
        }
        assert_eq!(rating_countries().len(), offered.len());
    }

    #[test]
    fn a_system_offers_its_movie_ratings_youngest_first() {
        let gb: Vec<String> = ratings_of("GB").into_iter().map(|o| o.rating).collect();
        assert_eq!(gb, ["U", "PG", "12A", "12", "15", "18", "R18"]);
        assert_eq!(limit_age("GB", "12a"), Some(12));
        assert_eq!(limit_age("GB", "PG-13"), None);
        assert_eq!(rating_for("US", 8), Some("G".into()));
        assert_eq!(rating_for("US", 13), Some("PG-13".into()));
        // Of several for one age, the one that names it, else the first.
        assert_eq!(rating_for("AU", 15), Some("MA15+".into()));
        assert_eq!(rating_for("NZ", 17), Some("R16".into()));
        assert_eq!(rating_for("GB", 20), Some("18".into()));
        assert_eq!(rating_for("MX", 18), Some("C".into()));
        assert!(names_age("FSK 16", 16) && names_age("12A", 12) && !names_age("R", 17) && !names_age("U", 0));
        assert!(ratings_of("XK").is_empty());
        assert_eq!(rating_countries().len(), 29);
    }

    /// The web client picks alike (`ratingWithin`, web/src/limits/data.ts).
    #[test]
    fn no_countrys_rating_said_for_an_age_is_past_it() {
        for country in rating_countries() {
            let ages: Vec<u8> = ratings_of(country).into_iter().map(|o| o.age).collect();
            for age in 0..=AGE_AT_MOST {
                let said = rating_for(country, age).and_then(|r| limit_age(country, &r));
                assert_eq!(said, ages.iter().copied().filter(|a| *a <= age).max(), "{country} at {age}");
            }
        }
        assert_eq!(rating_for("PT", 2), None, "its youngest is M/3");
    }

    #[test]
    fn a_systems_ratings_by_age_and_who_has_a_rating() {
        let us_tv: Vec<String> = ratings_by_age("US", "show").into_iter().map(|o| o.rating).collect();
        assert_eq!(us_tv, ["TV-Y", "TV-G", "TV-Y7", "TV-PG", "TV-14", "TV-MA"]);
        let de: Vec<String> = ratings_by_age("DE", "movie").into_iter().take(2).map(|o| o.rating).collect();
        assert_eq!(de, ["0", "FSK 0"], "another name for one is kept");
        assert!(ratings_by_age("XK", "movie").is_empty());
        assert_eq!(oldest_of("US"), Some(18));
        assert_eq!(oldest_of("KR"), Some(19));
        assert_eq!(oldest_of("XK"), None);
        assert_eq!(countries_with("12A"), ["GB", "IE"]);
        assert_eq!(countries_with("pg-13"), ["US"]);
        assert!(countries_with("CSM 5").is_empty());
        assert!(is_unrated("Not Rated") && is_unrated("N/A") && is_unrated(" ") && !is_unrated("PG"));
        assert!(same_rating("PG-13", "pg13") && !same_rating("PG", "PG-13"));
    }
}
