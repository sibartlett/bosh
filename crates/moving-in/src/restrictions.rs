//! A Home user's Plex filters as an age limit and label rules
//! (moving-in.md#people-and-limits), as Pley's import reads them.
//!
//! Plex writes a filter per kind of library (`filterMovies`,
//! `filterTelevision`, `filterMusic`), URL-encoded: parts joined by `&`
//! (all must hold), each a choice of terms joined by `|` (one must), such as
//!
//! ```text
//! contentRating=G%2CPG%2CPG-13&label!=Scary
//! ```
//!
//! ratings allowed (`contentRating=`) or denied (`contentRating!=`), and
//! labels shown alone (`label=`) or never (`label!=`). Here one age limit
//! holds for every library, so the lowest of the filters' ages wins. An
//! age limit can't have gaps: where Plex's ratings leave one, the age
//! stops below it, which hides some titles Plex showed, and it's said.

use std::collections::BTreeMap;

use catalog::ratings::{self, AGE_AT_MOST};

use crate::plex::{self, UserFilters};

/// What a person's filters become here.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Read {
    /// The age of the oldest rating allowed; `None` for no age limit.
    pub age: Option<u8>,
    /// Labels shown alone (`label=`).
    pub shown: Vec<String>,
    /// Labels never shown (`label!=`).
    pub hidden: Vec<String>,
    /// What can't be kept exactly, as the plan's codes, each once.
    pub not_kept: Vec<&'static str>,
}

/// One kind of library's filter, read.
#[derive(Debug, Default)]
struct Rule {
    /// Ratings allowed: `None` when the filter doesn't list them.
    ratings: Option<Vec<String>>,
    /// Ratings not allowed: every other one is.
    denied: Vec<String>,
    shown: Vec<String>,
    hidden: Vec<String>,
    /// Whether a part names a field other than ratings and labels.
    other: bool,
}

impl Rule {
    fn limits_ratings(&self) -> bool {
        self.ratings.is_some() || !self.denied.is_empty()
    }
}

/// The limits of a user with these filters; `region` is the server's
/// country, for ratings that don't say theirs.
pub(crate) fn read(filters: &UserFilters, region: &str) -> Read {
    let rules =
        [(rule(&filters.movies), "movie"), (rule(&filters.television), "show"), (rule(&filters.music), "movie")];
    let mut out = Read::default();
    let all: Vec<&str> =
        rules.iter().flat_map(|(r, _)| r.ratings.iter().flatten().chain(&r.denied)).map(String::as_str).collect();
    let system = system_of(&all, region);
    let by_age = system.as_deref() == Some("age");
    let country = system.as_deref().filter(|s| *s != "age").unwrap_or(region);
    out.age = rules
        .iter()
        .filter_map(|(rule, kind)| {
            let allowed = rule.ratings.as_ref().map(|list| {
                let known: Vec<u8> = list.iter().filter_map(|r| age_on_list(r, country, kind)).collect();
                if !list.is_empty() && known.is_empty() {
                    // Plex showed titles rated as listed; here none of
                    // those ratings reads as an age.
                    note(&mut out.not_kept, "content_rating_filter");
                }
                // An empty list allows nothing rated: the youngest age.
                let oldest = known.into_iter().max().unwrap_or(0);
                below_gap(list, country, by_age, kind, &mut out.not_kept).map_or(oldest, |gap| gap.min(oldest))
            });
            let below = below_denied(rule, country, by_age, kind, &mut out.not_kept);
            match (allowed, below) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        })
        .min();
    for (rule, _) in &rules {
        out.shown.extend(rule.shown.iter().cloned());
        out.hidden.extend(rule.hidden.iter().cloned());
        if rule.other {
            note(&mut out.not_kept, "other_filter");
        }
    }
    for list in [&mut out.shown, &mut out.hidden] {
        list.sort();
        list.dedup();
        list.truncate(catalog::LABELS_AT_MOST);
    }
    // Labels shown alone are kept as "only these labels", which shows a
    // labeled title whatever its rating and no other: a rating beside
    // them can't be kept exactly.
    if !out.shown.is_empty() && rules.iter().any(|(r, _)| r.limits_ratings()) {
        note(&mut out.not_kept, "content_rating_filter");
    }
    out
}

fn note(not_kept: &mut Vec<&'static str>, code: &'static str) {
    if !not_kept.contains(&code) {
        not_kept.push(code);
    }
}

