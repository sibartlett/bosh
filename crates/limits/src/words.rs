//! Limits in words, for "What … sees" (web.md, DESIGN.md's limits
//! editor): a summary of a profile's limits, and why a work is shown to it
//! or not ("Check a title"). The words are keys of the server's catalogs,
//! written in the request's language by the API.

use catalog::ratings::{AGE_AT_MOST, limit_age, names_age, rating_for};
use catalog::{AGE_EXEMPT, Access, FileChecked, Library, WorkChecked, seen_by_its_files};
use i18n::Text;
use uuid::Uuid;

use crate::{AgeLimit, Limits, Month, ShowMode};

/// What a line of the summary is about, for a client to place it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Libraries,
    Age,
    Unrated,
    Hidden,
    Shown,
    Playing,
}

/// A line of a summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    pub text: Text,
}

/// A reason a work is shown or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    /// It keeps the work from the profile, rather than letting it through.
    pub against: bool,
    pub text: Text,
}

/// Whether a profile sees a work, and why, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub sees: bool,
    pub reasons: Vec<Reason>,
}

fn listed(items: &[String]) -> String {
    items.join(", ")
}

fn line(kind: LineKind, text: Text) -> Line {
    Line { kind, text }
}

/// `limits`, a profile `name`'s, as lines: libraries, age, unrated works,
/// labels hidden and shown, and playing. `libraries` names the server's
/// libraries; one gone since isn't named. `country` is the server's, whose
/// rating an age limit set as an age is said as.
pub fn summary(limits: &Limits, libraries: &[Library], now: Month, name: &str, country: Option<&str>) -> Vec<Line> {
    let mut lines = Vec::new();
    lines.push(match &limits.libraries {
        None => line(LineKind::Libraries, Text::new("limits.sees.everyLibrary")),
        Some(ids) => {
            let names: Vec<String> = names_of(ids, libraries);
            if names.is_empty() {
                line(LineKind::Libraries, Text::new("limits.sees.noLibrary"))
            } else {
                line(LineKind::Libraries, Text::new("limits.sees.libraries").with("libraries", listed(&names)))
            }
        }
    });
    let age = limits.age_in(now);
    lines.push(line(LineKind::Age, age_words(limits.age.as_ref(), now, name, country)));
    if age.is_some() {
        let unrated = if limits.unrated {
            Text::new("limits.sees.unrated")
        } else if !limits.shown.is_empty() && limits.show == ShowMode::AsWell {
            Text::new("limits.sees.noUnratedUnlessLabelled")
        } else {
            Text::new("limits.sees.noUnrated")
        };
        lines.push(line(LineKind::Unrated, unrated));
    }
    if !limits.hidden.is_empty() {
        lines.push(line(LineKind::Hidden, Text::new("limits.sees.hidden").with("labels", listed(&limits.hidden))));
    }
    if !limits.shown.is_empty() {
        let shown = listed(&limits.shown);
        let text = match (limits.show, age) {
            (ShowMode::Instead, _) => Text::new("limits.sees.shownOnly").with("labels", shown),
            (ShowMode::AsWell, Some(_)) => Text::new("limits.sees.shownAsWell").with("labels", shown),
            (ShowMode::AsWell, None) => Text::new("limits.sees.shownIdle"),
        };
        lines.push(line(LineKind::Shown, text));
    }
    lines.push(line(LineKind::Playing, Text::new("limits.sees.streams").count(limits.streams.into())));
    if !limits.conversion {
        lines.push(line(LineKind::Playing, Text::new("limits.sees.noConversion")));
    }
    lines
}

fn names_of(ids: &[Uuid], libraries: &[Library]) -> Vec<String> {
    libraries.iter().filter(|l| ids.contains(&l.id)).map(|l| l.name.clone()).collect()
}

