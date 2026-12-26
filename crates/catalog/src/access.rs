//! What a profile may see ([catalog.md](../../../specs/catalog.md#access)):
//! the libraries it sees, and the rules its limits make of ages and labels
//! ([accounts.md](../../../specs/accounts.md#limits)). Every query that
//! reads works for a profile takes an [`Access`] and checks it in SQL, so
//! counts, pages and search never include what the profile may not see.
//!
//! The `limits` part works out a profile's [`Access`] from its limits and
//! its main profile's; the catalog only applies it. Each limit set is one
//! [`Rule`], and a work is seen only when every rule allows it: a profile
//! held within its main profile's limits has two.
//!
//! A file is seen only when every episode in it is allowed, and an episode
//! in a file with others only by a file seen (catalog.md#copies).
//!
//! In SQL, an access is two values bound to every such query: the
//! libraries, as a JSON array of hex ids or NULL for every library, and the
//! rules, as a JSON array or NULL for none, which has the libraries too.
//! The rules' check is the same text in every query ([`RULES_SQL`], for a
//! works row named `w`), and so is a copy's ([`FILE_SQL`], for each query
//! that picks or reads a work's copies), which a test holds them to.

use serde_json::{Value, json};
use uuid::Uuid;

/// Kinds no age limit holds back: music (accounts.md#age-limits).
pub const AGE_EXEMPT: &[&str] = &["artist", "album", "track"];

/// What a profile may see. [`Access::everything`] for administrators, and
/// for the server's own work.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Access {
    /// `None`: every library, and new ones as they're added.
    libraries: Option<Vec<Uuid>>,
    rules: Vec<Rule>,
    /// Where the files of an episode in one with others are looked for: all
    /// the libraries the profile sees, though it's of some of them alone
    /// ([`Access::narrowed`]).
    files_in: Option<Vec<Uuid>>,
}

/// One limit set's rule of ages and labels (accounts.md#age-limits).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rule {
    /// The oldest age a work may be rated for; `None` for no age limit.
    pub age: Option<u8>,
    /// With an age limit, whether unrated works show.
    pub unrated: bool,
    /// Works with one of these labels never show, whatever else says.
    pub hidden: Vec<String>,
    /// Works with one of these labels show past the age limit, or unrated
    /// ("as well as the rest"); with `only`, only they show.
    pub shown: Vec<String>,
    /// Only works with a label in `shown` show ("instead of the rest", or,
    /// without an age limit, "only show works with these labels").
    pub only: bool,
}

/// What a rule reads of a work.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkAccess {
    pub kind: String,
    /// The age its rating is for (its show's, for an episode); `None` when
    /// it's unrated.
    pub min_age: Option<u8>,
    /// Its top-level work's labels (its show's, for a season or an
    /// episode), which hide it or show it.
    pub labels: Vec<String>,
    /// The labels on a season or an episode itself, and an episode's
    /// season's: they only hide it (catalog.md#access), so a hidden label
    /// on one episode hides just it, and a shown label counts on the show
    /// alone.
    pub own_labels: Vec<String>,
}

impl WorkAccess {
    /// Labels compare as SQLite's NOCASE does: ASCII letters without case.
    fn labelled(&self, labels: &[String]) -> bool {
        self.labels.iter().any(|l| labels.iter().any(|x| x.eq_ignore_ascii_case(l)))
    }

    /// Whether one of `labels` is on it, its season or its show.
    fn hidden_by(&self, labels: &[String]) -> bool {
        self.labelled(labels) || self.own_labels.iter().any(|l| labels.iter().any(|x| x.eq_ignore_ascii_case(l)))
    }
}

impl Rule {
    /// The rule as it applies: shown labels that can change nothing left
    /// out (with no age limit and not `only`, they're left over from an
    /// age limit since removed), and `only` with no shown labels is no
    /// `only`. `None` when it allows everything.
    fn normal(mut self) -> Option<Self> {
        self.hidden.retain(|l| !l.trim().is_empty());
        self.shown.retain(|l| !l.trim().is_empty());
        self.only &= !self.shown.is_empty();
        if self.age.is_none() && !self.only {
            self.shown.clear();
        }
        if self.age.is_none() {
            self.unrated = false;
        }
        (self.age.is_some() || self.only || !self.hidden.is_empty()).then_some(self)
    }

