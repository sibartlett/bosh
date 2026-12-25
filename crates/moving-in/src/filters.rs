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

/// The prefix a filter's conditions may give a field of what it lists
/// itself (`show.contentRating` on a show filter is the show's).
fn own_prefix(kind: Option<u8>) -> Option<&'static str> {
    match kind {
        Some(1) => Some("movie."),
        Some(2) => Some("show."),
        Some(4) => Some("episode."),
        _ => None,
    }
}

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
        let prefix = own_prefix(self.kind);
        let mut fields: Vec<String> = self
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Condition { field, .. } => {
                    let field = prefix.and_then(|p| field.strip_prefix(p)).unwrap_or(field);
                    TAG_FIELDS.contains(&field).then(|| field.to_owned())
                }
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

/// A filter as a rule: the rule, and what of Plex's it keeps another way
/// without changing what it lists (its order, when it has no limit).
#[derive(Debug, Clone, PartialEq)]
pub struct Translated {
    pub rule: Value,
    pub notes: Vec<NotKept>,
}

/// The rule a filter becomes, for a library of `library_kind` (`movies`,
/// `shows`; `None` for a playlist, of any library), or every part that
/// can't be kept.
pub fn translate(
    filter: &Filter,
    tags: &Tags,
    collections: &Collections,
    library_kind: Option<&str>,
) -> Result<Translated, Vec<NotKept>> {
    let mut problems = Vec::new();
    let mut notes = Vec::new();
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
        // The filter's own kind's field is its own (`show.titleSort`).
        let by = own_prefix(filter.kind).and_then(|p| by.strip_prefix(p)).unwrap_or(by);
        let ours = match by {
            "titleSort" | "title" => Some("title"),
            "year" => Some("year"),
            "originallyAvailableAt" => Some("released"),
            "addedAt" => Some("added"),
            // A show's added is when its newest episode came.
            "episode.addedAt" if filter.kind == Some(2) => Some("added"),
            // Its newest episode's release, as Plex sorts shows.
            "episode.originallyAvailableAt" if filter.kind == Some(2) => Some("latest_episode"),
            "audienceRating" => Some("audience_rating"),
            "rating" => Some("critic_rating"),
            "contentRating" => Some("content_rating"),
            "duration" => Some("duration"),
            "viewCount" => Some("times_watched"),
            "lastViewedAt" => Some("last_watched"),
            "random" => Some("random"),
            _ => None,
        };
        match ours {
            Some(by) => rule["sort"] = json!({ "by": by, "descending": descending }),
            // A sort naming nothing (`sort=`): Plex's own order, by title,
            // as a rule without one lists.
            None if by.is_empty() => {}
            // With a limit, another order would choose others.
            None if filter.limit.is_some() => {
                problems.push(not_kept("sort", "no_such_field", format!("Plex sorts by {by}, which rules here don't")))
            }
            // Without one, it lists the same titles by title; the note
            // names Plex's sort, for the report to say in words.
            None => notes.push(not_kept(
                by,
                "order",
                format!("Plex sorts by {by}, which rules here don't: it lists by title"),
            )),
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
        .map(|r| Translated { rule: r.to_json(), notes })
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
    let no_op = || not_kept(part, "no_such_comparison", format!("Plex compares {part} in a way rules here can't"));
    let bad = |v: &str| not_kept(part, "value", format!("Plex's value for {part} ({v}) can't be kept"));
    // A field of what the filter lists itself (`show.label` on a show
    // filter), or of a show's episodes, or of its seasons.
    // These prefixed fields still have no agreed episode scope.
    const VIEWER: &[&str] = &["inProgress", "viewCount", "lastViewedAt"];
    let (field, of_episodes) = match field.split_once('.') {
        None => (field, false),
        Some((prefix, rest)) if prefix == kind && !(kind == "show" && VIEWER.contains(&rest)) => (rest, false),
        Some(("episode", rest)) if kind == "show" => (rest, true),
        Some(("show", _)) if kind == "show" => {
            return Err(not_kept(
                part,
                "no_such_field",
                format!("Plex's {part} may mean some of a show's episodes or all of them; rules here can't tell"),
            ));
        }
        Some(("season", _)) if kind == "show" => {
            return Err(not_kept(
                part,
                "no_such_field",
                format!("Plex's condition on a show's seasons or episodes ({part}) has no match here"),
            ));
        }
        Some(_) => return Err(not_kept(part, "no_such_field", format!("Plex's condition {part} has no match here"))),
    };
    if values.is_empty() {
        return Err(bad(""));
    }
    if of_episodes {
        // Shows with an episode released then, of those Plex has.
        return match field {
            "originallyAvailableAt" => date_condition(part, "episode_released", op, &one_value(part, values)?, true),
            _ => Err(not_kept(
                part,
                "no_such_field",
                format!("Plex's condition on a show's episodes ({part}) has no match here"),
            )),
        };
    }
    let set_op = |op: Op| match op {
        Op::Is => Some("is"),
        Op::IsNot => Some("is_not"),
        _ => None,
    };
    let one = |values: &[String]| one_value(part, values);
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
                // Content ratings are their own ids, whatever they look
                // like ("06" is a rating, not a number), and studios often.
                let name = match name {
                    Some(name) => name,
                    None if field == "contentRating" => v.clone(),
                    None if matches!(field, "studio" | "country" | "network") && v.parse::<u64>().is_err() => v.clone(),
                    None => {
                        return Err(not_kept(
                            part,
                            "tag_unknown",
                            format!("Plex's {field} with the id {v} isn't in its lists for this library"),
                        ));
                    }
                };
                let value = if field == "collection" {
                    match collections.get(&catalog::alike(&name)) {
                        Some(id) => id.clone(),
                        None => {
                            return Err(not_kept(
                                part,
                                "tag_unknown",
                                format!("The collection “{name}” Plex's filter names isn't here, or is a smart one"),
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
        // Plex's own name for a show with episodes left to watch.
        "unwatched" | "unwatchedLeaves" | "inProgress" => {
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
                // A partially watched show still has unwatched episodes.
                ("inProgress", true) => c("watch_state", "is", vec!["in_progress".into()]),
                ("inProgress", false) => c("watch_state", "is_not", vec!["in_progress".into()]),
                (_, true) if kind == "show" => c("watch_state", "is_not", vec!["watched".into()]),
                (_, true) => c("watch_state", "is", vec!["unwatched".into()]),
                (_, false) => c("watch_state", "is", vec!["watched".into()]),
            }])
        }
        "addedAt" | "originallyAvailableAt" | "lastViewedAt" => {
            let ours = match field {
                "addedAt" => "added",
                "originallyAvailableAt" => "released",
                _ => "last_watched",
            };
            date_condition(part, ours, op, &one(values)?, false)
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

/// A condition's one value, or why several can't be kept.
fn one_value(part: &str, values: &[String]) -> Result<String, NotKept> {
    match values {
        [v] => Ok(v.clone()),
        _ => Err(not_kept(part, "value", format!("Plex compares {part} with several values at once"))),
    }
}

/// A date condition, absolute or relative (`-30d`), as `ours`. Of a show's
/// episodes (`any`), "any of them before" is kept, but not "none of them in
/// the last…", which isn't what Plex's "one of them before then" says.
fn date_condition(part: &str, ours: &str, op: Op, value: &str, any: bool) -> Result<Vec<Value>, NotKept> {
    let no_op = || not_kept(part, "no_such_comparison", format!("Plex compares {part} in a way rules here can't"));
    let bad = |v: &str| not_kept(part, "value", format!("Plex's value for {part} ({v}) can't be kept"));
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
                    format!("Plex counts {part} back in hours or minutes; rules here count days at least"),
                ));
            }
        };
        let n: u64 = digits.parse().map_err(|_| bad(value))?;
        if n == 0 {
            return Err(bad(value));
        }
        let op = match op {
            Op::Greater => "in_last",
            Op::Less if !any => "not_in_last",
            _ => return Err(no_op()),
        };
        return Ok(vec![json!({ "field": ours, "op": op, "values": [n], "unit": unit })]);
    }
    let day = day_of(value).ok_or_else(|| bad(value))?;
    let op = match op {
        Op::Greater => "after",
        Op::Less => "before",
        _ => return Err(no_op()),
    };
    Ok(vec![json!({ "field": ours, "op": op, "values": [day] })])
}