/// An age limit in one line, saying the age once (DESIGN.md's limits
/// editor). Set by a rating, it names the rating and its country, and the
/// age only where the rating's name doesn't carry it ("up to R in the US,
/// about age 17"). Set by an age or a birthday, it gives the age, and the
/// server's rating for it unless that rating's name carries the age ("age 9
/// and under (PG in the UK)"); a birthday adds when it goes up.
fn age_words(age: Option<&AgeLimit>, now: Month, name: &str, server: Option<&str>) -> Text {
    let Some(limit) = age else { return Text::new("limits.sees.anyRating") };
    let Some(years) = limit.age_in(now) else { return Text::new("limits.sees.anyRating") };
    if let AgeLimit::Rating { country, rating } = limit {
        let known = limit_age(country, rating);
        let country = country_words(country);
        return match known {
            // A rating the table no longer has: no age to say.
            None => Text::new("limits.sees.upToRating").with("rating", rating).with_words("country", country),
            Some(_) if names_age(rating, years) => {
                Text::new("limits.sees.upToRating").with("rating", rating).with_words("country", country)
            }
            Some(0) => Text::new("limits.sees.upToRatingAllAges").with("rating", rating).with_words("country", country),
            Some(_) => Text::new("limits.sees.upToRatingAbout")
                .with("rating", rating)
                .with_words("country", country)
                .with("age", years),
        };
    }
    let said = server.and_then(|c| rating_for(c, years).map(|r| (c, r))).filter(|(_, r)| !names_age(r, years));
    let text = match (years, said) {
        (0, None) => Text::new("limits.sees.allAges"),
        (0, Some((country, rating))) => {
            Text::new("limits.sees.allAgesAs").with("rating", rating).with_words("country", country_words(country))
        }
        (_, None) => Text::new("limits.sees.upToAge").with("age", years),
        (_, Some((country, rating))) => Text::new("limits.sees.upToAgeAs")
            .with("age", years)
            .with("rating", rating)
            .with_words("country", country_words(country)),
    };
    match limit.next_birthday(now) {
        Some((on, Some(next))) => {
            let next = Text::new("limits.sees.birthdayNext")
                .with("age", next)
                .with_words("date", first_of(on))
                .with("most", AGE_AT_MOST);
            Text::new("limits.sees.birthday").with_words("line", text).with("name", name).with_words("next", next)
        }
        // Its last year: the day it ends.
        Some((on, None)) => Text::new("limits.sees.birthdayEnds")
            .with_words("line", text)
            .with_words("date", first_of(on))
            .with("most", AGE_AT_MOST),
        None => text,
    }
}

/// The countries a rating comes from, as a line names them ("the UK").
const COUNTRIES: [(&str, &str); 29] = [
    ("AR", "limits.sees.in.AR"),
    ("AT", "limits.sees.in.AT"),
    ("AU", "limits.sees.in.AU"),
    ("BE", "limits.sees.in.BE"),
    ("BR", "limits.sees.in.BR"),
    ("CA", "limits.sees.in.CA"),
    ("CH", "limits.sees.in.CH"),
    ("DE", "limits.sees.in.DE"),
    ("DK", "limits.sees.in.DK"),
    ("ES", "limits.sees.in.ES"),
    ("FI", "limits.sees.in.FI"),
    ("FR", "limits.sees.in.FR"),
    ("GB", "limits.sees.in.GB"),
    ("HK", "limits.sees.in.HK"),
    ("IE", "limits.sees.in.IE"),
    ("IN", "limits.sees.in.IN"),
    ("IT", "limits.sees.in.IT"),
    ("JP", "limits.sees.in.JP"),
    ("KR", "limits.sees.in.KR"),
    ("MX", "limits.sees.in.MX"),
    ("NL", "limits.sees.in.NL"),
    ("NO", "limits.sees.in.NO"),
    ("NZ", "limits.sees.in.NZ"),
    ("PL", "limits.sees.in.PL"),
    ("PT", "limits.sees.in.PT"),
    ("RU", "limits.sees.in.RU"),
    ("SE", "limits.sees.in.SE"),
    ("US", "limits.sees.in.US"),
    ("ZA", "limits.sees.in.ZA"),
];

/// `country` as a line names it: its name, or its code where it has none.
fn country_words(country: &str) -> Text {
    match COUNTRIES.iter().find(|(code, _)| code.eq_ignore_ascii_case(country)) {
        Some((_, key)) => Text::new(key),
        None => Text::new("limits.sees.countryCode").with("code", country),
    }
}

/// The months' names, January first.
const MONTHS: [&str; 12] = [
    "dates.months.january",
    "dates.months.february",
    "dates.months.march",
    "dates.months.april",
    "dates.months.may",
    "dates.months.june",
    "dates.months.july",
    "dates.months.august",
    "dates.months.september",
    "dates.months.october",
    "dates.months.november",
    "dates.months.december",
];

/// The first of `on`, as the request's language writes a date ("April 1,
/// 2027"), as the limits editor writes it.
fn first_of(on: Month) -> Text {
    let month = MONTHS[usize::from(on.month.clamp(1, 12)) - 1];
    Text::new("dates.firstOf").with_words("month", Text::new(month)).with("year", on.year)
}

