//! Smart rules (catalog.md#smart-rules): what a smart collection or
//! playlist lists, kept as versioned JSON, checked when it's saved, and
//! evaluated when it's listed.
//!
//! A rule names the kind it lists (movies, shows or episodes), its
//! conditions in groups of *all* or *any* (nested, at most
//! [`DEPTH_AT_MOST`] deep), a sort and an optional limit:
//!
//! ```json
//! { "version": 1, "kind": "movie",
//!   "match": { "all": [ { "any": [ { "field": "genre", "op": "is", "values": ["Thriller"] },
//!                                  { "field": "content_rating", "op": "is", "values": ["R"] } ] },
//!                       { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] },
//!   "sort": { "by": "added", "descending": true }, "limit": 20 }
//! ```
//!
//! Each condition is evaluated on its own into the works of the kind that
//! meet it; groups join them; and the works left go through the listings'
//! own query ([`Catalog::query_works`]), which applies the profile's
//! limits, the scope (a collection's library), the sort and the limit, as
//! every listing does. A condition about the person looking (watch state,
//! times watched, last watched, their rating, My List) is evaluated for
//! the profile asking, so one rule shows each person their own.

mod matching;

use std::collections::{HashMap, HashSet};

use i18n::Text;
use serde_json::{Map, Value, json};
use tokio::sync::OnceCell;
use uuid::Uuid;

use self::matching::{Evaluation, Matched};
use crate::collections::holds;
use crate::{Access, Catalog, CatalogError, Queried, WorksAfter, WorksQuery, WorksSort};

/// The version rules are written in.
pub const RULE_VERSION: i64 = 1;
/// Levels of groups a rule may have, the outermost counted.
pub const DEPTH_AT_MOST: usize = 8;
/// Conditions in one rule.
pub const CONDITIONS_AT_MOST: usize = 100;
/// Values in one condition.
pub const VALUES_AT_MOST: usize = 50;
/// A value's length, in characters: a rule can name any label.
pub const VALUE_AT_MOST: usize = crate::LABEL_AT_MOST;
/// The most a rule's limit may be.
pub const RULE_LIMIT_AT_MOST: u32 = 1000;
/// The kinds a rule lists.
pub const RULE_KINDS: &[&str] = &["movie", "show", "episode"];
/// What a rule may be sorted by.
pub const RULE_SORTS: &[&str] = &[
    "title",
    "year",
    "released",
    "latest_episode",
    "added",
    "audience_rating",
    "critic_rating",
    "content_rating",
    "duration",
    "times_watched",
    "last_watched",
    "random",
];
/// The fields only a rule listing shows has: about the show's episodes.
pub const SHOW_FIELDS: &[&str] = &["episode_released", "latest_episode"];
/// The sorts only a rule listing shows has, as [`SHOW_FIELDS`].
pub const SHOW_SORTS: &[&str] = &["latest_episode"];
/// What `in_last` counts in.
pub const UNITS: &[&str] = &["days", "weeks", "months", "years"];

/// What a condition's values are.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Values {
    /// Words, compared without case.
    Text,
    /// Tags of these kinds (`work_tags`): on the work, or an episode's show.
    Tag(&'static [&'static str]),
    /// People by name, credited in these roles.
    Person(&'static [&'static str]),
    /// Collections, by id: a manual one or a box set.
    Collection,
    /// Libraries, by id. A playlist's alone: a collection is one library's.
    Library,
    Number {
        least: f64,
        most: f64,
        whole: bool,
    },
    /// A release date: `YYYY-MM-DD`, or "in the last…".
    Date,
    /// A moment (when it arrived, when it was last watched): `YYYY-MM-DD`,
    /// or "in the last…".
    Moment,
    Choice(&'static [&'static str]),
    Flag,
    /// A language as probes write it: three letters (`eng`).
    Language,
}

struct FieldSpec {
    name: &'static str,
    ops: &'static [&'static str],
    values: Values,
    /// About the person looking.
    viewer: bool,
}

const TEXT_OPS: &[&str] = &["is", "is_not", "contains", "not_contains"];
const SET_OPS: &[&str] = &["is", "is_not"];
const RANGE_OPS: &[&str] = &["at_least", "at_most", "between"];
const WHEN_OPS: &[&str] = &["before", "after", "between", "in_last", "not_in_last"];