    /// Whether the rule allows `work`: a hidden label wins over everything;
    /// with `only`, a shown label is needed and enough; otherwise the age
    /// limit allows it, or a shown label does.
    pub fn allows(&self, work: &WorkAccess) -> bool {
        if work.hidden_by(&self.hidden) {
            return false;
        }
        let shown = work.labelled(&self.shown);
        if self.only {
            return shown;
        }
        let age = match (self.age, work.min_age) {
            (None, _) => true,
            _ if AGE_EXEMPT.contains(&work.kind.as_str()) => true,
            (Some(limit), Some(rated)) => rated <= limit,
            (Some(_), None) => self.unrated,
        };
        age || shown
    }

    /// Whether every work this rule allows, `than` allows too. Only sure
    /// answers say yes: `false` when it can't be told this simply.
    fn within(&self, than: &Self) -> bool {
        let has = |list: &[String], label: &String| list.iter().any(|x| x.eq_ignore_ascii_case(label));
        let subset = |a: &[String], b: &[String]| a.iter().all(|l| has(b, l));
        if !subset(&than.hidden, &self.hidden) {
            return false;
        }
        // Past its hidden labels, `than` allows every work.
        if !than.only && than.age.is_none() {
            return true;
        }
        if self.only {
            // Each work this allows has one of its shown labels, which
            // `than` allows whatever its age limit.
            return subset(&self.shown, &than.shown);
        }
        if than.only {
            return false;
        }
        match (self.age, than.age) {
            (Some(own), Some(top)) => own <= top && (!self.unrated || than.unrated) && subset(&self.shown, &than.shown),
            _ => false,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "age": self.age,
            "unrated": i64::from(self.unrated),
            "hidden": self.hidden,
            "shown": self.shown,
            "only": i64::from(self.only),
        })
    }
}

impl Access {
    /// Every library, every work.
    pub fn everything() -> Self {
        Self::default()
    }

    /// No library: nothing is seen.
    pub fn nothing() -> Self {
        Self::new(Some(Vec::new()), Vec::new())
    }

    /// `libraries` (`None` for all) and `rules`, each of which must allow a
    /// work for it to be seen.
    pub fn new(libraries: Option<Vec<Uuid>>, rules: Vec<Rule>) -> Self {
        let mut libraries = libraries;
        if let Some(ids) = libraries.as_mut() {
            ids.sort();
            ids.dedup();
        }
        let files_in = libraries.clone();
        Self { libraries, rules: rules.into_iter().filter_map(Rule::normal).collect(), files_in }
    }

    /// The same profile's in `libraries` alone, some of those it sees, for a
    /// page or row of them. An episode it sees by a file in another library
    /// is seen in these too, as it is everywhere.
    #[must_use]
    pub fn narrowed(&self, libraries: Vec<Uuid>) -> Self {
        Self { files_in: self.files_in.clone(), ..Self::new(Some(libraries), self.rules.clone()) }
    }

    /// Whether it sees every library and every work in them.
    pub fn is_everything(&self) -> bool {
        self.libraries.is_none() && self.rules.is_empty()
    }

    /// The libraries it sees: `None` for all.
    pub fn libraries(&self) -> Option<&[Uuid]> {
        self.libraries.as_deref()
    }

    /// Its rules, as they apply.
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn sees_library(&self, library: Uuid) -> bool {
        self.libraries.as_ref().is_none_or(|ids| ids.contains(&library))
    }

    /// Whether its rules allow `work` (its libraries apart).
    pub fn allows(&self, work: &WorkAccess) -> bool {
        self.rules.iter().all(|rule| rule.allows(work))
    }

    /// What it and `other` both see: the libraries both see, and only works
    /// both's rules allow.
    #[must_use]
    pub fn and(&self, other: &Self) -> Self {
        let both = |own: &Option<Vec<Uuid>>, other: &Option<Vec<Uuid>>| match (own, other) {
            (None, None) => None,
            (Some(ids), None) | (None, Some(ids)) => Some(ids.clone()),
            (Some(own), Some(theirs)) => Some(own.iter().filter(|l| theirs.contains(l)).copied().collect()),
        };
        let mut rules = self.rules.clone();
        rules.extend(other.rules.iter().filter(|r| !self.rules.contains(r)).cloned());
        Self {
            libraries: both(&self.libraries, &other.libraries),
            rules,
            files_in: both(&self.files_in, &other.files_in),
        }
    }