/// Whether a profile named `name`, with `own` limits within `ceiling` (its
/// main profile's, with its name) where there's one, sees `work`, and why.
/// Only the libraries and episodes that `asker`, the person asking, sees are
/// named.
pub fn check(
    work: &WorkChecked,
    asker: &Access,
    name: &str,
    own: &Limits,
    ceiling: Option<(&Limits, &str)>,
    now: Month,
) -> Verdict {
    let sees_library = |library: Uuid| {
        own.libraries.as_ref().is_none_or(|ids| ids.contains(&library))
            && ceiling.is_none_or(|(c, _)| c.libraries.as_ref().is_none_or(|ids| ids.contains(&library)))
    };
    let known = || work.libraries.iter().filter(|l| asker.sees_library(l.id));
    let all: Vec<String> = known().map(|l| l.name.clone()).collect();
    let reach: Vec<String> = known().filter(|l| sees_library(l.id)).map(|l| l.name.clone()).collect();
    if reach.is_empty() {
        let text = Text::new("limits.why.notInLibraries").with("libraries", listed(&all)).with("name", name);
        return Verdict { sees: false, reasons: vec![Reason { against: true, text }] };
    }
    let mut reasons =
        vec![Reason { against: false, text: Text::new("limits.why.inLibraries").with("libraries", listed(&reach)) }];
    let own_verdict = rule_verdict(work, name, own, now);
    let sees = !own_verdict.against;
    reasons.push(own_verdict);
    if !sees {
        return Verdict { sees, reasons };
    }
    if let Some((top, main)) = ceiling {
        let theirs = rule_verdict(work, main, top, now);
        if theirs.against {
            reasons.push(Reason {
                against: true,
                text: Text::new("limits.why.mainFirst").with("main", main).with_words("why", theirs.text),
            });
            return Verdict { sees: false, reasons };
        }
    }
    // An episode in a file with others: the file is seen whole or not at all.
    let shown = |other: &WorkChecked| {
        !rule_verdict(other, name, own, now).against
            && ceiling.is_none_or(|(top, main)| !rule_verdict(other, main, top, now).against)
    };
    let files = || work.files.iter().filter(|f| f.library.is_none_or(sees_library));
    let whole = |f: &FileChecked| f.others.iter().all(shown);
    if !seen_by_its_files(files().map(|f| (whole(f), f.here))) {
        let of = files().find(|f| !whole(f)).and_then(|f| f.others.iter().find(|other| !shown(other)).zip(Some(f)));
        let named = of.filter(|(_, file)| {
            file.library.is_none_or(|l| asker.sees_library(l)) && file.others.iter().all(|o| asker.allows(&o.access))
        });
        let text = match named {
            Some((other, _)) => Text::new("limits.why.sameFile").with("title", other.title.clone()).with("name", name),
            None => Text::new("limits.why.sameFileUnnamed").with("name", name),
        };
        reasons.push(Reason { against: true, text });
        return Verdict { sees: false, reasons };
    }
    Verdict { sees: true, reasons }
}

/// What one set of limits makes of `work`, in the order the rules go:
/// hidden labels, then "only", then the age limit and its exceptions.
fn rule_verdict(work: &WorkChecked, name: &str, limits: &Limits, now: Month) -> Reason {
    let has = |labels: &[String]| -> Vec<String> {
        work.access.labels.iter().filter(|l| labels.iter().any(|x| x.eq_ignore_ascii_case(l))).cloned().collect()
    };
    let against = |text: Text| Reason { against: true, text };
    let allows = |text: Text| Reason { against: false, text };
    // Hidden ones count on a season or an episode of its own too.
    let mut hidden = has(&limits.hidden);
    for label in &work.access.own_labels {
        if limits.hidden.iter().any(|x| x.eq_ignore_ascii_case(label)) && !hidden.contains(label) {
            hidden.push(label.clone());
        }
    }
    if !hidden.is_empty() {
        return against(Text::new("limits.why.hidden").with("labels", listed(&hidden)).with("name", name));
    }
    let shown = has(&limits.shown);
    let label = shown.first().cloned().unwrap_or_default();
    if limits.show == ShowMode::Instead && !limits.shown.is_empty() {
        return if shown.is_empty() {
            against(Text::new("limits.why.onlyLabels").with("labels", listed(&limits.shown)).with("name", name))
        } else {
            allows(Text::new("limits.why.labelShown").with("label", label).with("name", name))
        };
    }
    let Some(limit) = limits.age_in(now) else {
        return allows(Text::new("limits.why.noAge").with("name", name));
    };
    if AGE_EXEMPT.contains(&work.access.kind.as_str()) {
        return allows(Text::new("limits.why.music"));
    }
    let rating = work.content_rating.clone().unwrap_or_default();
    match work.access.min_age {
        None if limits.unrated => allows(Text::new("limits.why.unratedShown").with("name", name)),
        None if !shown.is_empty() => {
            allows(Text::new("limits.why.unratedLabelled").with("label", label).with("name", name))
        }
        None => against(Text::new("limits.why.unratedHidden").with("name", name)),
        // For all ages is never above a limit.
        Some(0) => {
            allows(Text::new("limits.why.withinAllAges").with("rating", rating).with("name", name).with("limit", limit))
        }
        Some(rated) if rated <= limit => allows(
            Text::new("limits.why.withinAge")
                .with("rating", rating)
                .with("age", rated)
                .with("name", name)
                .with("limit", limit),
        ),
        Some(_) if !shown.is_empty() => allows(
            Text::new("limits.why.aboveAgeLabelled")
                .with("rating", rating)
                .with("limit", limit)
                .with("label", label)
                .with("name", name),
        ),
        Some(rated) => against(
            Text::new("limits.why.aboveAge")
                .with("rating", rating)
                .with("age", rated)
                .with("name", name)
                .with("limit", limit),
        ),
    }
}