const FIELDS: &[FieldSpec] = &[
    FieldSpec { name: "title", ops: TEXT_OPS, values: Values::Text, viewer: false },
    FieldSpec {
        name: "year",
        ops: &["is", "is_not", "before", "after", "between", "at_least", "at_most"],
        values: Values::Number { least: 1800.0, most: 3000.0, whole: true },
        viewer: false,
    },
    FieldSpec {
        name: "decade",
        ops: SET_OPS,
        values: Values::Number { least: 1800.0, most: 3000.0, whole: true },
        viewer: false,
    },
    FieldSpec { name: "released", ops: WHEN_OPS, values: Values::Date, viewer: false },
    // A show's: one of its episodes here was released then. Not "not in
    // the last…", which would say no episode was.
    FieldSpec {
        name: "episode_released",
        ops: &["before", "after", "between", "in_last"],
        values: Values::Date,
        viewer: false,
    },
    // A show's: when its newest episode here that's out was released. One
    // without is in none of these, "not in the last…" included.
    FieldSpec { name: "latest_episode", ops: WHEN_OPS, values: Values::Date, viewer: false },
    FieldSpec { name: "added", ops: WHEN_OPS, values: Values::Moment, viewer: false },
    FieldSpec { name: "genre", ops: SET_OPS, values: Values::Tag(&["genre"]), viewer: false },
    FieldSpec { name: "label", ops: SET_OPS, values: Values::Tag(&["label"]), viewer: false },
    FieldSpec { name: "studio", ops: SET_OPS, values: Values::Tag(&["studio"]), viewer: false },
    FieldSpec { name: "network", ops: SET_OPS, values: Values::Tag(&["network", "studio"]), viewer: false },
    FieldSpec { name: "country", ops: SET_OPS, values: Values::Tag(&["country"]), viewer: false },
    FieldSpec { name: "content_rating", ops: SET_OPS, values: Values::Text, viewer: false },
    FieldSpec { name: "collection", ops: SET_OPS, values: Values::Collection, viewer: false },
    FieldSpec { name: "library", ops: SET_OPS, values: Values::Library, viewer: false },
    FieldSpec { name: "actor", ops: SET_OPS, values: Values::Person(&["cast"]), viewer: false },
    FieldSpec { name: "director", ops: SET_OPS, values: Values::Person(&["director", "creator"]), viewer: false },
    FieldSpec { name: "writer", ops: SET_OPS, values: Values::Person(&["writer"]), viewer: false },
    FieldSpec { name: "producer", ops: SET_OPS, values: Values::Person(&["producer"]), viewer: false },
    FieldSpec {
        name: "critic_rating",
        ops: RANGE_OPS,
        values: Values::Number { least: 0.0, most: 10.0, whole: false },
        viewer: false,
    },
    FieldSpec {
        name: "audience_rating",
        ops: RANGE_OPS,
        values: Values::Number { least: 0.0, most: 10.0, whole: false },
        viewer: false,
    },
    FieldSpec {
        name: "audience_votes",
        ops: RANGE_OPS,
        values: Values::Number { least: 0.0, most: 1_000_000_000.0, whole: true },
        viewer: false,
    },
    FieldSpec {
        name: "duration",
        ops: RANGE_OPS,
        values: Values::Number { least: 0.0, most: 100_000.0, whole: true },
        viewer: false,
    },
    FieldSpec {
        name: "resolution",
        ops: SET_OPS,
        values: Values::Choice(&["4k", "1080p", "720p", "sd"]),
        viewer: false,
    },
    FieldSpec { name: "hdr", ops: &["is"], values: Values::Flag, viewer: false },
    FieldSpec { name: "edition", ops: TEXT_OPS, values: Values::Text, viewer: false },
    FieldSpec { name: "audio_language", ops: SET_OPS, values: Values::Language, viewer: false },
    FieldSpec { name: "subtitle_language", ops: SET_OPS, values: Values::Language, viewer: false },
    FieldSpec {
        name: "watch_state",
        ops: SET_OPS,
        values: Values::Choice(&["unwatched", "in_progress", "watched"]),
        viewer: true,
    },
    FieldSpec {
        name: "times_watched",
        ops: &["is", "at_least", "at_most"],
        values: Values::Number { least: 0.0, most: 100_000.0, whole: true },
        viewer: true,
    },
    FieldSpec { name: "last_watched", ops: WHEN_OPS, values: Values::Moment, viewer: true },
    FieldSpec {
        name: "my_rating",
        ops: &["is", "at_least", "at_most", "between", "set", "not_set"],
        values: Values::Number { least: 1.0, most: 10.0, whole: true },
        viewer: true,
    },
    FieldSpec { name: "in_my_list", ops: &["is"], values: Values::Flag, viewer: true },
];

fn spec(field: &str) -> Option<&'static FieldSpec> {
    FIELDS.iter().find(|f| f.name == field)
}

/// The fields a condition may name, for the editor.
pub fn rule_fields() -> impl Iterator<Item = (&'static str, &'static [&'static str], bool)> {
    FIELDS.iter().map(|f| (f.name, f.ops, f.viewer))
}

/// What's wrong with a rule, for the editor to draw on its condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleProblem {
    /// The condition's place: its index in each group, from the outermost
    /// down. Empty for the rule itself (its kind, sort or limit).
    pub condition: Vec<usize>,
    /// The part that's wrong: `rule`, `version`, `kind`, `match`, `sort`,
    /// `limit`, `field`, `op`, `values` or `unit`.
    pub part: &'static str,
    /// Why, for people.
    pub why: Text,
    /// The name this server has nearest to one that isn't here ("Chris
    /// Nolan" → "Christopher Nolan"), to use instead.
    pub suggestion: Option<String>,
}

impl RuleProblem {
    pub(crate) fn at(condition: &[usize], part: &'static str, why: Text) -> Self {
        Self { condition: condition.to_vec(), part, why, suggestion: None }
    }
}

impl std::fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {:?}: {}", self.part, self.condition, self.why)
    }
}

/// A group of clauses: all of them, or any. None at all matches
/// everything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub any: bool,
    pub clauses: Vec<Clause>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Clause {
    Group(Group),
    Condition(Condition),
}

/// One condition, checked: its field, how it compares, and its values.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    pub field: String,
    pub op: String,
    pub values: Vec<Value>,
    pub unit: Option<String>,
}

impl Condition {
    /// The collections it names, each once.
    pub(crate) fn collections(&self) -> Vec<Uuid> {
        self.ids("collection")
    }

    /// The libraries it names, each once.
    fn libraries(&self) -> Vec<Uuid> {
        self.ids("library")
    }

    fn ids(&self, field: &str) -> Vec<Uuid> {
        if self.field != field {
            return Vec::new();
        }
        let ids = self.values.iter().filter_map(Value::as_str).filter_map(|v| Uuid::try_parse(v).ok());
        ids.collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    }
}

/// A rule, as read and checked by its shape (names are checked against
/// the catalog by [`Catalog::check_rule`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SmartRule {
    pub kind: String,
    pub matching: Group,
    /// One of [`RULE_SORTS`].
    pub sort: String,
    pub descending: bool,
    pub limit: Option<u32>,
}

