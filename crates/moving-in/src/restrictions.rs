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
//! labels shown (`label=`) or never (`label!=`). A label shown in a part of
//! its own shows only labeled titles; one beside a rating in the same part
//! (`contentRating=G|label=Kids`) shows labeled titles as well as those the
//! ratings allow. Here one age limit
//! holds for every library, so the lowest of the filters' ages wins. An
//! age limit can't have gaps: where Plex's ratings leave one, the age
//! stops below it, which hides some titles Plex showed, and it's said.

use std::collections::BTreeMap;

use catalog::ratings::{self, AGE_AT_MOST};
use limits::ShowMode;

use crate::plex::{self, UserFilters};

/// What a person's filters become here.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Read {
    /// The age of the oldest rating allowed; `None` for no age limit.
    pub age: Option<u8>,
    /// With the age, whether unrated titles show: Plex showed them where
    /// every filter with ratings let them through, denying ratings but
    /// not unrated ones.
    pub unrated: bool,
    /// Labels shown (`label=`).
    pub shown: Vec<String>,
    /// How they show: as well as what the age allows, where every filter
    /// shows them beside its ratings, else instead of the rest.
    pub show: ShowMode,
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
    /// Whether Plex's filter names ratings itself, not only a field with
    /// no match here, which limits it to the youngest age.
    rated: bool,
    /// Labels shown in parts of their own: only labeled titles.
    shown: Vec<String>,
    /// Labels shown beside a rating in the same part: labeled titles as
    /// well as those its ratings allow.
    beside: Vec<String>,
    /// How many parts show labels beside a rating.
    beside_parts: usize,
    /// Whether a part names ratings and no label shown, which limits
    /// labeled titles too.
    rated_apart: bool,
    hidden: Vec<String>,
    /// Whether a part names a field other than ratings and labels.
    other: bool,
}

impl Rule {
    fn limits_ratings(&self) -> bool {
        self.ratings.is_some() || !self.denied.is_empty()
    }

    /// Whether Plex showed unrated titles through this filter's ratings:
    /// only where it denies ratings, and not unrated ones. A list naming
    /// `NR` shows titles rated so, never those with no rating, while
    /// unrated works here are both.
    fn lets_unrated(&self) -> bool {
        self.ratings.is_none() && !self.denied.iter().any(|r| ratings::is_unrated(without_country(r)))
    }

    fn shows_labels(&self) -> bool {
        !self.shown.is_empty() || !self.beside.is_empty()
    }

    /// How this filter's labels show, and whether that's exact; `None`
    /// with none shown.
    fn show(&self) -> Option<(ShowMode, bool)> {
        match (self.shown.is_empty(), self.beside.is_empty()) {
            (true, true) => None,
            // Only labeled titles, whatever their rating: a rating that
            // must hold too (`label=Kids&contentRating=G`) isn't kept.
            (false, true) => Some((ShowMode::Instead, !self.rated)),
            // A rating or a label: exact, unless another part's ratings
            // held labeled titles back too, or two parts each had a label.
            (true, false) => Some((ShowMode::AsWell, !self.rated_apart && self.beside_parts == 1)),
            // A label that must hold, and another beside a rating: only
            // labeled titles, the stricter.
            (false, false) => Some((ShowMode::Instead, false)),
        }
    }
}