/// A filter as Plex writes it, read.
fn rule(filter: &str) -> Rule {
    let mut out = Rule::default();
    for part in filter.split('&').filter(|p| !p.trim().is_empty()) {
        let mut ratings: Option<Vec<String>> = None;
        let (mut shown, mut hidden, mut denied, mut other) = (Vec::new(), Vec::new(), Vec::new(), false);
        for term in part.split('|') {
            let (field, negated, values) = match term.split_once("!=") {
                Some((field, values)) => (decode(field), true, values),
                None => match term.split_once('=') {
                    Some((field, values)) => {
                        let field = decode(field);
                        // `label%21=`: the `!` written encoded.
                        match field.strip_suffix('!') {
                            Some(field) => (field.to_owned(), true, values),
                            None => (field, false, values),
                        }
                    }
                    None => (decode(term), false, ""),
                },
            };
            let values: Vec<String> =
                decode(values).split(',').map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).collect();
            match (field.trim(), negated) {
                ("contentRating", false) => ratings.get_or_insert_default().extend(values),
                ("contentRating", true) => denied.extend(values),
                ("label", false) => shown.extend(values.iter().map(|v| plex::trimmed(v))),
                ("label", true) => hidden.extend(values.iter().map(|v| plex::trimmed(v))),
                _ => other = true,
            }
        }
        // Only fields there's no match for here (`genre=Kids`): every
        // title had to pass one, so the strictest age, never none. One
        // beside a rating or a label only let more through on Plex.
        let alone = other && ratings.is_none() && denied.is_empty() && shown.is_empty() && hidden.is_empty();
        out.other |= other;
        out.shown.extend(shown);
        out.hidden.extend(hidden);
        out.denied.extend(denied);
        let ratings = if alone { Some(Vec::new()) } else { ratings };
        if let Some(list) = ratings {
            out.ratings = Some(match out.ratings.take() {
                // Two lists that must both hold: the ratings on both.
                Some(before) => before.into_iter().filter(|r| list.iter().any(|l| l == r)).collect(),
                None => list,
            });
        }
    }
    out
}

/// The age a filter's denied ratings limit it to: the oldest one under the
/// youngest denied, which hides them all. Plex shows every rating it
/// doesn't deny, so when some it allows are older than that (it denies
/// PG-13 alone), they're hidden too and it's said: an age limit can't have
/// gaps. A denied rating not known here could be any age, so it limits to
/// the youngest, and is said; denying unrated titles is what any age limit
/// does, so it limits to the oldest.
fn below_denied(rule: &Rule, country: &str, by_age: bool, kind: &str, not_kept: &mut Vec<&'static str>) -> Option<u8> {
    if rule.denied.is_empty() {
        return None;
    }
    let (mut ages, mut unknown) = (Vec::new(), false);
    for rating in rule.denied.iter().filter(|r| !ratings::is_unrated(without_country(r))) {
        match age_on_list(rating, country, kind) {
            Some(age) => ages.push(age),
            None => unknown = true,
        }
    }
    if unknown {
        note(not_kept, "rating_unknown");
        return Some(0);
    }
    let Some(youngest) = ages.into_iter().min() else {
        // Of every kind: one limit is for movies and TV alike.
        let oldest = if by_age { None } else { ratings::oldest_of(country) };
        return Some(oldest.unwrap_or(18));
    };
    let rows = if by_age { Vec::new() } else { ratings::ratings_by_age(country, kind) };
    if rows.is_empty() {
        return Some(youngest.saturating_sub(1));
    }
    let on = |list: &[String], r: &ratings::RatingOption| {
        list.iter().any(|d| ratings::same_rating(without_country(d), &r.rating))
    };
    let denied = |r: &ratings::RatingOption| on(&rule.denied, r);
    let denied_ages: Vec<u8> = rows.iter().filter(|r| denied(r)).map(|r| r.age).collect();
    // A rating Plex shows over the limit, unless another of its age is
    // denied (DE's "FSK 16" beside "16": another name for the same), or
    // the filter's own list leaves it out.
    let listed = |r: &ratings::RatingOption| rule.ratings.as_deref().is_none_or(|list| on(list, r));
    if rows.iter().any(|r| r.age >= youngest && !denied(r) && !denied_ages.contains(&r.age) && listed(r)) {
        note(not_kept, "rating_gap");
    }
    Some(rows.iter().map(|r| r.age).filter(|age| *age < youngest).max().unwrap_or(0))
}