impl SmartRule {
    /// Reads a rule from its JSON, checking its shape: every problem names
    /// where it is.
    pub fn parse(rule: &Value) -> Result<Self, RuleProblem> {
        let here: &[usize] = &[];
        let Some(object) = rule.as_object() else {
            return Err(RuleProblem::at(here, "rule", Text::new("catalog.rules.notARule")));
        };
        for key in object.keys() {
            if !matches!(key.as_str(), "version" | "kind" | "match" | "sort" | "limit") {
                return Err(RuleProblem::at(here, "rule", Text::new("catalog.rules.notARule")));
            }
        }
        match object.get("version").and_then(Value::as_i64) {
            Some(RULE_VERSION) => {}
            Some(v) if v > RULE_VERSION => {
                return Err(RuleProblem::at(here, "version", Text::new("catalog.rules.newer")));
            }
            _ => return Err(RuleProblem::at(here, "version", Text::new("catalog.rules.notARule"))),
        }
        let kind = object.get("kind").and_then(Value::as_str).filter(|k| RULE_KINDS.contains(k));
        let Some(kind) = kind else {
            return Err(RuleProblem::at(here, "kind", Text::new("catalog.rules.kind")));
        };
        let mut count = 0;
        let matching = match object.get("match") {
            Some(group) => parse_group(group, &mut Vec::new(), 1, &mut count)?,
            None => Group { any: false, clauses: Vec::new() },
        };
        if kind != "show" {
            let mut found = Vec::new();
            walk(&matching, &mut Vec::new(), &mut found);
            if let Some((at, _)) = found.into_iter().find(|(_, c)| SHOW_FIELDS.contains(&c.field.as_str())) {
                return Err(RuleProblem::at(&at, "field", Text::new("catalog.rules.onlyShows")));
            }
        }
        let (sort, descending) = match object.get("sort") {
            None | Some(Value::Null) => ("title".to_owned(), false),
            Some(Value::Object(sort)) => {
                let by = sort.get("by").and_then(Value::as_str).filter(|s| RULE_SORTS.contains(s));
                let descending = sort.get("descending").map_or(Some(false), Value::as_bool);
                match (by, descending) {
                    (Some(by), Some(descending)) if sort.len() <= 2 => (by.to_owned(), descending),
                    _ => return Err(RuleProblem::at(here, "sort", Text::new("catalog.rules.sort"))),
                }
            }
            Some(_) => return Err(RuleProblem::at(here, "sort", Text::new("catalog.rules.sort"))),
        };
        if kind != "show" && SHOW_SORTS.contains(&sort.as_str()) {
            return Err(RuleProblem::at(here, "sort", Text::new("catalog.rules.onlyShowsSort")));
        }
        let limit = match object.get("limit") {
            None | Some(Value::Null) => None,
            Some(limit) => match limit.as_u64().and_then(|l| u32::try_from(l).ok()) {
                Some(l) if (1..=RULE_LIMIT_AT_MOST).contains(&l) => Some(l),
                _ => {
                    return Err(RuleProblem::at(
                        here,
                        "limit",
                        Text::new("catalog.rules.limit").with("most", RULE_LIMIT_AT_MOST),
                    ));
                }
            },
        };
        Ok(Self { kind: kind.to_owned(), matching, sort, descending, limit })
    }

    /// A smart collection's or playlist's rule from what's kept of it;
    /// `None` when this version can't read it (a newer one wrote it, say):
    /// what it's the rule of is still smart.
    pub(crate) fn read_kept(kept: Option<&str>) -> Option<Self> {
        Self::parse(&serde_json::from_str(kept?).ok()?).ok()
    }

    /// The rule as it's kept: its JSON, with its version.
    pub fn to_json(&self) -> Value {
        let mut rule = Map::new();
        rule.insert("version".into(), RULE_VERSION.into());
        rule.insert("kind".into(), self.kind.clone().into());
        rule.insert("match".into(), group_json(&self.matching));
        rule.insert("sort".into(), json!({ "by": self.sort, "descending": self.descending }));
        if let Some(limit) = self.limit {
            rule.insert("limit".into(), limit.into());
        }
        Value::Object(rule)
    }

    /// Whether a condition is about the person looking, so each person
    /// sees their own.
    pub fn for_the_viewer(&self) -> bool {
        self.conditions().any(|(_, c)| spec(&c.field).is_some_and(|s| s.viewer))
    }

    /// It with each condition about the person looking taken as met: what
    /// it could find for anyone, whatever they've watched.
    pub fn without_the_viewer(&self) -> Self {
        Self { matching: relaxed(&self.matching).unwrap_or_default(), ..self.clone() }
    }

    /// It, finding only what's in `library` too: a condition and a group
    /// more, which may be too many.
    pub fn in_library(mut self, library: Uuid) -> Result<Self, RuleProblem> {
        let named = Clause::Condition(Condition {
            field: "library".to_owned(),
            op: "is".to_owned(),
            values: vec![library.simple().to_string().into()],
            unit: None,
        });
        if self.matching.any {
            let any = Clause::Group(std::mem::take(&mut self.matching));
            self.matching.clauses.push(any);
        }
        self.matching.clauses.insert(0, named);
        Self::parse(&self.to_json())
    }

    /// Whether it has a condition on labels.
    pub fn uses_labels(&self) -> Option<Vec<usize>> {
        self.conditions().find(|(_, c)| c.field == "label").map(|(at, _)| at)
    }

    /// Each condition, with its place.
    pub fn conditions(&self) -> impl Iterator<Item = (Vec<usize>, &Condition)> {
        let mut found = Vec::new();
        walk(&self.matching, &mut Vec::new(), &mut found);
        found.into_iter()
    }

    /// The listings' sort it's ordered by.
    pub fn works_sort(&self) -> WorksSort {
        works_sort_named(&self.sort)
    }
}

/// The listings' sort a rule's `sort` names.
pub(crate) fn works_sort_named(sort: &str) -> WorksSort {
    match sort {
        "year" => WorksSort::Year,
        "released" => WorksSort::Released,
        "latest_episode" => WorksSort::LatestEpisode,
        "added" => WorksSort::Added,
        "audience_rating" => WorksSort::AudienceRating,
        "critic_rating" => WorksSort::CriticRating,
        "content_rating" => WorksSort::RatingAge,
        "duration" => WorksSort::Runtime,
        "times_watched" => WorksSort::TimesWatched,
        "last_watched" => WorksSort::LastPlayed,
        "random" => WorksSort::Random,
        _ => WorksSort::Name,
    }
}

/// `group` with each viewer condition taken as met; `None` when the whole
/// group then is.
fn relaxed(group: &Group) -> Option<Group> {
    let mut clauses = Vec::with_capacity(group.clauses.len());
    for clause in &group.clauses {
        let kept = match clause {
            Clause::Condition(c) if spec(&c.field).is_some_and(|s| s.viewer) => None,
            Clause::Condition(c) => Some(Clause::Condition(c.clone())),
            Clause::Group(inner) => relaxed(inner).map(Clause::Group),
        };
        match kept {
            Some(clause) => clauses.push(clause),
            // One met makes any of them met; all of them need the rest.
            None if group.any => return None,
            None => {}
        }
    }
    (!clauses.is_empty()).then_some(Group { any: group.any, clauses })
}

/// The libraries every title `group` finds is in one of, by its own
/// conditions; `None` when they don't say. Every one named, not those named
/// by each: a title can be in two.
fn only_in(group: &Group) -> Option<Vec<Uuid>> {
    // Meeting any of one condition is meeting them all.
    if group.any && group.clauses.len() > 1 {
        return None;
    }
    let mut named: Vec<Uuid> = Vec::new();
    for clause in &group.clauses {
        match clause {
            Clause::Group(inner) => named.extend(only_in(inner).unwrap_or_default()),
            Clause::Condition(c) if c.op == "is" => named.extend(c.libraries()),
            Clause::Condition(_) => {}
        }
    }
    named.sort_unstable();
    named.dedup();
    (!named.is_empty()).then_some(named)
}