/// The limits of a user with these filters; `region` is the server's
/// country, for ratings that don't say theirs.
pub(crate) fn read(filters: &UserFilters, region: &str) -> Read {
    // Music's ratings hold for nothing here, and a label shown
    // would hold for movies and TV: only its labels never shown are kept.
    let rules = [(rule(&filters.movies), "movie"), (rule(&filters.television), "show")];
    let music = rule(&filters.music);
    let mut out = Read::default();
    out.hidden.extend(music.hidden.iter().cloned());
    // Each would hide movies and shows Plex showed, unless their own
    // filters hide it too.
    let hidden_elsewhere =
        |label: &String| rules.iter().all(|(r, _)| r.hidden.iter().any(|h| h.eq_ignore_ascii_case(label)));
    if music.limits_ratings() || music.shows_labels() || music.other || !music.hidden.iter().all(hidden_elsewhere) {
        note(&mut out.not_kept, "other_filter");
    }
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
                if list.iter().any(|r| ratings::is_unrated(without_country(r))) {
                    // Plex showed titles rated "NR"; here they stay hidden
                    // with every other unrated one.
                    note(&mut out.not_kept, "unrated_hidden");
                }
                if list.iter().any(|r| !ratings::is_unrated(without_country(r))) && known.is_empty() {
                    // Plex showed titles rated as listed; here none of
                    // those ratings reads as an age.
                    note(&mut out.not_kept, "content_rating_filter");
                }
                // An empty list allows nothing rated: the youngest age.
                let oldest = known.iter().copied().max().unwrap_or(0);
                below_gap(list, &known, country, by_age, kind, &mut out.not_kept).unwrap_or(oldest)
            });
            let below = below_denied(rule, country, by_age, kind, &mut out.not_kept);
            match (allowed, below) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        })
        .min();
    let limiting: Vec<&Rule> = rules.iter().map(|(r, _)| r).filter(|r| r.limits_ratings()).collect();
    out.unrated = !limiting.is_empty() && limiting.iter().all(|r| r.lets_unrated())
        // A denied rating Bosh can't read is a title with no age here, which
        // `unrated` would show: Plex hid it, so unrated titles stay hidden.
        && !out.not_kept.contains(&"rating_unknown");
    for (rule, _) in &rules {
        out.shown.extend(rule.shown.iter().chain(&rule.beside).cloned());
        out.hidden.extend(rule.hidden.iter().cloned());
        if rule.other {
            note(&mut out.not_kept, "other_filter");
        }
    }
    // Labels match without ASCII case, as the catalog's do: the first
    // spelling of each.
    for list in [&mut out.shown, &mut out.hidden] {
        list.sort_by_key(|l| l.to_ascii_lowercase());
        list.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    }
    // Labels no work or limits here can have. A label never shown, left
    // out, would show its titles; one shown alone, left out, only shows
    // less.
    let requested = (out.hidden.len(), out.shown.len());
    for list in [&mut out.shown, &mut out.hidden] {
        list.retain(|label| catalog::clean_labels(std::slice::from_ref(label)).is_ok());
    }
    out.hidden.truncate(catalog::LABELS_AT_MOST);
    if (out.hidden.len(), out.shown.len()) != requested {
        note(&mut out.not_kept, "other_filter");
    }
    // Movies' and TV's filters make one rule here. Where they disagree,
    // the reading that shows less: instead of the rest, said. As well as
    // the rest shows labeled titles past the age in every library, so a
    // filter limiting ratings without the same labels beside them is said.
    let shows: Vec<(ShowMode, bool)> = rules.iter().filter_map(|(r, _)| r.show()).collect();
    out.show =
        if shows.iter().any(|(mode, _)| *mode == ShowMode::Instead) { ShowMode::Instead } else { ShowMode::AsWell };
    let same_labels = |r: &Rule| {
        let mut own: Vec<String> = r.beside.iter().map(|l| l.to_ascii_lowercase()).collect();
        own.sort();
        own.dedup();
        own == out.shown.iter().map(|l| l.to_ascii_lowercase()).collect::<Vec<_>>()
    };
    // Instead of the rest shows a labeled title whatever its rating: a
    // rating in either filter isn't kept exactly.
    let exact = shows.iter().all(|(mode, exact)| *exact && *mode == out.show)
        && match out.show {
            ShowMode::Instead => !rules.iter().any(|(r, _)| r.rated),
            ShowMode::AsWell => rules.iter().all(|(r, _)| !r.limits_ratings() || same_labels(r)),
        };
    if !shows.is_empty() && !exact {
        note(&mut out.not_kept, "content_rating_filter");
    }
    // Plex showed them only titles with labels, none of which can be kept:
    // without any, every title would show.
    if out.show == ShowMode::Instead && out.shown.is_empty() && !shows.is_empty() {
        out.age = Some(0);
        out.unrated = false;
    }
    out.shown.truncate(catalog::LABELS_AT_MOST);
    out
}

fn note(not_kept: &mut Vec<&'static str>, code: &'static str) {
    if !not_kept.contains(&code) {
        not_kept.push(code);
    }
}