    /// Whether it sees no more than `than`: no other library, and no work
    /// `than`'s rules keep out. `false` when that can't be told for sure
    /// (accounts.md#switching-profile asks for a PIN then).
    pub fn within(&self, than: &Self) -> bool {
        let libraries = match (&self.libraries, &than.libraries) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(own), Some(top)) => own.iter().all(|l| top.contains(l)),
        };
        libraries && than.rules.iter().all(|top| self.rules.iter().any(|own| own.within(top)))
    }

    /// The libraries, bound to a query: NULL for every library.
    pub(crate) fn libraries_json(&self) -> Option<String> {
        self.libraries.as_deref().map(crate::ids_json)
    }

    /// Whether an episode's files in `library` count for whether it's seen:
    /// a library the profile sees, narrowed or not.
    pub(crate) fn files_in(&self, library: Uuid) -> bool {
        self.files_in.as_ref().is_none_or(|ids| ids.contains(&library))
    }

    /// The rules, bound to a query: NULL for none. The first has the
    /// libraries the profile sees too, where [`RULES_SQL`] looks for an
    /// episode's files.
    pub(crate) fn rules_json(&self) -> Option<String> {
        let mut rules: Vec<Value> = self.rules.iter().map(Rule::to_json).collect();
        let ids = self.files_in.as_ref().map(|ids| ids.iter().map(|id| id.simple().to_string()).collect::<Vec<_>>());
        rules.first_mut()?["libraries"] = json!(ids);
        Some(Value::Array(rules).to_string())
    }
}

/// The rules' check, for a works row `w`, with `?R` the rules: a hidden
/// label on the work, its parent or its root hides it, while a shown label
/// counts on its root alone (a season's or an episode's show). An episode
/// in a file with others is hidden with the file ([`FILE_SQL`]), unless a
/// file seen that isn't gone has it too; for one in no such file, that's
/// answered by its copies' index. Every query that checks them has this
/// text, its parameter's number in place of `R` (a test compares them).
pub const RULES_SQL: &str = "(?R IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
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
          SELECT (?R IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?R, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?R, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))";

/// Whether the rules `?R` allow every episode in the file of the copy `c`:
/// a file is seen whole or not at all. Every query that picks or reads a
/// copy of a work seen has this text, its own names in place of `c` and
/// `R` (a test compares them).
pub const FILE_SQL: &str = "(?R IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))";

#[cfg(test)]
mod tests {
    use super::*;

    fn work(kind: &str, min_age: Option<u8>, labels: &[&str]) -> WorkAccess {
        WorkAccess {
            kind: kind.into(),
            min_age,
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            own_labels: Vec::new(),
        }
    }

    fn rule(age: Option<u8>, unrated: bool, hidden: &[&str], shown: &[&str], only: bool) -> Rule {
        Rule {
            age,
            unrated,
            hidden: hidden.iter().map(|l| (*l).to_owned()).collect(),
            shown: shown.iter().map(|l| (*l).to_owned()).collect(),
            only,
        }
    }

    /// Every query has [`RULES_SQL`] or [`FILE_SQL`] as it's here, with one
    /// parameter for the rules, and none reads them its own way.
    #[test]
    fn every_query_checks_the_rules_alike() {
        use crate::sql_copies::{alike, sources, squashed};
        let start = "IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?";
        let in_file =
            "IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id WHERE (y.id = ";
        let (rules, file) = (squashed(RULES_SQL), squashed(FILE_SQL));
        let parts = |text: &str| text.matches("r WHERE NOT (").count();
        let (mut works, mut copies) = (0, 0);
        // This file's constants are what the others are checked against.
        for (name, source) in sources().into_iter().filter(|(name, _)| name != "access.rs") {
            // The texts of double_files.rs name their parameters by letter.
            let source = squashed(source.split("#[cfg(test)]").next().unwrap()).replace("?R", "?1").replace("?L", "?2");
            // A copy gone counts for the day its record is kept, in the
            // queries that count it.
            let source = match name.as_str() {
                "labels.rs" => source.replacen("OR MAX(h.seen), 1)", "OR MAX(h.seen AND h.here), 1)", 1),
                "played.rs" => source.replacen("AND (h.here OR ?4)), 1)", "AND h.here), 1)", 1),
                _ => source,
            };
            // From the parenthesis before the parameter.
            let opens = |at: usize| source[..at].rfind('(').unwrap();
            let mut known = 0;
            for (at, _) in source.match_indices(start) {
                let same = alike(&rules, &source[opens(at)..]).is_some();
                assert!(same, "a query in {name} checks the rules differently from RULES_SQL");
                // The file's text within it is counted below.
                (works, known) = (works + 1, known + parts(&rules) - parts(&file));
            }
            for (at, _) in source.match_indices(in_file) {
                let copy = source[at + in_file.len()..].split('.').next().unwrap();
                let asked =
                    file.replace("c.part_of", &format!("{copy}.part_of")).replace("c.id", &format!("{copy}.id"));
                let same = alike(&asked, &source[opens(at)..]).is_some();
                assert!(same, "a query in {name} checks a copy's file differently from FILE_SQL");
                (copies, known) = (copies + 1, known + parts(&file));
            }
            assert_eq!(parts(&source), known, "a query in {name} reads the rules its own way");
        }
        assert!(works >= 60 && copies >= works + 20, "{works} of works and {copies} of copies found");
    }