fn walk<'a>(group: &'a Group, at: &mut Vec<usize>, found: &mut Vec<(Vec<usize>, &'a Condition)>) {
    for (n, clause) in group.clauses.iter().enumerate() {
        at.push(n);
        match clause {
            Clause::Group(inner) => walk(inner, at, found),
            Clause::Condition(condition) => found.push((at.clone(), condition)),
        }
        at.pop();
    }
}

fn group_json(group: &Group) -> Value {
    let clauses: Vec<Value> = group
        .clauses
        .iter()
        .map(|clause| match clause {
            Clause::Group(inner) => group_json(inner),
            Clause::Condition(c) => {
                let mut condition = Map::new();
                condition.insert("field".into(), c.field.clone().into());
                condition.insert("op".into(), c.op.clone().into());
                if !c.values.is_empty() {
                    condition.insert("values".into(), Value::Array(c.values.clone()));
                }
                if let Some(unit) = &c.unit {
                    condition.insert("unit".into(), unit.clone().into());
                }
                Value::Object(condition)
            }
        })
        .collect();
    json!({ (if group.any { "any" } else { "all" }): clauses })
}

fn parse_group(value: &Value, at: &mut Vec<usize>, depth: usize, count: &mut usize) -> Result<Group, RuleProblem> {
    if depth > DEPTH_AT_MOST {
        return Err(RuleProblem::at(at, "match", Text::new("catalog.rules.tooDeep").with("most", DEPTH_AT_MOST)));
    }
    let object = value.as_object().filter(|o| o.len() == 1);
    let Some((join, clauses)) = object.and_then(|o| o.iter().next()) else {
        return Err(RuleProblem::at(at, "match", Text::new("catalog.rules.notAGroup")));
    };
    let any = match join.as_str() {
        "all" => false,
        "any" => true,
        _ => return Err(RuleProblem::at(at, "match", Text::new("catalog.rules.notAGroup"))),
    };
    let Some(items) = clauses.as_array() else {
        return Err(RuleProblem::at(at, "match", Text::new("catalog.rules.notAGroup")));
    };
    let mut parsed = Vec::with_capacity(items.len());
    for (n, item) in items.iter().enumerate() {
        at.push(n);
        let is_group = item.as_object().is_some_and(|o| o.contains_key("all") || o.contains_key("any"));
        let clause = if is_group {
            Clause::Group(parse_group(item, at, depth + 1, count)?)
        } else {
            *count += 1;
            if *count > CONDITIONS_AT_MOST {
                return Err(RuleProblem::at(
                    at,
                    "match",
                    Text::new("catalog.rules.tooMany").with("most", CONDITIONS_AT_MOST),
                ));
            }
            Clause::Condition(parse_condition(item, at)?)
        };
        parsed.push(clause);
        at.pop();
    }
    Ok(Group { any, clauses: parsed })
}

fn parse_condition(value: &Value, at: &[usize]) -> Result<Condition, RuleProblem> {
    let Some(object) = value.as_object() else {
        return Err(RuleProblem::at(at, "field", Text::new("catalog.rules.notACondition")));
    };
    if object.keys().any(|k| !matches!(k.as_str(), "field" | "op" | "values" | "unit")) {
        return Err(RuleProblem::at(at, "field", Text::new("catalog.rules.notACondition")));
    }
    let field = object.get("field").and_then(Value::as_str).unwrap_or_default();
    let Some(spec) = spec(field) else {
        return Err(RuleProblem::at(at, "field", Text::new("catalog.rules.noSuchField").with("field", clip(field))));
    };
    let op = object.get("op").and_then(Value::as_str).unwrap_or_default();
    if !spec.ops.contains(&op) {
        return Err(RuleProblem::at(
            at,
            "op",
            Text::new("catalog.rules.noSuchOp").with("op", clip(op)).with("field", field),
        ));
    }
    let values: Vec<Value> = match object.get("values") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) => values.clone(),
        Some(_) => return Err(bad_value(at, field, "")),
    };
    if values.len() > VALUES_AT_MOST {
        return Err(RuleProblem::at(
            at,
            "values",
            Text::new("catalog.rules.tooManyValues").with("most", VALUES_AT_MOST),
        ));
    }
    let wanted = match op {
        "set" | "not_set" => Some(0),
        "between" => Some(2),
        "before" | "after" | "at_least" | "at_most" | "in_last" | "not_in_last" => Some(1),
        _ if spec.values == Values::Flag => Some(1),
        _ => None,
    };
    match wanted {
        Some(0) if !values.is_empty() => return Err(bad_value(at, field, "")),
        Some(n) if n > 0 && values.len() != n => return Err(missing(at, values.is_empty())),
        None if values.is_empty() => return Err(missing(at, true)),
        _ => {}
    }
    let in_last = matches!(op, "in_last" | "not_in_last");
    let unit = object.get("unit").and_then(Value::as_str);
    if in_last {
        if !unit.is_some_and(|u| UNITS.contains(&u)) {
            return Err(RuleProblem::at(at, "unit", Text::new("catalog.rules.unit")));
        }
    } else if object.get("unit").is_some_and(|u| !u.is_null()) {
        return Err(RuleProblem::at(at, "unit", Text::new("catalog.rules.unit")));
    }
    let mut checked = Vec::with_capacity(values.len());
    for value in &values {
        checked.push(check_value(spec, op, value).ok_or_else(|| bad_value(at, field, &shown(value)))?);
    }
    if op == "between" && compare(&checked[0], &checked[1]) == Some(std::cmp::Ordering::Greater) {
        checked.swap(0, 1);
    }
    Ok(Condition {
        field: field.to_owned(),
        op: op.to_owned(),
        values: checked,
        unit: unit.filter(|_| in_last).map(str::to_owned),
    })
}

fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64()?.partial_cmp(&b.as_f64()?),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

