//! Plex's smart collections and playlists as smart rules
//! (moving-in.md#smart-collections-and-playlists). A Plex filter is a
//! listing's address (`/library/sections/1/all?type=1&genre=12&unwatched=1`):
//! each condition is a key whose end says how it compares (`genre!` is not,
//! `year>>` after, `title` with a value starting `=` is exactly), with
//! values split by commas; `push`, `or` and `pop` make groups.
//!
//! A filter whose every part has an equivalent becomes a rule; one with
//! any part that hasn't never becomes a looser rule: it's answered with
//! each part that can't be kept, and why, and the move brings the
//! collection as Plex lists it now.

use std::collections::HashMap;

use serde_json::{Value, json};

pub use crate::types::NotKept;

/// The fields whose values are a library's tags, by their ids in Plex's
/// filters: read from Plex's lists for that library, and kept by name.
pub const TAG_FIELDS: &[&str] = &[
    "genre",
    "label",
    "collection",
    "actor",
    "director",
    "writer",
    "producer",
    "studio",
    "country",
    "network",
    "contentRating",
];

/// What a library's tags are called, by field and Plex's id.
pub type Tags = HashMap<String, HashMap<String, String>>;

fn not_kept(part: &str, why: &str, words: impl Into<String>) -> NotKept {
    NotKept { part: part.chars().take(80).collect(), why: why.to_owned(), words: words.into() }
}

/// A filter read: its kind, its conditions in groups, its sort and limit.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Plex's type number.
    pub kind: Option<u8>,
    /// Each part in order: a condition, `push`, `pop`, `or`.
    pub parts: Vec<Part>,
    pub sort: Option<String>,
    pub limit: Option<String>,
    /// The library it lists, from its address.
    pub section: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Condition { field: String, op: Op, values: Vec<String> },
    Push,
    Pop,
    Or,
}

/// How a condition compares, from its key's end and its value's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `=`: is, or contains for words.
    Is,
    /// `!=`: is not, or doesn't contain.
    IsNot,
    /// `==`: exactly.
    Exactly,
    /// `!==`: exactly not.
    ExactlyNot,
    /// `>>=`: greater than, after.
    Greater,
    /// `<<=`: less than, before.
    Less,
    /// `<=`: begins with.
    Begins,
    /// `>=`: ends with.
    Ends,
}

/// Keys that say how to answer, not what to list.
fn ignored(key: &str) -> bool {
    key.starts_with("X-Plex-")
        || key.starts_with("include")
        || matches!(key, "checkFiles" | "asyncAugmentMetadata" | "excludeAllLeaves" | "group")
}

/// Reads a filter: Plex's `content` (`/library/sections/1/all?…`, or a
/// playlist's `library://…/directory//library/sections/1/all?…`).
pub fn read(content: &str) -> Filter {
    let mut filter = Filter::default();
    let path = match content.find("/library/sections/") {
        Some(at) => &content[at..],
        None => content,
    };
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    filter.section = path
        .strip_prefix("/library/sections/")
        .and_then(|rest| rest.split('/').next())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let (key, value) = (key.into_owned(), value.into_owned());
        match key.as_str() {
            "type" => filter.kind = value.parse().ok(),
            "sort" => filter.sort = Some(value),
            "limit" => filter.limit = Some(value),
            "push" => filter.parts.push(Part::Push),
            "pop" => filter.parts.push(Part::Pop),
            "or" => filter.parts.push(Part::Or),
            "and" => {}
            _ if ignored(&key) => {}
            _ => {
                let (field, mut op) = if let Some(f) = key.strip_suffix(">>") {
                    (f, Op::Greater)
                } else if let Some(f) = key.strip_suffix("<<") {
                    (f, Op::Less)
                } else if let Some(f) = key.strip_suffix('!') {
                    (f, Op::IsNot)
                } else if let Some(f) = key.strip_suffix('>') {
                    (f, Op::Ends)
                } else if let Some(f) = key.strip_suffix('<') {
                    (f, Op::Begins)
                } else {
                    (key.as_str(), Op::Is)
                };
                let mut value = value.as_str();
                if let Some(rest) = value.strip_prefix('=') {
                    op = match op {
                        Op::Is => Op::Exactly,
                        Op::IsNot => Op::ExactlyNot,
                        other => other,
                    };
                    value = rest;
                }
                let values = value.split(',').map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).take(50).collect();
                filter.parts.push(Part::Condition { field: field.to_owned(), op, values });
            }
        }
    }
    filter
}