    #[test]
    fn a_rule_that_allows_everything_is_left_out() {
        assert!(Access::new(None, vec![rule(None, false, &[], &[], false)]).is_everything());
        // Shown labels left over from a removed age limit change nothing.
        assert!(Access::new(None, vec![rule(None, true, &[], &["Family"], false)]).is_everything());
        // "Only" with no labels is no "only".
        assert!(Access::new(None, vec![rule(None, false, &[], &[], true)]).is_everything());
        assert!(!Access::nothing().is_everything());
    }

    #[test]
    fn an_episodes_own_labels_only_hide_it() {
        let episode = |own: &[&str]| WorkAccess {
            own_labels: own.iter().map(|l| (*l).to_owned()).collect(),
            ..work("episode", Some(16), &[])
        };
        let hiding = rule(None, false, &["Too sad"], &[], false);
        assert!(!hiding.allows(&episode(&["too sad"])), "a hidden label on the episode or its season hides it");
        assert!(hiding.allows(&episode(&[])));
        // A shown label on the episode alone doesn't lift the show's age.
        let family = rule(Some(12), false, &[], &["Family"], false);
        assert!(!family.allows(&episode(&["Family"])));
        assert!(family.allows(&WorkAccess { labels: vec!["Family".into()], ..episode(&[]) }));
        let only = rule(None, false, &[], &["Family"], true);
        assert!(!only.allows(&episode(&["Family"])), "only a show's label counts for only");
    }

    #[test]
    fn music_is_exempt_from_ages_but_not_labels() {
        let r = rule(Some(0), false, &["Loud"], &[], false);
        assert!(r.allows(&work("album", Some(18), &[])));
        assert!(r.allows(&work("track", None, &[])));
        assert!(!r.allows(&work("track", None, &["loud"])));
        assert!(!r.allows(&work("movie", None, &[])));
    }

    #[test]
    fn every_rule_must_allow_a_work() {
        let access = Access::new(
            None,
            vec![rule(Some(15), false, &[], &["Family"], false), rule(Some(8), false, &["Scary"], &[], false)],
        );
        // The child's own rule shows Family past 15, but the main profile's
        // 8 still holds.
        assert!(!access.allows(&work("movie", Some(12), &["Family"])));
        assert!(access.allows(&work("movie", Some(8), &[])));
        assert!(!access.allows(&work("movie", Some(0), &["Scary"])));
    }

    #[test]
    fn one_access_is_within_another_only_when_it_surely_sees_no_more() {
        let lib = |n: u128| Uuid::from_u128(n);
        let everything = Access::everything();
        let twelve = Access::new(None, vec![rule(Some(12), false, &["Scary"], &[], false)]);
        let eight = Access::new(Some(vec![lib(1)]), vec![rule(Some(8), false, &["Scary", "Loud"], &[], false)]);
        assert!(eight.within(&twelve) && twelve.within(&everything) && eight.within(&eight));
        assert!(!twelve.within(&eight) && !everything.within(&twelve));
        // Another library, or one hidden label fewer, is more.
        let elsewhere = Access::new(Some(vec![lib(2)]), vec![rule(Some(8), false, &["Scary", "Loud"], &[], false)]);
        assert!(!elsewhere.within(&eight));
        let unscared = Access::new(None, vec![rule(Some(8), false, &[], &[], false)]);
        assert!(!unscared.within(&twelve));
        // Unrated works, or a label shown past the age limit, are more.
        let unrated = Access::new(None, vec![rule(Some(8), true, &["scary"], &[], false)]);
        assert!(!unrated.within(&twelve));
        let family = Access::new(None, vec![rule(Some(8), false, &["Scary"], &["Family"], false)]);
        assert!(!family.within(&twelve));
        // Only works labeled Family are within any limit that shows Family.
        let only = Access::new(None, vec![rule(None, false, &["Scary"], &["family"], true)]);
        let twelve_family = Access::new(None, vec![rule(Some(12), false, &["Scary"], &["Family"], false)]);
        assert!(only.within(&twelve_family) && !only.within(&twelve) && !twelve_family.within(&only));
    }
}