/// A value checked for its field and op, as it's kept: words trimmed,
/// languages and choices in lower case.
fn check_value(spec: &FieldSpec, op: &str, value: &Value) -> Option<Value> {
    if matches!(op, "in_last" | "not_in_last") {
        let n = value.as_u64().filter(|n| (1..=100_000).contains(n))?;
        return Some(n.into());
    }
    match spec.values {
        Values::Text | Values::Tag(_) | Values::Person(_) => {
            let text = value.as_str()?.trim();
            (!text.is_empty() && text.chars().count() <= VALUE_AT_MOST && !text.chars().any(char::is_control))
                .then(|| text.into())
        }
        Values::Collection | Values::Library => {
            let id = Uuid::try_parse(value.as_str()?).ok()?;
            Some(id.simple().to_string().into())
        }
        Values::Number { least, most, whole } => {
            let n = value.as_f64().filter(|n| n.is_finite() && (least..=most).contains(n))?;
            if whole { (n.fract() == 0.0).then(|| (n as i64).into()) } else { Some(json!(n)) }
        }
        Values::Date | Values::Moment => {
            let text = value.as_str()?;
            context::time::day_number(text).map(|_| text.into())
        }
        Values::Choice(choices) => {
            let text = value.as_str()?.to_ascii_lowercase();
            choices.contains(&text.as_str()).then(|| text.into())
        }
        Values::Flag => value.as_bool().map(Value::Bool),
        Values::Language => {
            let text = value.as_str()?.trim().to_ascii_lowercase();
            (text.len() == 3 && text.bytes().all(|b| b.is_ascii_lowercase())).then(|| text.into())
        }
    }
    .filter(|_| !(spec.name == "decade" && value.as_i64().is_some_and(|d| d % 10 != 0)))
}

fn clip(text: &str) -> String {
    text.chars().take(60).collect()
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => clip(s),
        other => clip(&other.to_string()),
    }
}

fn bad_value(at: &[usize], field: &str, value: &str) -> RuleProblem {
    RuleProblem::at(at, "values", Text::new("catalog.rules.badValue").with("value", value).with("field", field))
}

fn missing(at: &[usize], none: bool) -> RuleProblem {
    RuleProblem::at(at, "values", Text::new(if none { "catalog.rules.valueMissing" } else { "catalog.rules.values" }))
}

/// How many characters apart two names, already alike ([`crate::alike`]),
/// are (Levenshtein's distance), for the nearest name to suggest.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = if ca == cb { previous } else { 1 + previous.min(row[j]).min(row[j + 1]) };
            previous = here;
        }
    }
    row[b.len()]
}

/// The name of `names` nearest `wanted`, if one is near enough to be what
/// was meant.
fn nearest<'a>(wanted: &str, names: impl Iterator<Item = &'a str>) -> Option<String> {
    let wanted_lower = crate::alike(wanted);
    names
        .map(|name| {
            let lower = crate::alike(name);
            // A name that holds what was typed, or the other way, or whose
            // words start with each word typed ("Chris Nolan"), is near.
            let words: Vec<&str> = lower.split_whitespace().collect();
            let starts = wanted_lower.split_whitespace().all(|w| words.iter().any(|n| n.starts_with(w)));
            let d = if starts || lower.contains(&wanted_lower) || wanted_lower.contains(&lower) {
                0
            } else {
                distance(&wanted_lower, &lower)
            };
            (d, name)
        })
        .filter(|(d, name)| *d <= (wanted.chars().count().max(name.chars().count()) / 3).max(2))
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, name)| name.to_owned())
}

/// What a rule found: a page of its works, and how many it finds in all
/// (its limit applied).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleFound {
    pub items: Vec<Queried>,
    pub total: i64,
}

/// Where a page of what a rule finds ends (api.md#listings): after a work
/// in the order asked, or, in a shuffle, after the work at a place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulePlace {
    Sorted(WorksAfter),
    /// The day's shuffle has no order to keep a place in by value: the
    /// work shown last, and where it was, should it be gone.
    Shuffled {
        at: u32,
        id: Uuid,
    },
}

/// A page of what a rule found, how many it finds in all, and where the
/// next page starts, if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulePage {
    pub items: Vec<Queried>,
    pub total: i64,
    pub next: Option<RulePlace>,
}

/// Where a rule looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleScope {
    /// A collection's library.
    Library(Uuid),
    /// Every library the profile sees (a playlist).
    Everywhere,
}

impl RuleScope {
    /// The libraries `rule` looks in: a playlist's that says its titles are
    /// in some looks nowhere else, so a title's copies, date added and
    /// episodes' dates elsewhere don't count. Watch state goes by all the
    /// profile sees.
    pub fn libraries(self, rule: &SmartRule) -> Option<Vec<Uuid>> {
        match self {
            Self::Library(id) => Some(vec![id]),
            Self::Everywhere => only_in(&rule.matching),
        }
    }
}

