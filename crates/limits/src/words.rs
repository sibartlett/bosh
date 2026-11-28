//! Limits in words, for "What … sees" (web.md, DESIGN.md's limits
//! editor): a summary of a profile's limits, and why a work is shown to it
//! or not ("Check a title"). The words are keys of the server's catalogs,
//! written in the request's language by the API.

use catalog::{AGE_EXEMPT, Library, WorkChecked};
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

/// `limits` as lines: libraries, age, unrated works, labels hidden and
/// shown, and playing. `libraries` names the server's libraries; one gone
/// since isn't named.
pub fn summary(limits: &Limits, libraries: &[Library], now: Month) -> Vec<Line> {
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
    lines.push(line(LineKind::Age, age_words(limits.age.as_ref(), now)));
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

/// An age limit in words.
fn age_words(age: Option<&AgeLimit>, now: Month) -> Text {
    match age {
        None => Text::new("limits.sees.anyRating"),
        // A rating the table no longer has holds to all ages, and says so.
        Some(limit @ AgeLimit::Rating { country, rating }) if limit.is_unknown_rating() => {
            Text::new("limits.sees.ratingUnknown").with("rating", rating).with("country", country)
        }
        Some(AgeLimit::Rating { country, rating }) => {
            Text::new("limits.sees.upToRating").with("rating", rating).with("country", country)
        }
        Some(AgeLimit::Age { age }) => Text::new("limits.sees.upToAge").with("age", age),
        Some(limit @ AgeLimit::Birthday { .. }) => match (limit.age_in(now), limit.next_birthday(now)) {
            (Some(age), Some((on, Some(next)))) => Text::new("limits.sees.upToBirthday")
                .with("age", age)
                .with("next", next)
                .with_words("date", first_of(on)),
            (Some(age), Some((on, None))) => {
                Text::new("limits.sees.birthdayEnds").with("age", age).with_words("date", first_of(on))
            }
            _ => Text::new("limits.sees.birthdayEnded"),
        },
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
/// `work`'s libraries are those the person asking may know of.
pub fn check(work: &WorkChecked, name: &str, own: &Limits, ceiling: Option<(&Limits, &str)>, now: Month) -> Verdict {
    let sees_library = |l: &Library| {
        own.libraries.as_ref().is_none_or(|ids| ids.contains(&l.id))
            && ceiling.is_none_or(|(c, _)| c.libraries.as_ref().is_none_or(|ids| ids.contains(&l.id)))
    };
    let all: Vec<String> = work.libraries.iter().map(|l| l.name.clone()).collect();
    let reach: Vec<String> = work.libraries.iter().filter(|l| sees_library(l)).map(|l| l.name.clone()).collect();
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
    let hidden = has(&limits.hidden);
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