/// Whether two ratings on Plex's lists are the same: written with the
/// same country, or neither with one.
fn same_listed(a: &str, b: &str) -> bool {
    let country = |r: &str| with_country(r).map(|(c, _)| c);
    // A bare one may be any country's: the system's, read later.
    let countries = match (country(a), country(b)) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    };
    countries && ratings::same_rating(without_country(a), without_country(b))
}

/// Whether a rating on Plex's list is `country`'s `rating`: one written
/// with another country never is.
fn names(listed: &str, country: &str, rating: &str) -> bool {
    match with_country(listed) {
        Some((written, after)) => written.eq_ignore_ascii_case(country) && ratings::same_rating(after, rating),
        None => ratings::same_rating(listed, rating),
    }
}

/// A filter as Plex writes it, read.
fn rule(filter: &str) -> Rule {
    let mut out = Rule::default();
    for part in filter.split('&').filter(|p| !p.trim().is_empty()) {
        let mut allowed: Option<Vec<String>> = None;
        let mut denials: Vec<Vec<String>> = Vec::new();
        let (mut shown, mut hidden, mut other) = (Vec::new(), Vec::new(), false);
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
                ("contentRating", false) => allowed.get_or_insert_default().extend(values),
                ("contentRating", true) => denials.push(values),
                ("label", false) => shown.extend(values.iter().map(|v| plex::trimmed(v))),
                ("label", true) => hidden.extend(values.iter().map(|v| plex::trimmed(v))),
                _ => other = true,
            }
        }
        // One of a part's terms must hold, so a rating is out only where
        // every denial has it and no list allows it; a list beside a
        // denial adds nothing to what it lets through.
        let denied = denials.split_first().map(|(first, rest)| {
            let mut out = first.clone();
            out.retain(|r| rest.iter().all(|d| d.iter().any(|x| same_listed(x, r))));
            if let Some(list) = &allowed {
                out.retain(|r| !list.iter().any(|a| same_listed(a, r)));
            }
            out
        });
        let allowed = if denials.is_empty() { allowed } else { None };
        let rating = allowed.is_some() || !denials.is_empty();
        // Only fields there's no match for here (`genre=Kids`): every
        // title had to pass one, so the strictest age, never none. One
        // beside a rating or a label only let more through on Plex.
        let alone = other && allowed.is_none() && denials.is_empty() && shown.is_empty() && hidden.is_empty();
        out.rated |= allowed.is_some() || denied.as_ref().is_some_and(|d| !d.is_empty());
        out.other |= other;
        if rating && !shown.is_empty() {
            out.beside.extend(shown);
            out.beside_parts += 1;
        } else {
            out.rated_apart |= rating;
            out.shown.extend(shown);
        }
        out.hidden.extend(hidden);
        out.denied.extend(denied.unwrap_or_default());
        let allowed = if alone { Some(Vec::new()) } else { allowed };
        if let Some(list) = allowed {
            out.ratings = Some(match out.ratings.take() {
                // Two lists that must both hold: the ratings on both.
                Some(mut before) => {
                    before.retain(|r| list.iter().any(|l| same_listed(l, r)));
                    before
                }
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
/// the youngest, and is said; so is one for all ages, which no age limit
/// hides. Denying unrated titles is what any age limit does, so alone it
/// limits to the oldest.
fn below_denied(rule: &Rule, country: &str, by_age: bool, kind: &str, not_kept: &mut Vec<&'static str>) -> Option<u8> {
    if rule.denied.is_empty() {
        return None;
    }
    if rule.denied.iter().any(|r| ratings::is_unrated(without_country(r))) {
        // Plex hid titles rated "NR", never those with no rating, which
        // stay hidden here with them.
        note(not_kept, "unrated_hidden");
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
    if youngest == 0 {
        // Titles for all ages Plex hid show at any age limit.
        note(not_kept, "content_rating_filter");
        return Some(0);
    }
    let rows = if by_age { Vec::new() } else { ratings::ratings_by_age(country, kind) };
    if rows.is_empty() {
        return Some(youngest - 1);
    }
    let denied = |r: &ratings::RatingOption| rule.denied.iter().any(|d| names(d, country, &r.rating));
    let denied_ages: Vec<u8> = rows.iter().filter(|r| denied(r)).map(|r| r.age).collect();
    // A rating Plex shows over the limit, unless another of its age is
    // denied (DE's "FSK 16" beside "16": another name for the same), or
    // the filter's own list leaves it out.
    let listed = |r: &ratings::RatingOption| {
        rule.ratings.as_deref().is_none_or(|list| list.iter().any(|a| names(a, country, &r.rating)))
    };
    if rows.iter().any(|r| r.age >= youngest && !denied(r) && !denied_ages.contains(&r.age) && listed(r)) {
        note(not_kept, "rating_gap");
    }
    Some(rows.iter().map(|r| r.age).filter(|age| *age < youngest).max().unwrap_or(0))
}

/// The age a filter's allowed ratings limit it to when they leave a gap:
/// Plex hides a rating between two it allows (G and R, not PG), and an age
/// limit can't have gaps, so it stops at the oldest allowed under the gap,
/// and it's said. `known` is the ages of every rating on the list, the
/// other kind's and other countries' too: one skipped under the oldest of
/// them is a gap. `None` without a gap. Ratings younger than every one of
/// the kind allowed are left alone: no age limit hides them.
fn below_gap(
    list: &[String],
    known: &[u8],
    country: &str,
    by_age: bool,
    kind: &str,
    not_kept: &mut Vec<&'static str>,
) -> Option<u8> {
    if by_age {
        return None;
    }
    let rows = ratings::ratings_by_age(country, kind);
    let allowed = |r: &ratings::RatingOption| list.iter().any(|a| names(a, country, &r.rating));
    let ages: Vec<u8> = rows.iter().filter(|r| allowed(r)).map(|r| r.age).collect();
    let youngest = *ages.iter().min()?;
    let oldest = known.iter().copied().max()?;
    // Another of an allowed one's age isn't a gap ("FSK 12" beside "12").
    let gap = rows
        .iter()
        .filter(|r| r.age > youngest && r.age <= oldest && !allowed(r) && !ages.contains(&r.age))
        .map(|r| r.age)
        .min()?;
    note(not_kept, "rating_gap");
    Some(known.iter().copied().filter(|age| *age < gap).max().unwrap_or(0))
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
/// `region`'s or the US's when it's as good as any. `None` when there
/// are none.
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
    // A tie: the server's country, then the US's (Plex writes other
    // countries' ratings with their country), then the first.
    for country in [region.to_ascii_uppercase(), "US".to_owned()] {
        if votes.get(&country) == Some(&best) {
            return Some(country);
        }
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
    fn a_label_too_long_to_keep_never_shows_more() {
        let long = "x".repeat(catalog::LABEL_AT_MOST + 1);
        let r = read_as(&format!("label={long}"), &format!("label={long}"), "", "US");
        assert!(r.shown.is_empty(), "limits with it would be refused");
        assert_eq!((r.age, r.unrated), (Some(0), false), "Plex showed only titles with it");
        assert!(r.not_kept.contains(&"other_filter"), "{:?}", r.not_kept);
        let r = read_as(&format!("label={long},Kids"), &format!("label={long},Kids"), "", "US");
        assert_eq!((r.shown, r.age), (vec!["Kids".to_owned()], None));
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
        // Plex hid titles rated so; those with no rating showed.
        assert_eq!(r.not_kept, ["unrated_hidden"]);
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
        assert_eq!((r.age, r.shown.as_slice(), r.show), (None, ["Kids".to_owned()].as_slice(), ShowMode::Instead));
        assert_eq!(r.hidden, ["Gory", "Scary"]);
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        let r = read_as("label%21=Loud", "", "", "US");
        assert_eq!(r.hidden, ["Loud"]);
    }

    #[test]
    fn a_label_or_a_rating_shows_labeled_titles_as_well() {
        // G or PG, or labeled Kids: Kids titles past the age as well.
        let r = read_as("contentRating=G%2CPG|label=Kids", "", "", "US");
        assert_eq!((r.age, r.shown.as_slice(), r.show), (Some(10), ["Kids".to_owned()].as_slice(), ShowMode::AsWell));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        assert!(!r.unrated, "a list shows no unrated title but a labeled one");
        // Unrated titles showed where the rating side let them through.
        let r = read_as("contentRating!=R%2CNC-17|label=Kids", "", "", "US");
        assert_eq!((r.age, r.show, r.unrated), (Some(13), ShowMode::AsWell, true));
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn violets_filters_show_the_label_as_well() {
        // A Home user's filters from a real Plex: Plex's plain ages, a
        // label shown beside them, and one never shown.
        let r = read_as(
            "contentRating=03%2C04%2C05%2C06%2C07%2C08|label=Override%3A%20Kids&label!=Override%3A%20Adult",
            "contentRating=02%2C03%2C04%2C05%2C06%2C07%2C08|label=Override%3A%20Kids&label!=Override%3A%20Adult",
            "",
            "GB",
        );
        assert_eq!(r.age, Some(8));
        assert_eq!((r.shown.as_slice(), r.show), (["Override: Kids".to_owned()].as_slice(), ShowMode::AsWell));
        assert_eq!(r.hidden, ["Override: Adult"]);
        assert!(!r.unrated);
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn a_label_and_a_rating_both_holding_show_only_labeled_titles() {
        // Labeled Kids and rated G: only these labels, which doesn't hold
        // to the rating, said.
        let r = read_as("label=Kids&contentRating=G", "", "", "US");
        assert_eq!((r.age, r.shown.as_slice(), r.show), (Some(0), ["Kids".to_owned()].as_slice(), ShowMode::Instead));
        assert_eq!(r.not_kept, ["content_rating_filter"]);
        // A rating or a label, and a rating that holds labeled titles back too.
        let r = read_as("contentRating=G%2CPG|label=Kids&contentRating!=PG", "", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::AsWell, ["content_rating_filter"].as_slice()));
        // A label that must hold beside one that's a choice: the stricter.
        let r = read_as("contentRating=G|label=Kids&label=Family", "", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::Instead, ["content_rating_filter"].as_slice()));
    }

    #[test]
    fn movies_and_tv_disagreeing_on_labels_show_less() {
        // As well for movies, only labeled for TV: only labeled, said.
        let r = read_as("contentRating=G|label=Kids", "label=Kids", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::Instead, ["content_rating_filter"].as_slice()));
        // As well for movies; TV limited by ratings alone, where labeled
        // titles past them showed on Plex no more: said.
        let r = read_as("contentRating=G|label=Kids", "contentRating=TV-Y", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::AsWell, ["content_rating_filter"].as_slice()));
        // Different labels beside each: each shows past the other's age.
        let r = read_as("contentRating=G|label=Kids", "contentRating=TV-Y|label=Cartoons", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::AsWell, ["content_rating_filter"].as_slice()));
        // TV with no rating limit: the age holds for it anyway.
        let r = read_as("contentRating=G|label=Kids", "", "", "US");
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
        let r = read_as("contentRating=G|label=Kids", "contentRating=TV-Y|label=kids", "", "US");
        assert!(r.not_kept.is_empty(), "the same label, written apart: {:?}", r.not_kept);
        assert_eq!(r.shown, ["Kids"], "its first spelling");
        // Only ASCII case, as the catalog matches labels.
        let r = read_as("label!=%C3%84rger,Loud", "label!=%C3%A4rger,loud", "", "US");
        assert_eq!(r.hidden, ["Loud", "Ärger", "ärger"]);
        // Only labeled for movies; TV limited by ratings, which only these
        // labels doesn't hold to.
        let r = read_as("label=Kids", "contentRating=TV-Y", "", "US");
        assert_eq!((r.show, r.not_kept.as_slice()), (ShowMode::Instead, ["content_rating_filter"].as_slice()));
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
    fn unrated_titles_show_where_plex_let_them_through() {
        assert!(read_as("contentRating!=R,NC-17", "", "", "US").unrated, "denied, but not unrated ones");
        assert!(!read_as("contentRating!=NR,R", "", "", "US").unrated);
        let r = read_as("contentRating=G,NR", "", "", "US");
        assert!(!r.unrated, "a list naming NR shows titles rated so, not those with none");
        assert_eq!(r.not_kept, ["unrated_hidden"]);
        assert!(!read_as("contentRating=G,PG", "", "", "US").unrated);
        // Every filter with ratings has to.
        assert!(!read_as("contentRating!=R", "contentRating=TV-Y", "", "US").unrated);
        assert!(!read_as("genre!=Horror", "", "", "US").unrated);
        assert!(!read_as("contentRating!=R,NC-17,X", "", "", "US").unrated, "X has no age here, so it stays hidden");
    }

    #[test]
    fn musics_filter_keeps_only_labels_never_shown() {
        let r = read_as("", "", "label=Kids", "US");
        assert_eq!((r.age, r.shown.len(), r.not_kept.as_slice()), (None, 0, ["other_filter"].as_slice()));
        // Kept, and said: it hides movies and shows Plex showed.
        let r = read_as("", "", "label!=Explicit", "US");
        assert_eq!(
            (r.hidden.as_slice(), r.not_kept.as_slice()),
            (["Explicit".to_owned()].as_slice(), ["other_filter"].as_slice())
        );
        let r = read_as("label!=Explicit", "label!=Explicit", "label!=Explicit", "US");
        assert!(r.not_kept.is_empty(), "{:?}", r.not_kept);
    }

    #[test]
    fn a_rating_skipped_under_any_allowed_is_a_gap() {
        // The other kind's rating, or another country's, oldest on the list.
        let r = read_as("contentRating=G,PG,TV-14", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(10), ["rating_gap"].as_slice()));
        let r = read_as("", "contentRating=TV-Y,TV-G,TV-Y7,PG", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(7), ["rating_gap"].as_slice()));
        let r = read_as("contentRating=G,PG,gb%2F15", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(10), ["rating_gap"].as_slice()));
    }

    #[test]
    fn a_tie_goes_to_the_servers_country_then_the_uss() {
        // G and PG are as much Australia's as the US's.
        assert_eq!(read_as("contentRating=G,PG", "", "", "DE").age, Some(10));
        assert_eq!(read_as("contentRating=G,PG", "", "", "AU").age, Some(8));
    }

    #[test]
    fn denying_a_rating_for_all_ages_is_said() {
        let r = read_as("contentRating!=G,PG,PG-13,R,NC-17", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(0), ["content_rating_filter"].as_slice()));
        let r = read_as("", "contentRating!=TV-Y", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(0), ["content_rating_filter"].as_slice()));
    }

    #[test]
    fn one_of_a_parts_terms_must_hold() {
        // G, or anything but R: anything but R.
        let r = read_as("contentRating=G|contentRating!=R", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(13), ["rating_gap"].as_slice()));
        // Not R, or not NC-17: every title is one or the other.
        assert_eq!(read_as("contentRating!=R|contentRating!=NC-17", "", "", "US").age, None);
        // Lists that must both hold, written two ways.
        assert_eq!(read_as("contentRating=G,PG,PG-13&contentRating=g,pg,pg13", "", "", "US").age, Some(13));
        // Never another country's rating of the same name.
        assert_eq!(read_as("contentRating=gb%2F15,gb%2FU&contentRating=au%2F15,gb%2FU", "", "", "US").age, Some(0));
        let r = read_as("contentRating=G,gb%2FPG,PG-13", "", "", "US");
        assert_eq!((r.age, r.not_kept.as_slice()), (Some(8), ["rating_gap"].as_slice()), "the US's PG skipped");
    }

    #[test]
    fn a_hidden_label_must_fit_on_a_work() {
        let fits = "é".repeat(catalog::LABEL_AT_MOST);
        let r = read_as(&format!("label!={fits}x,Scary,{fits}"), "", "", "US");
        assert_eq!(r.hidden, ["Scary".to_owned(), fits]);
        assert_eq!(r.not_kept, ["other_filter"]);
    }

    #[test]
    fn labels_never_shown_past_the_most_kept_are_said() {
        let never: Vec<String> = (0..catalog::LABELS_AT_MOST + 2).map(|n| format!("L{n:02}")).collect();
        let r = read_as(&format!("label!={}", never.join(",")), "", "", "US");
        assert_eq!((r.hidden.len(), r.not_kept.as_slice()), (catalog::LABELS_AT_MOST, ["other_filter"].as_slice()));
        // A field with no match beside labels shown alone isn't a rating.
        let r = read_as("genre!=Horror&label=Kids", "", "", "US");
        assert_eq!(r.not_kept, ["other_filter"]);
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