/// A day as `YYYY-MM-DD`, from Plex's: the same, or seconds since 1970.
/// One that isn't a day (the 31st of February), or isn't between 1800
/// and 3000, isn't kept.
fn day_of(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() == 10 && value.as_bytes()[4] == b'-' && value.as_bytes()[7] == b'-' {
        // As the catalog checks a rule's.
        context::time::day_number(value)?;
        return ("1800".."3001").contains(&&value[..4]).then(|| value.to_owned());
    }
    let days = value.parse::<i64>().ok()?.div_euclid(86_400);
    let date = context::time::date_of(days);
    (1800..=3000).contains(&date.year()).then(|| date.to_string())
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
        let rule = translate(&filter, &tags(), &Collections::new(), Some("movies")).unwrap().rule;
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
        let filter = read("/library/sections/2/all?type=2&show.viewCount=1&genre=12&title%3C=The");
        let problems = translate(&filter, &tags(), &Collections::new(), Some("shows")).unwrap_err();
        let parts: Vec<&str> = problems.iter().map(|p| p.part.as_str()).collect();
        assert_eq!(parts, ["show.viewCount", "title"], "{problems:?}");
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
        let rule = translate(&filter, &tags(), &collections, Some("movies")).unwrap().rule;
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
        assert_eq!(day_of("2024-02-29").as_deref(), Some("2024-02-29"));
        assert_eq!(day_of("2024-02-30"), None, "not a day");
        assert_eq!(day_of("2023-13-01"), None);
        assert_eq!(day_of("soon"), None);
    }

    /// Plex's lists for a library of movies or shows, as Plex Media Server
    /// 1.43 gives them: labels by number, content ratings by their text.
    fn owners_tags(ratings: &[&str]) -> Tags {
        let mut tags = Tags::new();
        let labels = [
            ("48228", "Based on a Book"),
            ("48231", "Based on a Comic"),
            ("48233", "Based on a True Story"),
            ("50521", "Override: Kids"),
            ("50522", "Override: Adult"),
            ("86523", "Christmas Movies"),
        ];
        tags.insert("label".into(), labels.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect());
        tags.insert("contentRating".into(), ratings.iter().map(|r| ((*r).to_owned(), (*r).to_owned())).collect());
        tags
    }

    fn owners(content: &str, library: &str, ratings: &[&str]) -> Translated {
        let filter = read(content);
        translate(&filter, &owners_tags(ratings), &Collections::new(), Some(library))
            .unwrap_or_else(|problems| panic!("{content}: {problems:?}"))
    }

    const RATINGS: &[&str] = &["02", "03", "04", "05", "06", "07", "12", "15", "18"];

    fn label(op: &str, name: &str) -> Value {
        json!({ "field": "label", "op": op, "values": [name] })
    }

    fn rating(op: &str, age: &str) -> Value {
        json!({ "field": "content_rating", "op": op, "values": [age] })
    }

    #[test]
    fn labelled_movies_translate() {
        let christmas = owners("/library/sections/1/all?type=1&sort=titleSort&label=86523", "movies", RATINGS);
        assert_eq!(
            christmas.rule,
            json!({ "version": 1, "kind": "movie", "match": { "all": [label("is", "Christmas Movies")] },
                    "sort": { "by": "title", "descending": false } })
        );
        assert!(christmas.notes.is_empty());
        for (id, name) in
            [("48228", "Based on a Book"), ("48231", "Based on a Comic"), ("48233", "Based on a True Story")]
        {
            let based = owners(
                &format!("/library/sections/1/all?type=1&sort=originallyAvailableAt:desc&label={id}"),
                "movies",
                RATINGS,
            );
            assert_eq!(
                based.rule,
                json!({ "version": 1, "kind": "movie", "match": { "all": [label("is", name)] },
                        "sort": { "by": "released", "descending": true } })
            );
        }
    }

    #[test]
    fn newly_released_movies_translate() {
        let newly = owners(
            "/library/sections/1/all?type=1&sort=originallyAvailableAt:desc&push=1&originallyAvailableAt%3E%3E=-90d&pop=1",
            "movies",
            RATINGS,
        );
        assert_eq!(
            newly.rule,
            json!({ "version": 1, "kind": "movie",
                    "match": { "all": [ { "all": [
                        { "field": "released", "op": "in_last", "values": [90], "unit": "days" } ] } ] },
                    "sort": { "by": "released", "descending": true } })
        );
    }

    #[test]
    fn the_best_of_each_decade_translates() {
        for decade in [1980, 1990, 2000, 2010, 2020] {
            let best = owners(
                &format!("/library/sections/1/all?type=1&limit=100&sort=rating:desc&push=1&decade={decade}&pop=1"),
                "movies",
                RATINGS,
            );
            assert_eq!(
                best.rule,
                json!({ "version": 1, "kind": "movie",
                        "match": { "all": [ { "all": [ { "field": "decade", "op": "is", "values": [decade] } ] } ] },
                        "sort": { "by": "critic_rating", "descending": true }, "limit": 100 })
            );
        }
    }

    #[test]
    fn content_ratings_and_labels_in_nested_groups_translate() {
        // ((not 06 and not 05 and not 04 and not 03 and not Kids) or Adult),
        // youngest first.
        let hidden = owners(
            "/library/sections/1/all?type=1&sort=contentRating&push=1&push=1&contentRating!=06&and=1\
             &contentRating!=05&and=1&contentRating!=04&and=1&contentRating!=03&and=1&label!=50521&pop=1\
             &or=1&label=50522&pop=1",
            "movies",
            RATINGS,
        );
        assert_eq!(
            hidden.rule,
            json!({ "version": 1, "kind": "movie", "match": { "all": [ { "any": [
                { "all": [ rating("is_not", "06"), rating("is_not", "05"), rating("is_not", "04"),
                           rating("is_not", "03"), label("is_not", "Override: Kids") ] },
                label("is", "Override: Adult") ] } ] },
                "sort": { "by": "content_rating", "descending": false } })
        );
        assert!(hidden.notes.is_empty(), "Plex's order is kept: {:?}", hidden.notes);
        // (06 or 05 or 04 or 03 or Kids) and not Adult, oldest first.
        let visible = owners(
            "/library/sections/1/all?type=1&sort=contentRating:desc&push=1&contentRating=06&or=1&contentRating=05\
             &or=1&contentRating=04&or=1&contentRating=03&or=1&label=50521&pop=1&and=1&label!=50522",
            "movies",
            RATINGS,
        );
        assert_eq!(
            visible.rule,
            json!({ "version": 1, "kind": "movie", "match": { "all": [
                { "any": [ rating("is", "06"), rating("is", "05"), rating("is", "04"), rating("is", "03"),
                           label("is", "Override: Kids") ] },
                label("is_not", "Override: Adult") ] },
                "sort": { "by": "content_rating", "descending": true } })
        );
        assert!(visible.notes.is_empty());
    }

    #[test]
    fn a_content_rating_missing_from_plexs_list_is_its_own_text() {
        // No movie rated 03 or 04 now: Plex leaves them out of its list,
        // and the rating is still the text Plex compares.
        let visible = owners(
            "/library/sections/1/all?type=1&push=1&contentRating=06&or=1&contentRating=03&or=1&contentRating=04\
             &pop=1",
            "movies",
            &["06"],
        );
        assert_eq!(
            visible.rule["match"],
            json!({ "all": [ { "any": [ rating("is", "06"), rating("is", "03"), rating("is", "04") ] } ] })
        );
        let unlisted = read("/library/sections/1/all?type=1&contentRating=06");
        assert_eq!(unlisted.tag_fields(), ["contentRating"]);
        let rule = translate(&unlisted, &Tags::new(), &Collections::new(), Some("movies")).unwrap().rule;
        assert_eq!(rule["match"], json!({ "all": [rating("is", "06")] }));
    }

    #[test]
    fn a_show_filters_show_fields_are_the_shows() {
        let newly = owners(
            "/library/sections/2/all?type=2&sort=originallyAvailableAt:desc&push=1\
             &show.originallyAvailableAt%3E%3E=-90d&pop=1",
            "shows",
            RATINGS,
        );
        assert_eq!(
            newly.rule,
            json!({ "version": 1, "kind": "show",
                    "match": { "all": [ { "all": [
                        { "field": "released", "op": "in_last", "values": [90], "unit": "days" } ] } ] },
                    "sort": { "by": "released", "descending": true } })
        );
        let hidden_content = "/library/sections/2/all?type=2&sort=contentRating&push=1&push=1\
             &show.contentRating!=06&and=1&show.contentRating!=05&and=1&show.contentRating!=04&and=1\
             &show.label!=50521&pop=1&or=1&show.label=50522&pop=1";
        assert_eq!(read(hidden_content).tag_fields(), ["contentRating", "label"]);
        let hidden = owners(hidden_content, "shows", RATINGS);
        assert_eq!(
            hidden.rule,
            json!({ "version": 1, "kind": "show", "match": { "all": [ { "any": [
                { "all": [ rating("is_not", "06"), rating("is_not", "05"), rating("is_not", "04"),
                           label("is_not", "Override: Kids") ] },
                label("is", "Override: Adult") ] } ] },
                "sort": { "by": "content_rating", "descending": false } })
        );
        assert!(hidden.notes.is_empty());
        let visible = owners(
            "/library/sections/2/all?type=2&sort=contentRating:desc&push=1&show.contentRating=06&or=1\
             &show.contentRating=05&or=1&show.contentRating=04&or=1&show.label=50521&pop=1&and=1\
             &show.label!=50522",
            "shows",
            RATINGS,
        );
        assert_eq!(
            visible.rule,
            json!({ "version": 1, "kind": "show", "match": { "all": [
                { "any": [ rating("is", "06"), rating("is", "05"), rating("is", "04"),
                           label("is", "Override: Kids") ] },
                label("is_not", "Override: Adult") ] },
                "sort": { "by": "content_rating", "descending": true } })
        );
        assert!(visible.notes.is_empty());
    }

    #[test]
    fn a_show_filters_episode_dates_are_its_episodes() {
        let new_episodes = owners(
            "/library/sections/2/all?type=2&sort=originallyAvailableAt:desc&push=1\
             &episode.originallyAvailableAt%3E%3E=-7d&pop=1",
            "shows",
            RATINGS,
        );
        assert_eq!(
            new_episodes.rule,
            json!({ "version": 1, "kind": "show",
                    "match": { "all": [ { "all": [
                        { "field": "episode_released", "op": "in_last", "values": [7], "unit": "days" } ] } ] },
                    "sort": { "by": "released", "descending": true } })
        );
        // One of its episodes before then, yes; "more than a week ago"
        // can't be said of any one episode here.
        let old = read("/library/sections/2/all?type=2&episode.originallyAvailableAt%3C%3C=2001-01-01");
        let rule = translate(&old, &Tags::new(), &Collections::new(), Some("shows")).unwrap().rule;
        assert_eq!(
            rule["match"]["all"][0],
            json!({ "field": "episode_released", "op": "before", "values": ["2001-01-01"] })
        );
        let longer = read("/library/sections/2/all?type=2&episode.originallyAvailableAt%3C%3C=-7d");
        let problems = translate(&longer, &Tags::new(), &Collections::new(), Some("shows")).unwrap_err();
        assert_eq!(problems[0].why, "no_such_comparison");
        // A movie filter's isn't a show's.
        let movies = read("/library/sections/1/all?type=1&episode.originallyAvailableAt%3E%3E=-7d");
        let problems = translate(&movies, &Tags::new(), &Collections::new(), Some("movies")).unwrap_err();
        assert_eq!(problems[0].why, "no_such_field");
    }

    #[test]
    fn a_sort_rules_lack_with_a_limit_is_never_dropped() {
        let filter = read("/library/sections/1/all?type=1&sort=userRating&limit=10&label=86523");
        let problems = translate(&filter, &owners_tags(RATINGS), &Collections::new(), Some("movies")).unwrap_err();
        assert_eq!((problems[0].part.as_str(), problems[0].why.as_str()), ("sort", "no_such_field"));
    }

    #[test]
    fn a_sort_rules_lack_without_a_limit_lists_by_title_naming_plexs() {
        // Its own kind's prefix is its own; the note names the field.
        let filter = read("/library/sections/2/all?type=2&sort=show.userRating:desc&label=86523");
        let found = translate(&filter, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert_eq!(found.rule["sort"], json!({ "by": "title", "descending": false }));
        assert_eq!(found.notes.len(), 1);
        assert_eq!((found.notes[0].part.as_str(), found.notes[0].why.as_str()), ("userRating", "order"));
        let titled = read("/library/sections/2/all?type=2&sort=show.titleSort:desc&label=86523");
        let found = translate(&titled, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert_eq!(found.rule["sort"], json!({ "by": "title", "descending": true }));
        assert!(found.notes.is_empty());
        let newest = read("/library/sections/2/all?type=2&sort=episode.addedAt:desc&label=86523");
        let found = translate(&newest, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert_eq!(found.rule["sort"], json!({ "by": "added", "descending": true }));
        let aired = read("/library/sections/2/all?type=2&sort=episode.originallyAvailableAt:desc&limit=20&label=86523");
        let found = translate(&aired, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert_eq!(found.rule["sort"], json!({ "by": "latest_episode", "descending": true }));
        assert!(found.notes.is_empty());
        // A sort naming nothing is none, with nothing to note.
        let unnamed = read("/library/sections/2/all?type=2&sort=&label=86523");
        let found = translate(&unnamed, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert!(found.notes.is_empty(), "{:?}", found.notes);
        let limited = read("/library/sections/2/all?type=2&sort=&limit=20&label=86523");
        let found = translate(&limited, &owners_tags(RATINGS), &Collections::new(), Some("shows")).unwrap();
        assert!(found.notes.is_empty(), "{:?}", found.notes);
    }

    #[test]
    fn a_shows_own_rating_is_kept_but_not_its_prefixed_progress() {
        let rated = read("/library/sections/2/all?type=2&show.userRating%3E%3E=5");
        let rule = translate(&rated, &Tags::new(), &Collections::new(), Some("shows")).unwrap().rule;
        assert_eq!(rule["match"]["all"][0], json!({ "field": "my_rating", "op": "at_least", "values": [6] }));
        let watched = read("/library/sections/2/all?type=2&show.inProgress=1&season.year=2001");
        let problems = translate(&watched, &Tags::new(), &Collections::new(), Some("shows")).unwrap_err();
        assert!(problems[0].words.contains("some of a show's episodes"), "{problems:?}");
        assert!(problems[1].words.contains("seasons or episodes"), "{problems:?}");
    }
}