impl Filter {
    /// The tag fields its conditions name, to read Plex's lists of.
    pub fn tag_fields(&self) -> Vec<String> {
        let mut fields: Vec<String> = self
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Condition { field, .. } if TAG_FIELDS.contains(&field.as_str()) => Some(field.clone()),
                _ => None,
            })
            .collect();
        fields.sort();
        fields.dedup();
        fields
    }
}

/// What a collection here is called, by its title, for `collection`
/// conditions: its id.
pub type Collections = HashMap<String, String>;

/// The rule a filter becomes, for a library of `library_kind` (`movies`,
/// `shows`; `None` for a playlist, of any library), or every part that
/// can't be kept.
pub fn translate(
    filter: &Filter,
    tags: &Tags,
    collections: &Collections,
    library_kind: Option<&str>,
) -> Result<Value, Vec<NotKept>> {
    let mut problems = Vec::new();
    let kind = match filter.kind {
        Some(1) => "movie",
        Some(2) => "show",
        Some(4) => "episode",
        Some(3) => {
            problems.push(not_kept("type", "kind", "Plex lists seasons; rules here list movies, shows or episodes"));
            "show"
        }
        Some(8..=10) => {
            problems.push(not_kept("type", "kind", "Plex lists music; rules here list movies, shows or episodes"));
            "movie"
        }
        _ => {
            problems.push(not_kept("type", "kind", "Plex's filter doesn't say what it lists"));
            "movie"
        }
    };
    match (library_kind, kind) {
        (Some("movies"), "movie") | (Some("shows"), "show" | "episode") | (None, _) => {}
        _ => problems.push(not_kept("type", "kind", "Plex's filter lists another kind than its library holds")),
    }
    // Groups: a stack of clauses, each with whether `or` joined them.
    struct Open {
        clauses: Vec<Value>,
        ors: usize,
        pending_or: bool,
    }
    let mut stack = vec![Open { clauses: Vec::new(), ors: 0, pending_or: false }];
    let close = |open: Open, problems: &mut Vec<NotKept>| -> Value {
        let n = open.clauses.len();
        let any = open.ors > 0;
        if any && open.ors + 1 != n {
            problems.push(not_kept(
                "or",
                "groups_mixed",
                "Plex's filter joins some conditions with and and others with or in one group",
            ));
        }
        json!({ (if any { "any" } else { "all" }): open.clauses })
    };
    for part in &filter.parts {
        match part {
            Part::Push => stack.push(Open { clauses: Vec::new(), ors: 0, pending_or: false }),
            Part::Pop => {
                if stack.len() > 1 {
                    let open = stack.pop().unwrap_or(Open { clauses: Vec::new(), ors: 0, pending_or: false });
                    let group = close(open, &mut problems);
                    if let Some(top) = stack.last_mut() {
                        if std::mem::take(&mut top.pending_or) {
                            top.ors += 1;
                        }
                        top.clauses.push(group);
                    }
                } else {
                    problems.push(not_kept("pop", "groups_mixed", "Plex's filter closes a group it never opened"));
                }
            }
            Part::Or => {
                if let Some(top) = stack.last_mut() {
                    top.pending_or = !top.clauses.is_empty();
                }
            }
            Part::Condition { field, op, values } => match condition(field, *op, values, kind, tags, collections) {
                Ok(conditions) => {
                    if let Some(top) = stack.last_mut() {
                        for (n, c) in conditions.into_iter().enumerate() {
                            if n == 0 && std::mem::take(&mut top.pending_or) {
                                top.ors += 1;
                            }
                            top.clauses.push(c);
                        }
                    }
                }
                Err(problem) => problems.push(problem),
            },
        }
    }
    while stack.len() > 1 {
        problems.push(not_kept("push", "groups_mixed", "Plex's filter opens a group it never closes"));
        let open = stack.pop().unwrap_or(Open { clauses: Vec::new(), ors: 0, pending_or: false });
        let group = close(open, &mut problems);
        if let Some(top) = stack.last_mut() {
            top.clauses.push(group);
        }
    }
    let top = stack.pop().unwrap_or(Open { clauses: Vec::new(), ors: 0, pending_or: false });
    let matching = close(top, &mut problems);
    let mut rule = json!({ "version": 1, "kind": kind, "match": matching });
    if let Some(sort) = &filter.sort {
        let first = sort.split(',').next().unwrap_or_default();
        let (by, descending) = match first.split_once(':') {
            Some((by, dir)) => (by, dir == "desc"),
            None => (first, false),
        };
        let ours = match by {
            "titleSort" | "title" => Some("title"),
            "year" => Some("year"),
            "originallyAvailableAt" => Some("released"),
            "addedAt" => Some("added"),
            "audienceRating" => Some("audience_rating"),
            "rating" => Some("critic_rating"),
            "duration" => Some("duration"),
            "viewCount" => Some("times_watched"),
            "lastViewedAt" => Some("last_watched"),
            "random" => Some("random"),
            _ => None,
        };
        match ours {
            Some(by) => rule["sort"] = json!({ "by": by, "descending": descending }),
            // With a limit, another order would choose others.
            None if filter.limit.is_some() => {
                problems.push(not_kept("sort", "no_such_field", format!("Plex sorts by {by}, which rules here don't")))
            }
            None => {}
        }
    }
    if let Some(limit) = &filter.limit {
        match limit.parse::<u32>() {
            Ok(n) if (1..=catalog::RULE_LIMIT_AT_MOST).contains(&n) => rule["limit"] = n.into(),
            _ => problems.push(not_kept(
                "limit",
                "limit",
                format!("Plex lists {limit} at most; rules here list at most {}", catalog::RULE_LIMIT_AT_MOST),
            )),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // Checked by its shape, as the catalog keeps it.
    catalog::SmartRule::parse(&rule)
        .map(|r| r.to_json())
        .map_err(|problem| vec![not_kept("rule", "value", format!("The rule made of it can't be kept: {problem}"))])
}

/// Two-letter languages as the three letters probes write; three letters
/// are kept as they are by the caller.
fn language(code: &str) -> Option<&'static str> {
    const LANGUAGES: &[(&str, &str)] = &[
        ("en", "eng"),
        ("fr", "fre"),
        ("de", "ger"),
        ("es", "spa"),
        ("it", "ita"),
        ("pt", "por"),
        ("nl", "dut"),
        ("sv", "swe"),
        ("da", "dan"),
        ("no", "nor"),
        ("nb", "nob"),
        ("fi", "fin"),
        ("pl", "pol"),
        ("ru", "rus"),
        ("uk", "ukr"),
        ("cs", "cze"),
        ("hu", "hun"),
        ("el", "gre"),
        ("tr", "tur"),
        ("ar", "ara"),
        ("he", "heb"),
        ("hi", "hin"),
        ("ja", "jpn"),
        ("ko", "kor"),
        ("zh", "chi"),
        ("th", "tha"),
        ("vi", "vie"),
        ("id", "ind"),
    ];
    let code = code.trim().to_ascii_lowercase();
    LANGUAGES.iter().find(|(two, _)| *two == code).map(|(_, three)| *three)
}

/// One Plex condition as conditions here, or why it can't be.
fn condition(
    field: &str,
    op: Op,
    values: &[String],
    kind: &str,
    tags: &Tags,
    collections: &Collections,
) -> Result<Vec<Value>, NotKept> {
    let part = field;
    let no_op = || not_kept(part, "no_such_comparison", format!("Plex compares {field} in a way rules here can't"));
    let bad = |v: &str| not_kept(part, "value", format!("Plex's value for {field} ({v}) can't be kept"));
    if field.contains('.') {
        return Err(not_kept(
            part,
            "no_such_field",
            format!("Plex's condition on a show's seasons or episodes ({field}) has no match here"),
        ));
    }
    if values.is_empty() {
        return Err(bad(""));
    }
    let set_op = |op: Op| match op {
        Op::Is => Some("is"),
        Op::IsNot => Some("is_not"),
        _ => None,
    };
    let one = |values: &[String]| -> Result<String, NotKept> {
        match values {
            [v] => Ok(v.clone()),
            _ => Err(not_kept(part, "value", format!("Plex compares {field} with several values at once"))),
        }
    };
    let c = |field: &str, op: &str, values: Vec<Value>| json!({ "field": field, "op": op, "values": values });
    match field {
        "title" | "editionTitle" => {
            let ours = if field == "title" { "title" } else { "edition" };
            let op = match op {
                Op::Is => "contains",
                Op::IsNot => "not_contains",
                Op::Exactly => "is",
                Op::ExactlyNot => "is_not",
                _ => return Err(no_op()),
            };
            Ok(vec![c(ours, op, values.iter().map(|v| Value::from(v.as_str())).collect())])
        }
        "year" | "decade" => {
            let numbers: Vec<i64> =
                values.iter().map(|v| v.parse::<i64>().map_err(|_| bad(v))).collect::<Result<_, _>>()?;
            let op = match (field, op) {
                (_, Op::Is) => "is",
                (_, Op::IsNot) => "is_not",
                ("year", Op::Greater) => "after",
                ("year", Op::Less) => "before",
                _ => return Err(no_op()),
            };
            if matches!(op, "after" | "before") && numbers.len() != 1 {
                return Err(bad(&values.join(",")));
            }
            Ok(vec![c(field, op, numbers.into_iter().map(Value::from).collect())])
        }
        _ if TAG_FIELDS.contains(&field) => {
            let op = set_op(op).ok_or_else(no_op)?;
            let names = tags.get(field);
            let mut named = Vec::new();
            for v in values {
                let name = names.and_then(|n| n.get(v)).cloned();
                // Content ratings and studios are often their own ids.
                let name = match name {
                    Some(name) => name,
                    None if matches!(field, "contentRating" | "studio" | "country" | "network")
                        && v.parse::<u64>().is_err() =>
                    {
                        v.clone()
                    }
                    None => {
                        return Err(not_kept(
                            part,
                            "tag_unknown",
                            format!("Plex's {field} with the id {v} isn't in its lists for this library"),
                        ));
                    }
                };
                let value = if field == "collection" {
                    match collections.get(&name.to_lowercase()) {
                        Some(id) => id.clone(),
                        None => {
                            return Err(not_kept(
                                part,
                                "tag_unknown",
                                format!("The collection “{name}” Plex's filter names isn't here"),
                            ));
                        }
                    }
                } else {
                    name
                };
                named.push(Value::from(value));
            }
            let ours = match field {
                "contentRating" => "content_rating",
                "network" if kind == "movie" => "studio",
                other => other,
            };
            Ok(vec![c(ours, op, named)])
        }
        "duration" => {
            // Plex's are milliseconds; here minutes.
            let ms: i64 = one(values)?.parse().map_err(|_| bad(&values.join(",")))?;
            let (op, minutes) = match op {
                // Greater than: at least the next whole minute past it.
                Op::Greater => ("at_least", ms.div_euclid(60_000) + 1),
                Op::Less => ("at_most", (ms - 1).div_euclid(60_000)),
                _ => return Err(no_op()),
            };
            if minutes < 0 {
                return Err(bad(&ms.to_string()));
            }
            Ok(vec![c("duration", op, vec![minutes.into()])])
        }
        "rating" | "audienceRating" => {
            let ours = if field == "rating" { "critic_rating" } else { "audience_rating" };
            let n: f64 = one(values)?.parse().map_err(|_| bad(&values.join(",")))?;
            if !(0.0..=10.0).contains(&n) {
                return Err(bad(&n.to_string()));
            }
            // Plex's are strict, as everywhere: ratings have a decimal
            // or two, so just past it.
            let just = |v: f64| json!((v * 100.0).round() / 100.0);
            match op {
                // Nothing is past 10, or under 0: kept as Plex lists it.
                Op::Greater if n >= 10.0 => Err(bad(&n.to_string())),
                Op::Less if n <= 0.0 => Err(bad(&n.to_string())),
                Op::Greater => Ok(vec![c(ours, "at_least", vec![just((n + 0.01).min(10.0))])]),
                Op::Less => Ok(vec![c(ours, "at_most", vec![just((n - 0.01).max(0.0))])]),
                Op::Is => Ok(vec![c(ours, "between", vec![json!(n), json!(n)])]),
                _ => Err(no_op()),
            }
        }
        "userRating" => {
            let n: f64 = one(values)?.parse().map_err(|_| bad(&values.join(",")))?;
            match op {
                // Greater than 0 is any rating.
                Op::Greater if n < 1.0 => Ok(vec![json!({ "field": "my_rating", "op": "set" })]),
                Op::Greater if n < 10.0 => Ok(vec![c("my_rating", "at_least", vec![((n.floor() as i64) + 1).into()])]),
                Op::Less if n > 1.0 => Ok(vec![c("my_rating", "at_most", vec![((n.ceil() as i64) - 1).max(1).into()])]),
                Op::Is if n.fract() == 0.0 && (1.0..=10.0).contains(&n) => {
                    Ok(vec![c("my_rating", "is", vec![(n as i64).into()])])
                }
                Op::Is if n == 0.0 => Ok(vec![json!({ "field": "my_rating", "op": "not_set" })]),
                _ => Err(no_op()),
            }
        }
        "viewCount" => {
            let n: i64 = one(values)?.parse().map_err(|_| bad(&values.join(",")))?;
            match op {
                Op::Is => Ok(vec![c("times_watched", "is", vec![n.into()])]),
                Op::Greater => Ok(vec![c("times_watched", "at_least", vec![(n + 1).into()])]),
                Op::Less if n >= 1 => Ok(vec![c("times_watched", "at_most", vec![(n - 1).into()])]),
                _ => Err(no_op()),
            }
        }
        "unwatched" | "inProgress" => {
            let yes = match one(values)?.as_str() {
                "1" | "true" => true,
                "0" | "false" => false,
                v => return Err(bad(v)),
            };
            if !matches!(op, Op::Is | Op::IsNot) {
                return Err(no_op());
            }
            let yes = yes == (op == Op::Is);
            Ok(vec![match (field, yes) {
                ("unwatched", true) => c("watch_state", "is", vec!["unwatched".into()]),
                ("unwatched", false) => c("watch_state", "is", vec!["watched".into()]),
                (_, true) => c("watch_state", "is", vec!["in_progress".into()]),
                (_, false) => c("watch_state", "is_not", vec!["in_progress".into()]),
            }])
        }
        "addedAt" | "originallyAvailableAt" | "lastViewedAt" => {
            let ours = match field {
                "addedAt" => "added",
                "originallyAvailableAt" => "released",
                _ => "last_watched",
            };
            let value = one(values)?;
            if let Some(relative) = value.strip_prefix('-') {
                let digits: String = relative.chars().take_while(char::is_ascii_digit).collect();
                let unit = match &relative[digits.len()..] {
                    "d" => "days",
                    "w" => "weeks",
                    "mon" => "months",
                    "y" => "years",
                    _ => {
                        return Err(not_kept(
                            part,
                            "unit",
                            format!("Plex counts {field} back in hours or minutes; rules here count days at least"),
                        ));
                    }
                };
                let n: u64 = digits.parse().map_err(|_| bad(&value))?;
                if n == 0 {
                    return Err(bad(&value));
                }
                let op = match op {
                    Op::Greater => "in_last",
                    Op::Less => "not_in_last",
                    _ => return Err(no_op()),
                };
                return Ok(vec![json!({ "field": ours, "op": op, "values": [n], "unit": unit })]);
            }
            let day = day_of(&value).ok_or_else(|| bad(&value))?;
            let op = match op {
                Op::Greater => "after",
                Op::Less => "before",
                _ => return Err(no_op()),
            };
            Ok(vec![c(ours, op, vec![day.into()])])
        }
        "resolution" => {
            let op = set_op(op).ok_or_else(no_op)?;
            let mut ours = Vec::new();
            for v in values {
                let r = match v.to_ascii_lowercase().as_str() {
                    "4k" | "2160" => "4k",
                    "1080" | "1080p" => "1080p",
                    "720" | "720p" => "720p",
                    "480" | "576" | "sd" => "sd",
                    other => return Err(bad(other)),
                };
                if !ours.contains(&r) {
                    ours.push(r);
                }
            }
            Ok(vec![c("resolution", op, ours.into_iter().map(Value::from).collect())])
        }
        "hdr" => {
            let yes = match one(values)?.as_str() {
                "1" | "true" => true,
                "0" | "false" => false,
                v => return Err(bad(v)),
            };
            let yes = match op {
                Op::Is => yes,
                Op::IsNot => !yes,
                _ => return Err(no_op()),
            };
            Ok(vec![c("hdr", "is", vec![yes.into()])])
        }
        "audioLanguage" | "subtitleLanguage" => {
            let ours = if field == "audioLanguage" { "audio_language" } else { "subtitle_language" };
            let op = set_op(op).ok_or_else(no_op)?;
            let mut codes = Vec::new();
            for v in values {
                let three = match language(v) {
                    Some(three) => three.to_owned(),
                    None if v.len() == 3 && v.bytes().all(|b| b.is_ascii_alphabetic()) => v.to_ascii_lowercase(),
                    None => return Err(bad(v)),
                };
                codes.push(Value::from(three));
            }
            Ok(vec![c(ours, op, codes)])
        }
        _ => Err(not_kept(part, "no_such_field", format!("Plex's filter on {field} has no match here"))),
    }
}

/// A day as `YYYY-MM-DD`, from Plex's: the same, or seconds since 1970.
fn day_of(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() == 10 && value.as_bytes()[4] == b'-' && value.as_bytes()[7] == b'-' {
        let (y, m, d) =
            (value[..4].parse::<i32>().ok()?, value[5..7].parse::<u8>().ok()?, value[8..].parse::<u8>().ok()?);
        return ((1..=12).contains(&m) && (1..=31).contains(&d) && (1800..=3000).contains(&y))
            .then(|| value.to_owned());
    }
    let seconds: i64 = value.parse().ok()?;
    let days = seconds.div_euclid(86_400);
    // Days since 1970 as a date (Howard Hinnant's civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (1800..=3000).contains(&y).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags() -> Tags {
        let mut tags = Tags::new();
        tags.insert("genre".into(), [("12".into(), "Drama".into()), ("15".into(), "Thriller".into())].into());
        tags.insert("collection".into(), [("7".into(), "Heists".into())].into());
        tags
    }

    #[test]
    fn a_filter_with_every_part_kept_becomes_a_rule() {
        let filter = read(
            "/library/sections/1/all?type=1&sort=addedAt:desc&push=1&genre=12&or=1&genre=15&pop=1&unwatched=1\
             &year%3E%3E=1999&addedAt%3E%3E=-30d&limit=20&includeGuids=1",
        );
        assert_eq!(filter.section.as_deref(), Some("1"));
        assert_eq!(filter.tag_fields(), ["genre"]);
        let rule = translate(&filter, &tags(), &Collections::new(), Some("movies")).unwrap();
        assert_eq!(rule["kind"], "movie");
        assert_eq!(rule["limit"], 20);
        assert_eq!(rule["sort"], json!({ "by": "added", "descending": true }));
        let all = rule["match"]["all"].as_array().unwrap();
        assert_eq!(all[0]["any"][0], json!({ "field": "genre", "op": "is", "values": ["Drama"] }));
        assert_eq!(all[0]["any"][1]["values"], json!(["Thriller"]));
        assert_eq!(all[1], json!({ "field": "watch_state", "op": "is", "values": ["unwatched"] }));
        assert_eq!(all[2], json!({ "field": "year", "op": "after", "values": [1999] }));
        assert_eq!(all[3], json!({ "field": "added", "op": "in_last", "values": [30], "unit": "days" }));
    }

    #[test]
    fn a_part_without_an_equivalent_is_never_loosened() {
        let filter = read("/library/sections/2/all?type=2&show.unwatched=1&genre=12&title%3C=The");
        let problems = translate(&filter, &tags(), &Collections::new(), Some("shows")).unwrap_err();
        let parts: Vec<&str> = problems.iter().map(|p| p.part.as_str()).collect();
        assert_eq!(parts, ["show.unwatched", "title"], "{problems:?}");
        assert_eq!(problems[0].why, "no_such_field");
        assert_eq!(problems[1].why, "no_such_comparison");
        assert!(!problems[0].words.is_empty());
    }

    #[test]
    fn mixed_groups_and_unknown_tags_are_named() {
        let mixed = read("/library/sections/1/all?type=1&genre=12&or=1&genre=15&year=1999");
        let problems = translate(&mixed, &tags(), &Collections::new(), Some("movies")).unwrap_err();
        assert_eq!(problems[0].why, "groups_mixed");
        let unknown = read("/library/sections/1/all?type=1&genre=99");
        assert_eq!(
            translate(&unknown, &tags(), &Collections::new(), Some("movies")).unwrap_err()[0].why,
            "tag_unknown"
        );
    }

    #[test]
    fn collections_ratings_and_dates_translate() {
        let collections: Collections = [("heists".to_owned(), "0190a1b2c3d4e5f60718293a4b5c6d7e".to_owned())].into();
        let filter = read(
            "/library/sections/1/all?type=1&collection=7&userRating%3E%3E=0&viewCount%3E%3E=2\
             &originallyAvailableAt%3C%3C=2000-01-01&duration%3E%3E=5400000&audioLanguage=fr",
        );
        let rule = translate(&filter, &tags(), &collections, Some("movies")).unwrap();
        let all = rule["match"]["all"].as_array().unwrap();
        assert_eq!(all[0]["field"], "collection");
        assert_eq!(all[1], json!({ "field": "my_rating", "op": "set" }));
        assert_eq!(all[2], json!({ "field": "times_watched", "op": "at_least", "values": [3] }));
        assert_eq!(all[3], json!({ "field": "released", "op": "before", "values": ["2000-01-01"] }));
        assert_eq!(all[4], json!({ "field": "duration", "op": "at_least", "values": [91] }));
        assert_eq!(all[5], json!({ "field": "audio_language", "op": "is", "values": ["fre"] }));
    }

    #[test]
    fn days_are_read_from_seconds() {
        assert_eq!(day_of("0").as_deref(), Some("1970-01-01"));
        assert_eq!(day_of("1700000000").as_deref(), Some("2023-11-14"));
        assert_eq!(day_of("2024-02-30").as_deref(), Some("2024-02-30"), "the catalog checks the day");
        assert_eq!(day_of("soon"), None);
    }
}