/// The age a filter's allowed ratings limit it to when they leave a gap:
/// Plex hides a rating between two it allows (G and R, not PG), and an age
/// limit can't have gaps, so it stops at the oldest allowed under the gap,
/// and it's said. `None` without a gap. Ratings younger than every one
/// allowed are left alone: no age limit hides them.
fn below_gap(list: &[String], country: &str, by_age: bool, kind: &str, not_kept: &mut Vec<&'static str>) -> Option<u8> {
    if by_age {
        return None;
    }
    let rows = ratings::ratings_by_age(country, kind);
    let allowed = |r: &ratings::RatingOption| list.iter().any(|a| ratings::same_rating(without_country(a), &r.rating));
    let ages: Vec<u8> = rows.iter().filter(|r| allowed(r)).map(|r| r.age).collect();
    let (youngest, oldest) = (*ages.iter().min()?, *ages.iter().max()?);
    // Another of an allowed one's age isn't a gap ("FSK 12" beside "12").
    let gap = rows
        .iter()
        .filter(|r| r.age > youngest && r.age < oldest && !allowed(r) && !ages.contains(&r.age))
        .map(|r| r.age)
        .min()?;
    note(not_kept, "rating_gap");
    Some(ages.into_iter().filter(|age| *age < gap).max().unwrap_or(0))
}

/// The country a rating on Plex's list is written with (`gb/12A`,
/// `UK: 15`), as a code, and the rating after it.
fn with_country(rating: &str) -> Option<(String, &str)> {
    let (before, after) = rating.trim().split_once(['/', ':'])?;
    let before = before.trim();
    if !(2..=3).contains(&before.len()) || !before.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let country = match before.to_ascii_uppercase().as_str() {
        "UK" => "GB".to_owned(),
        "USA" => "US".to_owned(),
        other => other.to_owned(),
    };
    Some((country, after.trim()))
}

/// `gb/12A` → `12A`: a rating without the country Plex wrote before it.
fn without_country(rating: &str) -> &str {
    with_country(rating).map_or(rating.trim(), |(_, after)| after)
}

/// The age of a rating on Plex's list. One written with its country is
/// read by that country's ratings only, never another's (Plex's presets
/// have Korea's `kr/A`, for all ages, which India's would read as adults
/// only): one not read only makes the limit stricter. In a country with no
/// ratings here, only a plain age is read (`xk/16`). A plain number ("12",
/// "CSM 5") is an age.
fn age_on_list(rating: &str, country: &str, kind: &str) -> Option<u8> {
    if let Some((written, after)) = with_country(rating) {
        return if ratings::has_country(&written) {
            ratings::age_of(after, Some(&written), &written, kind)
        } else {
            after.trim_end_matches('+').trim().parse::<u8>().ok().filter(|a| *a <= AGE_AT_MOST)
        };
    }
    ratings::age_of(rating, Some(country), country, kind)
}

/// The rating system most of `ratings` are in: "age" for plain numbers
/// (Common Sense-style ages), else the country with most of them,
/// `region`'s when it's as good as any. `None` when there are none.
fn system_of(list: &[&str], region: &str) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let mut votes: BTreeMap<String, usize> = BTreeMap::new();
    let mut ages = 0;
    for rating in list {
        let rating = rating.trim();
        if let Some((country, _)) = with_country(rating)
            && ratings::has_country(&country)
        {
            *votes.entry(country).or_default() += 1;
            continue;
        }
        // A bare number is an age, and a rating of the countries that have
        // it (the UK's 15); "CSM 5" only an age.
        let digits = rating.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == ' ');
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            ages += 1;
        }
        for country in ratings::countries_with(rating) {
            *votes.entry(country.to_owned()).or_default() += 1;
        }
    }
    let best = votes.values().copied().max().unwrap_or(0);
    if ages >= best {
        return (ages > 0).then(|| "age".to_owned());
    }
    let region = region.to_ascii_uppercase();
    if votes.get(&region) == Some(&best) {
        return Some(region);
    }
    votes.into_iter().find(|(_, n)| *n == best).map(|(c, _)| c)
}