impl Catalog {
    /// Checks a rule's names against what `access` sees in `scope`: each
    /// person, tag and collection it names must be here, and labels only
    /// where `labels` (administrators and accounts' main profiles). A
    /// person or tag not found is answered with the nearest name here,
    /// where there's one near enough.
    pub async fn check_rule(
        &self,
        access: &Access,
        rule: &SmartRule,
        scope: RuleScope,
        labels: bool,
    ) -> Result<(), CatalogError> {
        if !labels && let Some(at) = rule.uses_labels() {
            return Err(CatalogError::Rule(Box::new(RuleProblem::at(
                &at,
                "field",
                Text::new("catalog.rules.noLabels"),
            ))));
        }
        let mut tags: HashMap<&'static str, Vec<String>> = HashMap::new();
        let mut libraries = None;
        for (at, condition) in rule.conditions() {
            let Some(spec) = spec(&condition.field) else { continue };
            match spec.values {
                Values::Tag(kinds) => {
                    for kind in kinds {
                        if !tags.contains_key(kind) {
                            let names = self.tag_names(access, kind).await?;
                            tags.insert(kind, names);
                        }
                    }
                    for value in condition.values.iter().filter_map(Value::as_str) {
                        let known = kinds.iter().flat_map(|k| tags.get(k).into_iter().flatten());
                        if known.clone().any(|name| name.eq_ignore_ascii_case(value)) {
                            continue;
                        }
                        let near = nearest(value, known.map(String::as_str));
                        let why = match &near {
                            Some(near) => Text::new("catalog.rules.noSuchTagNear")
                                .with("field", &condition.field)
                                .with("value", clip(value))
                                .with("near", near),
                            None => Text::new("catalog.rules.noSuchTag")
                                .with("field", &condition.field)
                                .with("value", clip(value)),
                        };
                        return Err(CatalogError::Rule(Box::new(RuleProblem {
                            condition: at,
                            part: "values",
                            why,
                            suggestion: near,
                        })));
                    }
                }
                Values::Person(roles) => {
                    for value in condition.values.iter().filter_map(Value::as_str) {
                        if self.person_named(access, value, roles).await? {
                            continue;
                        }
                        let found = self.find_people(access, value, 20).await?;
                        let mut near = nearest(value, found.iter().map(|p| p.name.as_str()));
                        if near.is_none() {
                            // By the last word typed, as people often know a surname.
                            let last = value.split_whitespace().last().unwrap_or(value);
                            let found = self.find_people(access, last, 20).await?;
                            near = nearest(value, found.iter().map(|p| p.name.as_str()));
                        }
                        let why = match &near {
                            Some(near) => {
                                Text::new("catalog.rules.noSuchPersonNear").with("name", clip(value)).with("near", near)
                            }
                            None => Text::new("catalog.rules.noSuchPerson").with("name", clip(value)),
                        };
                        return Err(CatalogError::Rule(Box::new(RuleProblem {
                            condition: at,
                            part: "values",
                            why,
                            suggestion: near,
                        })));
                    }
                }
                Values::Collection => {
                    let ids = condition.collections();
                    let library = match scope {
                        RuleScope::Library(id) => Some(id),
                        RuleScope::Everywhere => None,
                    };
                    let found = self.fixed_collections(access, &ids, library).await?;
                    if found.len() < ids.len() {
                        return Err(CatalogError::Rule(Box::new(RuleProblem::at(
                            &at,
                            "values",
                            Text::new("catalog.rules.noSuchCollection"),
                        ))));
                    }
                }
                Values::Library => {
                    if scope != RuleScope::Everywhere {
                        return Err(CatalogError::Rule(Box::new(RuleProblem::at(
                            &at,
                            "field",
                            Text::new("catalog.rules.onlyPlaylists"),
                        ))));
                    }
                    // One the profile can't see is answered as one that isn't there.
                    let seen = match &libraries {
                        Some(seen) => seen,
                        None => libraries.insert(self.libraries_seen(access).await?),
                    };
                    for id in condition.libraries() {
                        let why = match seen.iter().find(|l| l.id == id) {
                            None => "catalog.rules.noSuchLibrary",
                            Some(library) if !holds(&library.kind, &rule.kind) => "catalog.rules.kindNotHere",
                            Some(_) => continue,
                        };
                        return Err(CatalogError::Rule(Box::new(RuleProblem::at(&at, "values", Text::new(why)))));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether someone named `name` (any case) is credited in one of
    /// `roles` in a work `access` sees.
    async fn person_named(&self, access: &Access, name: &str, roles: &[&str]) -> Result<bool, CatalogError> {
        let roles = serde_json::Value::from(roles.to_vec()).to_string();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let found = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM people p JOIN credits c ON c.person_id = p.id JOIN works w ON w.id = c.work_id
                              WHERE p.name = ?1 COLLATE NOCASE AND c.role IN (SELECT value FROM json_each(?2))
                                AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id IN (w.id, w.root_id)
                                            AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                                AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))) AS "found!: bool""#,
            name,
            roles,
            libraries,
            rules
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(found)
    }

    /// Evaluates `rule` for `profile` as `access` sees it, in `scope`:
    /// a page of what it finds, `offset` on, at most `limit`, and how many
    /// it finds in all. Its own limit caps what's found.
    pub async fn evaluate_rule(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
        offset: u32,
        limit: u32,
    ) -> Result<RuleFound, CatalogError> {
        let matched = self.matching(access, profile, rule, scope).await?;
        self.list_matched(access, profile, rule, scope, matched, offset, limit).await
    }

    /// A page of the works that meet a rule's conditions (`matched`, as
    /// [`Self::matching`] finds them) and `access` sees, in the rule's
    /// order, as its limit lets.
    #[allow(clippy::too_many_arguments, reason = "the evaluation's own, and what it matched")]
    async fn list_matched(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
        matched: Matched,
        offset: u32,
        limit: u32,
    ) -> Result<RuleFound, CatalogError> {
        let mut query = WorksQuery {
            kinds: vec![rule.kind.clone()],
            libraries: scope.libraries(rule),
            only: matched.works.map(|ids| ids.into_iter().collect()),
            arrived: matched.arrived,
            profile: Some(profile),
            sort: rule.works_sort(),
            descending: rule.descending,
            ..WorksQuery::default()
        };
        let random = query.sort == WorksSort::Random;
        let cap = rule.limit.unwrap_or(u32::MAX);
        if random {
            // All of them, shuffled here the same way all day for this
            // rule and profile (so pages and rows agree), then the rule's
            // limit.
            let mut page = self.query_works(access, &query).await?;
            // By the day in the server's time zone, so the order changes
            // at its midnight.
            let day = self.context.zone().day_at(self.context.now_ms());
            shuffle(&mut page.items, seed(&rule.to_json().to_string(), profile, day));
            page.items.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
            let total = i64::try_from(page.items.len()).unwrap_or(i64::MAX);
            let items = page
                .items
                .into_iter()
                .skip(usize::try_from(offset).unwrap_or(usize::MAX))
                .take(usize::try_from(limit).unwrap_or(usize::MAX))
                .collect();
            return Ok(RuleFound { items, total });
        }
        query.offset = offset;
        query.limit = limit.min(cap.saturating_sub(offset));
        let page = self.query_works(access, &query).await?;
        let total = page.total.min(i64::from(cap));
        Ok(RuleFound { items: page.items, total })
    }

    /// [`Catalog::evaluate_rule`], listed in another order than the
    /// rule's (`sort`, `descending`, as a rule names them): a rule with a
    /// limit keeps the same works, chosen in its own order, then sorted.
    #[allow(clippy::too_many_arguments, reason = "the evaluation's own, and the order")]
    pub async fn evaluate_rule_in(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
        order: Option<(&str, bool)>,
        offset: u32,
        limit: u32,
    ) -> Result<RuleFound, CatalogError> {
        let matched = self.matching(access, profile, rule, scope).await?;
        self.list_matched_in(access, profile, rule, scope, order, matched, offset, limit).await
    }

    /// [`Self::list_matched`], listed in `order`, as
    /// [`Catalog::evaluate_rule_in`] lists.
    #[allow(clippy::too_many_arguments, reason = "the evaluation's own, the order and what it matched")]
    async fn list_matched_in(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
        order: Option<(&str, bool)>,
        matched: Matched,
        offset: u32,
        limit: u32,
    ) -> Result<RuleFound, CatalogError> {
        let Some((sort, descending)) = order else {
            return self.list_matched(access, profile, rule, scope, matched, offset, limit).await;
        };
        let mut sorted = rule.clone();
        (sorted.sort, sorted.descending) = (sort.to_owned(), descending);
        let Some(cap) = rule.limit else {
            return self.list_matched(access, profile, &sorted, scope, matched, offset, limit).await;
        };
        let chosen = self.list_matched(access, profile, rule, scope, matched, 0, cap).await?;
        let query = WorksQuery {
            kinds: vec![rule.kind.clone()],
            libraries: scope.libraries(rule),
            only: Some(chosen.items.iter().map(|w| w.id).collect()),
            profile: Some(profile),
            sort: sorted.works_sort(),
            descending,
            offset,
            limit,
            ..WorksQuery::default()
        };
        let page = self.query_works(access, &query).await?;
        Ok(RuleFound { items: page.items, total: chosen.total })
    }

    /// The first `limit` works of a rule about the person looking, for a
    /// collection in `library` ([`Catalog::evaluate_rule_in`]), and whether
    /// it's listed: when it holds some, or when it would were its
    /// conditions about that person all met. For a list of collections:
    /// what its other conditions keep is read once for both, and the
    /// library's works once for them all (`seen`).
    #[allow(clippy::too_many_arguments, reason = "the evaluation's own, and what's shared")]
    pub(crate) async fn evaluate_to_list(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        library: Uuid,
        order: Option<(&str, bool)>,
        limit: u32,
        seen: &OnceCell<HashSet<Uuid>>,
    ) -> Result<(RuleFound, bool), CatalogError> {
        let scope = RuleScope::Library(library);
        let mut cx = Evaluation::new(self, access, profile, rule, scope);
        cx.kept = Some(Vec::new());
        let matched = cx.matched(rule).await?;
        let found = self.list_matched_in(access, profile, rule, scope, order, matched, 0, limit).await?;
        if found.total > 0 {
            return Ok((found, true));
        }
        let listed = cx.finds_for_anyone(rule, library, seen).await?;
        Ok((found, listed))
    }

    /// Whether a rule about the person looking, for a collection in
    /// `library`, would find something through `access` were its conditions
    /// about that person all met.
    pub(crate) async fn finds_for_anyone(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        library: Uuid,
    ) -> Result<bool, CatalogError> {
        Evaluation::new(self, access, profile, rule, RuleScope::Library(library))
            .finds_for_anyone(rule, library, &OnceCell::new())
            .await
    }

    /// Every work of `kind` in `library` that `access` sees, as
    /// [`Catalog::query_works`] lists them.
    async fn library_works_seen(
        &self,
        access: &Access,
        library: Uuid,
        kind: &str,
    ) -> Result<HashSet<Uuid>, CatalogError> {
        if !access.sees_library(library) {
            return Ok(HashSet::new());
        }
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM library_works v JOIN works w ON w.id = v.work_id
               WHERE v.library_id = ?1 AND v.kind = ?2
                 -- An episode with a copy of its own: a double file's second is its first's.
                 AND (w.kind <> 'episode' OR (v.copies > 0 AND (SELECT MIN(c.part_of IS NULL) OR EXISTS (
                     SELECT 1 FROM copies o WHERE o.work_id = w.id
                       AND o.part_of IS NULL
                       AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                       AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                            AND (?4 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?4))))
                            FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                            WHERE p.copy_id = o.id))
                   FROM copies c WHERE c.work_id = w.id)))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            library,
            kind,
            rules,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect())
    }

    /// [`Catalog::evaluate_rule_in`] a page at a time, by keyset
    /// (api.md#listings): at most `limit` after `after`, in `order` or the
    /// rule's own, the whole list at most `at_most`.
    #[allow(clippy::too_many_arguments, reason = "the evaluation's own, the order and the page")]
    pub async fn evaluate_rule_after(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
        order: Option<(&str, bool)>,
        after: Option<&RulePlace>,
        limit: u32,
        at_most: u32,
    ) -> Result<RulePage, CatalogError> {
        let mut sorted = rule.clone();
        if let Some((sort, descending)) = order {
            (sorted.sort, sorted.descending) = (sort.to_owned(), descending);
        }
        let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
        if sorted.works_sort() == WorksSort::Random {
            // The day's shuffle, as `evaluate_rule` makes it (the rule as
            // saved is its seed); a page starts after the work shown last,
            // where it is now.
            let found = self.evaluate_rule(access, profile, &sorted, scope, 0, at_most).await?;
            let start = match after {
                Some(RulePlace::Shuffled { at, id }) => found
                    .items
                    .iter()
                    .position(|w| w.id == *id)
                    .map_or_else(|| usize::try_from(*at).unwrap_or(usize::MAX), |n| n + 1),
                _ => 0,
            };
            let mut items: Vec<Queried> = found.items.into_iter().skip(start).take(wanted.saturating_add(1)).collect();
            let next = if items.len() > wanted {
                items.truncate(wanted);
                let at = u32::try_from(start + items.len()).unwrap_or(u32::MAX);
                items.last().map(|w| RulePlace::Shuffled { at, id: w.id })
            } else {
                None
            };
            return Ok(RulePage { items, total: found.total.min(i64::from(at_most)), next });
        }
        let reordered = sorted.sort != rule.sort || sorted.descending != rule.descending;
        let mut query = WorksQuery {
            kinds: vec![rule.kind.clone()],
            libraries: scope.libraries(rule),
            profile: Some(profile),
            sort: sorted.works_sort(),
            descending: sorted.descending,
            limit: limit.saturating_add(1),
            ..WorksQuery::default()
        };
        let cap = rule.limit.map_or(at_most, |l| l.min(at_most));
        if rule.limit.is_some() && reordered {
            // A rule with a limit keeps the works it chooses in its own
            // order, sorted then as asked.
            let chosen = self.evaluate_rule(access, profile, rule, scope, 0, cap).await?;
            query.only = Some(chosen.items.iter().map(|w| w.id).collect());
        } else {
            let matched = self.matching(access, profile, rule, scope).await?;
            query.only = matched.works.map(|ids| ids.into_iter().collect());
            query.arrived = matched.arrived;
            query.at_most = (cap != u32::MAX).then_some(cap);
        }
        query.after = match after {
            Some(RulePlace::Sorted(place)) => Some(place.clone()),
            _ => None,
        };
        let page = self.query_works(access, &query).await?;
        let mut items = page.items;
        let next = if items.len() > wanted {
            items.truncate(wanted);
            items.last().map(|w| RulePlace::Sorted(w.place()))
        } else {
            None
        };
        Ok(RulePage { items, total: page.total, next })
    }

    /// The works of the rule's kind that meet its conditions, before
    /// access and scope.
    async fn matching(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
        scope: RuleScope,
    ) -> Result<Matched, CatalogError> {
        Evaluation::new(self, access, profile, rule, scope).matched(rule).await
    }
}