fn decode(text: &str) -> String {
    url::form_urlencoded::parse(format!("v={text}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_as(movies: &str, television: &str, music: &str, region: &str) -> Read {
        let filters = UserFilters {
            movies: movies.into(),
            television: television.into(),
            music: music.into(),
            ..UserFilters::default()
        };
        read(&filters, region)
    }

    #[test]
    fn allowed_ratings_give_the_oldest_ones_age() {
        let r = read_as("contentRating=G%2CPG%2CTV-PG", "contentRating=G%2CPG%2CTV-PG", "", "US");
        assert_eq!(r.age, Some(10));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        // Younger ones left out aren't a gap: no age limit hides them.
        let r = read_as("contentRating=PG,PG-13", "contentRating=TV-14", "", "US");
        assert_eq!(r.age, Some(13));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn allowed_ratings_with_a_gap_stop_below_it_and_say_so() {
        // G and R, not PG or PG-13: R is hidden too, which Plex showed.
        let r = read_as("contentRating=G,R", "", "", "US");
        assert_eq!(r.age, Some(0));
        assert_eq!(r.not_kept, ["rating_gap"]);
        // Another name for a rating of an allowed one's age isn't a gap.
        let r = read_as("contentRating=de%2F0,de%2F6,de%2FFSK%2012", "", "", "US");
        assert_eq!(r.age, Some(12));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn denied_ratings_limit_below_the_youngest() {
        // Plex's "disallow": R and NC-17 out, so up to PG-13.
        let r = read_as("contentRating!=R,NC-17", "contentRating!=TV-MA", "", "US");
        assert_eq!(r.age, Some(13));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn denied_ratings_with_a_gap_are_kept_strictly_and_said() {
        // PG-13 alone denied: R is hidden too, which Plex showed.
        let r = read_as("contentRating!=PG-13", "", "", "US");
        assert_eq!(r.age, Some(10));
        assert_eq!(r.not_kept, ["rating_gap"]);
    }

    #[test]
    fn denied_and_allowed_ratings_together_take_the_lower() {
        let r = read_as("contentRating=G,PG,PG-13,R&contentRating!=R", "", "", "US");
        assert_eq!(r.age, Some(13));
        assert!(r.not_kept.is_empty(), "NC-17 isn't on the list, so no gap: {:?}", r.not_kept);
        // Two lists that must both hold: the ratings on both.
        let r = read_as("contentRating=G,PG,PG-13&contentRating=G,PG", "", "", "US");
        assert_eq!(r.age, Some(10));
    }

    #[test]
    fn denied_ages_and_unknown_ratings() {
        let r = read_as("contentRating!=16,18", "", "", "GB");
        assert_eq!(r.age, Some(15));
        // A rating not known here could be any age: the youngest.
        let r = read_as("contentRating!=Nonsense", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(0), ["rating_unknown"].as_slice()));
        let r = read_as("contentRating!=R,Nonsense", "", "", "US");
        assert_eq!(r.age, Some(0));
    }

    #[test]
    fn denying_unrated_titles_is_any_age_limit() {
        let r = read_as("contentRating!=NR", "contentRating!=Not%20Rated", "", "US");
        assert_eq!(r.age, Some(18));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        let r = read_as("contentRating!=NR,R,NC-17", "", "", "US");
        assert_eq!(r.age, Some(13));
    }

    #[test]
    fn plain_numbers_are_ages() {
        let r = read_as("contentRating=03,04,05,06,07,08", "contentRating=CSM 5,CSM 7", "", "GB");
        assert_eq!(r.age, Some(7));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        // Ages have no gaps: 5 and 12, not 6 to 11, is up to 12.
        let r = read_as("contentRating=CSM%205,CSM%2012", "", "", "US");
        assert_eq!(r.age, Some(12));
    }

    #[test]
    fn the_system_is_the_country_most_ratings_are_in() {
        let r = read_as("contentRating=gb%2FU,gb%2FPG,gb%2F12A", "", "", "US");
        assert_eq!(r.age, Some(12));
        // Bare names: GB's PG is 8, the US's 10.
        let r = read_as("contentRating=U,PG", "", "", "US");
        assert_eq!(r.age, Some(8), "U is only the UK's and India's");
        let r = read_as("contentRating=G,PG,PG-13", "", "", "GB");
        assert_eq!(r.age, Some(13), "the US's, though the server's in the UK");
        let r = read_as("contentRating=PG", "", "", "GB");
        assert_eq!(r.age, Some(8), "as good as any: the server's");
        // A country with no ratings here reads plain ages; a name, never
        // by another country's ratings.
        assert_eq!(read_as("contentRating!=xk%2F16,xk%2F18", "", "", "XK").age, Some(15));
        assert_eq!(read_as("contentRating=kr%2FA", "", "", "US").age, Some(0));
        assert_eq!(age_on_list("UK: 15", "US", "movie"), Some(15));
        assert_eq!(age_on_list("kr/A", "US", "movie"), None);
    }

    #[test]
    fn an_empty_list_allows_nothing_rated() {
        let r = read_as("contentRating=", "", "", "US");
        assert_eq!(r.age, Some(0));
        // Only ratings that don't read as ages: the youngest, and said.
        let r = read_as("contentRating=Nonsense", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(0), ["content_rating_filter"].as_slice()));
    }

    #[test]
    fn movies_and_tv_take_the_lower() {
        let r = read_as("contentRating=G,PG,PG-13", "contentRating=TV-Y,TV-G,TV-Y7", "", "US");
        assert_eq!(r.age, Some(7));
        let r = read_as("contentRating!=R,NC-17", "", "", "US");
        assert_eq!(r.age, Some(13), "no TV filter: no TV limit");
    }

    #[test]
    fn labels_shown_and_hidden() {
        // Only titles labeled Kids: kept as "only these labels".
        let r = read_as("label=Kids&label!=Scary%2CGory", "label!=Scary", "", "US");
        assert_eq!((r.age, r.shown.as_slice()), (None, ["Kids".to_owned()].as_slice()));
        assert_eq!(r.hidden, ["Gory", "Scary"]);
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        // Beside a rating, which "only these labels" doesn't hold to.
        let r = read_as("contentRating=G|label=Kids", "", "", "US");
        assert_eq!((r.age, r.shown.as_slice()), (Some(0), ["Kids".to_owned()].as_slice()));
        assert_eq!(r.not_kept, ["content_rating_filter"]);
        let r = read_as("label%21=Loud", "", "", "US");
        assert_eq!(r.hidden, ["Loud"]);
    }

    #[test]
    fn what_cant_be_kept_is_said() {
        // A field there's no match for, alone, could hide anything.
        let r = read_as("genre!=Horror", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(0), ["other_filter"].as_slice()));
        // Beside a rating, it only let more through: the rating's limit.
        let r = read_as("contentRating=PG|genre=Kids", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(10), ["other_filter"].as_slice()));
    }

    #[test]
    fn no_filters_no_limits() {
        assert_eq!(read_as("", "", "", "US"), Read::default());
    }

    #[test]
    fn plex_presets_become_ages() {
        // The filters Plex writes for its Little kid, Older kid and Teen
        // presets: every country's ratings up to an age, and plain ages.
        const LITTLE: &str = "G%2CTV-G%2CTV-Y%2Cgb%2FUc%2Cgb%2FU%2CUK%3A+Uc%2CUK%3A+U%2Cde%2F0%2CFSK+0%2CAb+0+Jahren%2C\
            au%2FG%2Cca%2FG%2Cfr%2FTous+publics%2Cfr%2FU%2Cbr%2FL%2Cbr%2FLivre%2Cch%2F0%2Cnl%2FAL%2C\
            es%2FAPTA%2Cdk%2FA%2Ckr%2FA%2Cse%2FBtl%2CCSM+3%2CCSM+4%2CCSM+5%2C0%2C0%2B%2C2%2C3%2C4%2C5%2C\
            US%2FG%2CUS%2FTV-G%2CUS%2FTV-Y";
        const OLDER: &str = "%2CPG%2CTV-PG%2CTV-Y7%2CGP%2Cgb%2FPG%2CUK%3A+PG%2Cde%2F6%2CFSK+6%2CAb+6+Jahren%2Cau%2FPG%2C\
            ca%2FPG%2Cfr%2F10%2Cbr%2F10%2Cch%2F6%2Cch%2F7%2Cch%2F8%2Cch%2F10+%2Cnl%2F6%2Cnl%2F9%2C\
            es%2F7%2Cdk%2F7%2Cdk%2F11%2Cse%2F7%2Cse%2F11%2CCSM+6%2CCSM+7%2CCSM+8%2CCSM+9%2CCSM+10%2C\
            CSM+11%2C6%2C7%2C8%2C9%2C10%2C11%2CUS%2FPG%2CUS%2FTV-PG%2CUS%2FTV-Y7";
        const TEEN: &str = "%2CPG-13%2CTV-14%2Cgb%2F12A%2Cgb%2F12%2CUK%3A+12a%2CUK%3A+12%2Cde%2F12%2CFSK+12%2C\
            Ab+12+Jahren%2Cca%2F14A%2Cca%2F13%2B%2Cca%2F14%2Cca%2F14%2B%2Cfr%2F12+%2Cbr%2F12%2C\
            br%2F14%2Cnl%2F12%2Ces%2F12%2Ckr%2F12%2CCSM+12%2CCSM+13%2CCSM+14%2C12%2C12%2B%2C12A%2C13%2C\
            14%2C14A%2CUS%2FPG-13%2CUS%2FTV-14";
        let presets = [
            (format!("contentRating={LITTLE}"), 5),
            (format!("contentRating={LITTLE}{OLDER}"), 11),
            (format!("contentRating={LITTLE}{OLDER}{TEEN}"), 14),
        ];
        for region in ["US", "GB"] {
            for (filter, age) in &presets {
                let r = read_as(filter, filter, "", region);
                assert_eq!(r.age, Some(*age), "{region} {age}");
                assert!(r.not_kept.is_empty(), "{region} {age}: {r:?}");
            }
        }
    }
}