/// A shuffle's seed: the same for the same rule, profile and day.
pub(crate) fn seed(rule: &str, profile: Uuid, day: i64) -> u64 {
    // FNV-1a.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in rule.bytes().chain(profile.as_bytes().iter().copied()).chain(day.to_le_bytes()) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Shuffles `items` from `seed` (xorshift64*).
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed | 1;
    for i in (1..items.len()).rev() {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let next = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
        let j = usize::try_from(next % (i as u64 + 1)).unwrap_or(0);
        items.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_typed_with_the_dotted_capital_i_finds_its_nearest() {
        // Lowered with İ as an i and a dot above, "İLKER" started no word
        // of "Ilker Aksum" and was too far from it to be suggested.
        assert_eq!(nearest("İLKER", ["Ilker Aksum", "Dram"].into_iter()), Some("Ilker Aksum".to_owned()));
    }

    #[test]
    fn a_rule_reads_back_as_it_was_kept() {
        let rule = json!({
            "version": 1, "kind": "movie",
            "match": { "all": [
                { "any": [ { "field": "genre", "op": "is", "values": ["Thriller", "Horror"] },
                           { "field": "content_rating", "op": "is", "values": ["R"] } ] },
                { "field": "watch_state", "op": "is", "values": ["unwatched"] },
                { "field": "added", "op": "in_last", "values": [30], "unit": "days" },
                { "field": "year", "op": "between", "values": [1999, 1990] }
            ] },
            "sort": { "by": "added", "descending": true }, "limit": 20
        });
        let parsed = SmartRule::parse(&rule).unwrap();
        assert!(parsed.for_the_viewer());
        assert_eq!(parsed.limit, Some(20));
        // Between is kept low to high.
        let kept = parsed.to_json();
        assert_eq!(kept["match"]["all"][3]["values"], json!([1990, 1999]));
        assert_eq!(SmartRule::parse(&kept).unwrap(), parsed);
    }

    #[test]
    fn a_problem_names_its_condition() {
        let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "genre", "op": "is", "values": ["Drama"] },
            { "any": [ { "field": "year", "op": "is", "values": [1990] },
                       { "field": "director", "op": "before", "values": ["Chris Nolan"] } ] }
        ] } });
        let problem = SmartRule::parse(&rule).unwrap_err();
        assert_eq!(problem.condition, vec![1, 1]);
        assert_eq!(problem.part, "op");

        let missing = json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "genre", "op": "is", "values": [] } ] } });
        let problem = SmartRule::parse(&missing).unwrap_err();
        assert_eq!((problem.condition, problem.part), (vec![0], "values"));
        assert_eq!(problem.why.key(), "catalog.rules.valueMissing");

        let unit = json!({ "version": 1, "kind": "show", "match": { "any": [
            { "field": "added", "op": "in_last", "values": [3] } ] } });
        assert_eq!(SmartRule::parse(&unit).unwrap_err().part, "unit");

        let kind = json!({ "version": 1, "kind": "album" });
        assert_eq!(SmartRule::parse(&kind).unwrap_err().part, "kind");
        let newer = json!({ "version": 2, "kind": "movie" });
        assert_eq!(SmartRule::parse(&newer).unwrap_err().why.key(), "catalog.rules.newer");
        let decade = json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "decade", "op": "is", "values": [1995] } ] } });
        assert_eq!(SmartRule::parse(&decade).unwrap_err().part, "values");
    }

    #[test]
    fn groups_go_eight_deep_at_most() {
        let mut group = json!({ "field": "year", "op": "is", "values": [2000] });
        for _ in 0..DEPTH_AT_MOST {
            group = json!({ "all": [group] });
        }
        let rule = json!({ "version": 1, "kind": "movie", "match": group.clone() });
        assert!(SmartRule::parse(&rule).is_ok());
        let deeper = json!({ "version": 1, "kind": "movie", "match": { "any": [group] } });
        let problem = SmartRule::parse(&deeper).unwrap_err();
        assert!(problem.why.key().ends_with(".tooDeep"), "{}", problem.why.key());
        assert_eq!(problem.condition.len(), DEPTH_AT_MOST);
    }

    #[test]
    fn a_rule_is_put_in_a_library_beside_or_around_its_conditions() {
        let library = Uuid::from_u128(7);
        let named = json!({ "field": "library", "op": "is", "values": [library.simple().to_string()] });
        let (old, new) = (
            json!({ "field": "year", "op": "before", "values": [1990] }),
            json!({ "field": "year", "op": "after", "values": [2020] }),
        );
        for (matching, wanted) in [
            (json!({ "all": [] }), json!({ "all": [named] })),
            (json!({ "all": [old, new] }), json!({ "all": [named, old, new] })),
            (json!({ "any": [old, new] }), json!({ "all": [named, { "any": [old, new] }] })),
        ] {
            let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": matching })).unwrap();
            let rule = rule.in_library(library).unwrap();
            assert_eq!(rule.to_json()["match"], wanted);
            assert_eq!(RuleScope::Everywhere.libraries(&rule), Some(vec![library]));
        }
    }

    #[test]
    fn a_rule_can_name_the_longest_label() {
        let named = |label: String| {
            SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
                { "field": "label", "op": "is", "values": [label] } ] } }))
        };
        let longest = "é".repeat(crate::LABEL_AT_MOST);
        assert!(crate::clean_labels(std::slice::from_ref(&longest)).is_ok());
        assert!(named(longest.clone()).is_ok());
        assert_eq!(named(longest + "x").unwrap_err().part, "values");
    }

    #[test]
    fn dates_count_days_both_ways() {
        assert_eq!(context::time::day_number("1970-01-01"), Some(0));
        assert_eq!(context::time::day_number("2000-03-01"), Some(11_017));
        assert_eq!(context::time::day_number("2023-02-29"), None);
        assert_eq!(context::time::day_number("2024-02-29").map(context::time::date).as_deref(), Some("2024-02-29"));
        assert_eq!(context::time::date(-1), "1969-12-31");
    }

    #[test]
    fn the_nearest_name_is_suggested() {
        let names = ["Christopher Nolan", "Jonathan Nolan", "Chris Columbus"];
        assert_eq!(nearest("Chris Nolan", names.iter().copied()).as_deref(), Some("Christopher Nolan"));
        assert_eq!(nearest("Thriler", ["Thriller", "Drama"].iter().copied()).as_deref(), Some("Thriller"));
        assert_eq!(nearest("Westerns of the moon", ["Drama"].iter().copied()), None);
    }
}
