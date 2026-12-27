//! Which works meet a rule's conditions: each condition read on its own into
//! the works that meet it, and its groups joining them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::OnceCell;
use uuid::Uuid;

use super::{Clause, Condition, Group, RuleScope, SmartRule, Values, spec};
use crate::{Access, Catalog, CatalogError, ids_json};

/// The fields read from a title's copies alone: with none where the rule
/// looks, there's nothing to judge, so "is not" leaves the title out too.
const COPY_FIELDS: &[&str] = &["resolution", "hdr", "edition", "audio_language", "subtitle_language"];

/// How far back "in the last `n` `unit`" reaches, in days.
fn days_back(n: i64, unit: &str) -> i64 {
    match unit {
        "weeks" => n * 7,
        "months" => n * 30,
        "years" => n * 365,
        _ => n,
    }
}

/// What a rule's conditions keep.
pub(super) struct Matched {
    /// `None` for every work.
    pub(super) works: Option<HashSet<Uuid>>,
    /// The dates of shows read for it ([`crate::WorksQuery::arrived`]).
    pub(super) arrived: HashMap<Uuid, Option<i64>>,
}

pub(super) struct Evaluation<'a> {
    catalog: &'a Catalog,
    kind: &'a str,
    /// What the profile sees: a show's watch state is of the episodes it
    /// sees (catalog.md#a-shows-watch-state).
    access: &'a Access,
    profile: Uuid,
    /// The libraries it looks in; `None` for every one.
    libraries: Option<Vec<Uuid>>,
    /// Every work of the kind in the scope, read once a condition says
    /// "not".
    universe: Option<HashSet<Uuid>>,
    /// Those with a copy there that the profile sees, read once a condition
    /// on copies says "not".
    with_copies: Option<HashSet<Uuid>>,
    /// When the shows read so far came ([`Catalog::shows_arrived`]).
    arrived: HashMap<Uuid, Option<i64>>,
    /// What each condition not about the person looking kept, when the
    /// rule is evaluated again without those that are.
    pub(super) kept: Option<Vec<(Condition, Arc<HashSet<Uuid>>)>>,
}

impl<'a> Evaluation<'a> {
    pub(super) fn new(
        catalog: &'a Catalog,
        access: &'a Access,
        profile: Uuid,
        rule: &'a SmartRule,
        scope: RuleScope,
    ) -> Self {
        let libraries = scope.libraries(rule);
        Self {
            catalog,
            kind: &rule.kind,
            access,
            profile,
            libraries,
            universe: None,
            with_copies: None,
            arrived: HashMap::new(),
            kept: None,
        }
    }

    /// The works a rule lists: those that meet its conditions, and for a
    /// rule by when works came, not the shows whose episodes there are all
    /// hidden from the profile.
    pub(super) async fn matched(&mut self, rule: &SmartRule) -> Result<Matched, CatalogError> {
        let mut works = self.conditions_met(rule).await?;
        if rule.sort == "added" && self.dated_by_episodes() {
            let mut kept = match works {
                Some(met) => met,
                None => self.universe().await?.clone(),
            };
            self.read_arrived(kept.iter().copied()).await?;
            kept.retain(|work| self.arrived.get(work) != Some(&None));
            works = Some(kept);
        }
        Ok(Matched { works, arrived: self.arrived.clone() })
    }

    /// Whether the kind's works came when the newest of their episodes that
    /// the profile sees did, not when their own rows say.
    fn dated_by_episodes(&self) -> bool {
        self.kind == "show" && !self.access.rules().is_empty()
    }

    /// Reads when `shows` came into `arrived`, but for those there already.
    async fn read_arrived(&mut self, shows: impl Iterator<Item = Uuid>) -> Result<(), CatalogError> {
        let shows: Vec<Uuid> = shows.filter(|show| !self.arrived.contains_key(show)).collect();
        if !shows.is_empty() {
            self.arrived.extend(self.catalog.shows_arrived(self.access, &shows, self.libraries.as_deref()).await?);
        }
        Ok(())
    }

    /// The works that meet `rule`'s conditions; `None` for every work. A
    /// condition whose libraries are those it looks in is the listing's own
    /// scope, so it isn't read.
    async fn conditions_met(&mut self, rule: &SmartRule) -> Result<Option<HashSet<Uuid>>, CatalogError> {
        let mut matching = rule.matching.clone();
        if (!matching.any || matching.clauses.len() == 1)
            && let Some(scope) = &self.libraries
        {
            matching
                .clauses
                .retain(|clause| !matches!(clause, Clause::Condition(c) if c.op == "is" && c.libraries() == *scope));
        }
        if matching.clauses.is_empty() {
            return Ok(None);
        }
        self.group(&matching).await.map(Some)
    }

    /// [`Catalog::finds_for_anyone`], with the library's works read into
    /// `seen` when they're first needed.
    pub(super) async fn finds_for_anyone(
        &mut self,
        rule: &SmartRule,
        library: Uuid,
        seen: &OnceCell<HashSet<Uuid>>,
    ) -> Result<bool, CatalogError> {
        let anyone = self.matched(&rule.without_the_viewer()).await?.works;
        if anyone.as_ref().is_some_and(HashSet::is_empty) {
            return Ok(false);
        }
        let seen = seen.get_or_try_init(|| self.catalog.library_works_seen(self.access, library, self.kind)).await?;
        Ok(anyone.map_or(!seen.is_empty(), |works| !works.is_disjoint(seen)))
    }

    fn group<'b>(
        &'b mut self,
        group: &'b Group,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<HashSet<Uuid>, CatalogError>> + Send + 'b>> {
        Box::pin(async move {
            let mut found: Option<Arc<HashSet<Uuid>>> = None;
            for clause in &group.clauses {
                let here = match clause {
                    Clause::Group(inner) => Arc::new(self.group(inner).await?),
                    Clause::Condition(condition) => self.condition(condition).await?,
                };
                found = Some(match found {
                    None => here,
                    Some(so_far) if group.any => Arc::new(so_far.union(&here).copied().collect()),
                    Some(so_far) => Arc::new(so_far.intersection(&here).copied().collect()),
                });
                if !group.any && found.as_ref().is_some_and(|f| f.is_empty()) {
                    break;
                }
            }
            match found {
                Some(found) => Ok(Arc::unwrap_or_clone(found)),
                // An empty group keeps everything.
                None => self.universe().await.cloned(),
            }
        })
    }

    async fn universe(&mut self) -> Result<&HashSet<Uuid>, CatalogError> {
        if self.universe.is_none() {
            self.universe = Some(self.held(self.libraries.as_deref().map(ids_json)).await?);
        }
        Ok(self.universe.get_or_insert_with(HashSet::new))
    }

    /// Every work of the kind that `libraries` (`None` for all) hold.
    async fn held(&self, libraries: Option<String>) -> Result<HashSet<Uuid>, CatalogError> {
        let ids = sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM works w
                   WHERE w.kind = ?1
                     AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                 AND (w.kind <> 'episode' OR v.copies > 0)
                                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))"#,
            self.kind,
            libraries
        )
        .fetch_all(self.catalog.db.read())
        .await?;
        Ok(ids.into_iter().collect())
    }

    /// The libraries the rule looks in that the profile sees, bound to a
    /// query: where the copies it judges a title by are.
    fn copies_in(&self) -> Option<String> {
        self.access.and(&Access::new(self.libraries.clone(), Vec::new())).libraries_json()
    }

    /// The works of the kind with a copy there: a show by an episode of its
    /// that the profile sees. A movie or an episode the profile's rules hide
    /// is in it, as in [`Self::universe`]: the listing leaves it out.
    async fn with_copies(&mut self) -> Result<&HashSet<Uuid>, CatalogError> {
        if self.with_copies.is_none() {
            let (libraries, rules) = (self.copies_in(), self.access.rules_json());
            let ids = sqlx::query_scalar!(
                r#"SELECT o.id AS "id!: Uuid" FROM works o
                   WHERE o.kind = ?1
                     AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = o.id AND v.copies > 0
                                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                     AND (?3 IS NULL OR o.kind <> 'show' OR EXISTS (
                         SELECT 1 FROM works w JOIN library_works v ON v.work_id = w.id AND v.copies > 0
                         WHERE w.root_id = o.id AND w.kind = 'episode'
                           AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))))"#,
                self.kind,
                libraries,
                rules
            )
            .fetch_all(self.catalog.db.read())
            .await?;
            self.with_copies = Some(ids.into_iter().collect());
        }
        Ok(self.with_copies.get_or_insert_with(HashSet::new))
    }

    /// The works a condition keeps, read once when they're to be kept.
    async fn condition(&mut self, condition: &Condition) -> Result<Arc<HashSet<Uuid>>, CatalogError> {
        if let Some((_, works)) = self.kept.iter().flatten().find(|(c, _)| c == condition) {
            return Ok(works.clone());
        }
        let works = Arc::new(self.read(condition).await?);
        if let Some(kept) = &mut self.kept
            && spec(&condition.field).is_some_and(|s| !s.viewer)
        {
            kept.push((condition.clone(), works.clone()));
        }
        Ok(works)
    }

    async fn read(&mut self, condition: &Condition) -> Result<HashSet<Uuid>, CatalogError> {
        let negated = matches!(condition.op.as_str(), "is_not" | "not_contains" | "not_set")
            || (condition.field == "hdr" && condition.values.first().and_then(Value::as_bool) == Some(false));
        let positive = self.positive(condition).await?;
        if !negated {
            return Ok(positive);
        }
        let of_copies = COPY_FIELDS.contains(&condition.field.as_str());
        let judged = if of_copies { self.with_copies().await? } else { self.universe().await? };
        Ok(judged.difference(&positive).copied().collect())
    }

    /// The works meeting the condition as if it weren't negated: `is` for
    /// `is_not`, and so on.
    async fn positive(&mut self, condition: &Condition) -> Result<HashSet<Uuid>, CatalogError> {
        let Some(spec) = spec(&condition.field) else { return Ok(HashSet::new()) };
        let strings: Vec<String> = condition.values.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        let catalog = self.catalog;
        let db = catalog.db.read();
        let kind = self.kind;
        let profile = self.profile;
        Ok(match spec.values {
            Values::Tag(kinds) => {
                let kinds = serde_json::Value::from(kinds.to_vec()).to_string();
                let values = serde_json::Value::from(strings).to_string();
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.root_id)
                                                     AND t.kind IN (SELECT value FROM json_each(?2))
                                                     AND t.value IN (SELECT value FROM json_each(?3)))"#,
                    kind,
                    kinds,
                    values
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Person(roles) => {
                let roles = serde_json::Value::from(roles.to_vec()).to_string();
                let names = serde_json::Value::from(strings).to_string();
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (SELECT 1 FROM credits c JOIN people p ON p.id = c.person_id
                                                     WHERE c.work_id IN (w.id, w.root_id)
                                                       AND c.role IN (SELECT value FROM json_each(?2))
                                                       AND p.name COLLATE NOCASE IN (SELECT value FROM json_each(?3)))"#,
                    kind,
                    roles,
                    names
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Collection => {
                // As a library: one of a library the profile can't see holds
                // nothing.
                let ids = serde_json::Value::from(strings).to_string();
                let libraries = self.access.libraries_json();
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (SELECT 1 FROM collection_works cw
                                                     JOIN collections c ON c.id = cw.collection_id
                                                     WHERE cw.work_id IN (w.id, w.root_id)
                                                       AND c.id IN (SELECT unhex(value) FROM json_each(?2))
                                                       AND (?3 IS NULL OR c.library_id IN (SELECT unhex(value)
                                                                                           FROM json_each(?3))))"#,
                    kind,
                    ids,
                    libraries
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Library => {
                // One the profile can't see holds nothing, so "is not" tells
                // it nothing.
                let named = self.access.and(&Access::new(Some(condition.libraries()), Vec::new())).libraries_json();
                self.held(named).await?
            }
            Values::Choice(_) if spec.name == "resolution" => {
                let values = serde_json::Value::from(strings).to_string();
                let (libraries, rules) = (self.copies_in(), self.access.rules_json());
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (
                           SELECT 1 FROM works e JOIN visible_copies c ON c.work_id = e.id JOIN copy_parts p ON p.copy_id = c.id
                           JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                           WHERE (e.id = w.id OR (w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode'))
                             AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                             AND f.width IS NOT NULL
                             AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                             AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                             AND (CASE WHEN f.width >= 3200 OR f.height >= 1800 THEN '4k'
                                       WHEN f.width >= 1700 OR f.height >= 900 THEN '1080p'
                                       WHEN f.width >= 1200 OR f.height >= 650 THEN '720p'
                                       ELSE 'sd' END) IN (SELECT value FROM json_each(?2)))"#,
                    kind,
                    values,
                    libraries,
                    rules
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Flag if spec.name == "hdr" => {
                let (libraries, rules) = (self.copies_in(), self.access.rules_json());
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (
                           SELECT 1 FROM works e JOIN visible_copies c ON c.work_id = e.id JOIN copy_parts p ON p.copy_id = c.id
                           JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                           WHERE (e.id = w.id OR (w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode'))
                             AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                             AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                             AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                             AND f.dynamic_range IS NOT NULL AND f.dynamic_range <> 'sdr')"#,
                    kind,
                    libraries,
                    rules
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Flag => {
                // In My List: a movie or show itself, an episode by its show.
                let listed = condition.values.first().and_then(Value::as_bool).unwrap_or(true);
                let with: HashSet<Uuid> = sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w JOIN work_states s ON s.work_id = w.root_id
                       WHERE w.kind = ?1 AND s.profile_id = ?2 AND s.listed IS NOT NULL"#,
                    kind,
                    profile
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect();
                if listed { with } else { self.universe().await?.difference(&with).copied().collect() }
            }
            Values::Language => {
                let track = if spec.name == "audio_language" { "audio" } else { "subtitle" };
                let values = serde_json::Value::from(crate::language::every_code(&strings)).to_string();
                let (libraries, rules) = (self.copies_in(), self.access.rules_json());
                sqlx::query_scalar!(
                    r#"SELECT w.id AS "id!: Uuid" FROM works w
                       WHERE w.kind = ?1 AND EXISTS (
                           SELECT 1 FROM works e JOIN visible_copies c ON c.work_id = e.id JOIN copy_parts p ON p.copy_id = c.id
                           JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                           WHERE (e.id = w.id OR (w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode'))
                             AND (?4 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?4)))
                             AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                             AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                             -- As `WorksQuery`'s filters: `pt` finds `pt-BR` (or `pt_BR`), and `yue`, `zh-yue`.
                             AND (EXISTS (SELECT 1 FROM file_tracks ft WHERE ft.file_id = f.id AND ft.kind = ?2
                                          AND (lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?3))
                                               OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1))
                                                   IN (SELECT value FROM json_each(?3))
                                               OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-')
                                                   + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-')))
                                                   IN (SELECT value FROM json_each(?3))))
                                  -- Or a subtitle file beside it, by the same.
                                  OR (?2 = 'subtitle' AND EXISTS (
                                          SELECT 1 FROM json_each(f.sidecars) b
                                          WHERE json_extract(b.value, '$.kind') = 'subtitle'
                                            AND (lower(json_extract(b.value, '$.language')) IN (SELECT value FROM json_each(?3))
                                                 OR lower(substr(json_extract(b.value, '$.language'), 1,
                                                        instr(json_extract(b.value, '$.language') || '-', '-') - 1))
                                                     IN (SELECT value FROM json_each(?3))
                                                 OR length(json_extract(b.value, '$.language')) > 3 AND lower(substr(json_extract(b.value, '$.language') || '-', 1, instr(json_extract(b.value, '$.language') || '-', '-')
                                                     + instr(substr(json_extract(b.value, '$.language') || '-',
                                                        instr(json_extract(b.value, '$.language') || '-', '-') + 1), '-')))
                                                     IN (SELECT value FROM json_each(?3)))))))"#,
                    kind,
                    track,
                    values,
                    libraries,
                    rules
                )
                .fetch_all(db)
                .await?
                .into_iter()
                .collect()
            }
            Values::Text | Values::Choice(_) => {
                let texts = self.texts(spec.name).await?;
                let wanted: Vec<String> = strings.iter().map(|s| crate::alike(s)).collect();
                let contains = matches!(condition.op.as_str(), "contains" | "not_contains");
                texts
                    .into_iter()
                    .filter(|(_, values)| {
                        values.iter().any(|v| {
                            let v = crate::alike(v);
                            if contains { wanted.iter().any(|w| v.contains(w)) } else { wanted.contains(&v) }
                        })
                    })
                    .map(|(id, _)| id)
                    .collect()
            }
            Values::Number { .. } => {
                let numbers = self.numbers(spec.name, None).await?;
                let n: Vec<f64> = condition.values.iter().filter_map(Value::as_f64).collect();
                let first = n.first().copied().unwrap_or_default();
                let keep = |v: f64| match condition.op.as_str() {
                    "is" | "is_not" => n.contains(&v),
                    "before" => v < first,
                    "after" => v > first,
                    "at_least" => v >= first,
                    "at_most" => v <= first,
                    "between" => n.len() == 2 && v >= n[0] && v <= n[1],
                    // `set` and `not_set`: any value.
                    _ => true,
                };
                numbers.into_iter().filter(|(_, v)| v.is_some_and(keep)).map(|(id, _)| id).collect()
            }
            Values::Date | Values::Moment => {
                // Days in the server's time zone, as Coming soon counts
                // them: "today" turns at its midnight.
                let zone = catalog.context.zone();
                let today = zone.day_at(catalog.context.now_ms());
                // As day numbers, inclusive.
                let (from, to) = match condition.op.as_str() {
                    "before" => (None, strings.first().and_then(|d| context::time::day_number(d)).map(|d| d - 1)),
                    "after" => (strings.first().and_then(|d| context::time::day_number(d)).map(|d| d + 1), None),
                    "between" => (
                        strings.first().and_then(|d| context::time::day_number(d)),
                        strings.get(1).and_then(|d| context::time::day_number(d)),
                    ),
                    _ => {
                        let n = condition.values.first().and_then(Value::as_i64).unwrap_or_default();
                        let back = days_back(n, condition.unit.as_deref().unwrap_or("days"));
                        match condition.op.as_str() {
                            "not_in_last" => (None, Some(today - back - 1)),
                            // One still to come isn't out.
                            _ => (Some(today - back), (spec.values == Values::Date).then_some(today)),
                        }
                    }
                };
                if spec.values == Values::Date {
                    let (from, to) = (from.map(context::time::date), to.map(context::time::date));
                    self.texts(spec.name)
                        .await?
                        .into_iter()
                        // Any of them: a show's episodes have one each.
                        .filter(|(_, v)| {
                            v.iter().any(|d| {
                                from.as_ref().is_none_or(|f| d.as_str() >= f.as_str())
                                    && to.as_ref().is_none_or(|t| d.as_str() <= t.as_str())
                            })
                        })
                        .map(|(id, _)| id)
                        .collect()
                } else {
                    // From the first moment of `from` to the last of `to`,
                    // there.
                    let from = from.map(|d| zone.at(context::time::date_of(d), 0));
                    let to = to.map(|d| zone.at(context::time::date_of(d + 1), 0) - 1);
                    // One never watched is one not watched lately. A work with
                    // no copy here (asked for, or its files gone) hasn't
                    // arrived, so it isn't one added long ago.
                    let undated = spec.name == "last_watched" && condition.op == "not_in_last";
                    self.numbers(spec.name, from.map(|f| f as f64))
                        .await?
                        .into_iter()
                        .filter(|(_, v)| {
                            v.map_or(undated, |v| {
                                from.is_none_or(|f| v >= f as f64) && to.is_none_or(|t| v <= t as f64)
                            })
                        })
                        .map(|(id, _)| id)
                        .collect()
                }
            }
        })
    }

    /// Each work of the kind with its words for `field`.
    async fn texts(&self, field: &str) -> Result<Vec<(Uuid, Vec<String>)>, CatalogError> {
        let db = self.catalog.db.read();
        // A show's episodes count only where the rule looks.
        let scope = self.libraries.as_deref().map(ids_json);
        let (libraries, rules) = (self.access.libraries_json(), self.access.rules_json());
        let copies_in = self.copies_in();
        let today = self.catalog.context.today();
        let rows = sqlx::query!(
            r#"WITH watch_shows AS (
                 -- The shows in the rule's scope, when it reads their watch state.
                 SELECT sh.id FROM works sh WHERE sh.kind = 'show' AND ?1 = 'show' AND ?2 IN ('watch_state')
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = sh.id
                               AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?3 AND k.show_id = x.id
      AND (k.libraries IS ?4 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?4 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?4)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?5 AND k.worked_out_on <= ?6
      AND (k.fresh_until IS NULL OR k.fresh_until > ?6)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?6) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MIN(c.part_of IS NULL) OR EXISTS (
               SELECT 1 FROM copies o WHERE o.work_id = w.id
                 AND o.part_of IS NULL
                 AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
             FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?3 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?3
    WHERE x.episodes IS NULL
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4))))
      AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))),
watch_live AS (
    -- Count both groups in one pass. When any numbered episode counts,
    -- even a NULL last watch comes from that group alone.
    SELECT show_id,
           CASE WHEN MAX(regular) THEN SUM(regular) ELSE SUM(counted) END AS episodes,
           CASE WHEN MAX(regular) THEN SUM(regular AND watched) ELSE SUM(counted AND watched) END AS episodes_watched,
           CASE WHEN MAX(regular) THEN SUM(regular AND file) ELSE SUM(counted AND file) END AS files,
           CASE WHEN MAX(regular) THEN SUM(regular AND file AND watched)
                ELSE SUM(counted AND file AND watched) END AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           CASE WHEN MAX(regular) THEN SUM(CASE WHEN regular AND file THEN times_watched ELSE 0 END)
                ELSE SUM(CASE WHEN counted AND file THEN times_watched ELSE 0 END) END AS times_watched,
           CASE WHEN MAX(regular) THEN MAX(last_watched) FILTER (WHERE regular)
                ELSE MAX(last_watched) FILTER (WHERE counted) END AS last_watched,
           CASE WHEN MAX(regular) THEN MAX(played) FILTER (WHERE regular)
                ELSE MAX(played) FILTER (WHERE counted) END AS last_played,
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM (SELECT *, counted AND numbered AS regular
          FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes))
    GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_lookup WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0)
               SELECT w.id AS "id!: Uuid",
                      CASE ?2
                        WHEN 'title' THEN w.title
                        WHEN 'content_rating' THEN COALESCE(w.content_rating,
                                                            (SELECT s.content_rating FROM works s WHERE s.id = w.root_id))
                        WHEN 'released' THEN COALESCE(w.date, CASE WHEN w.year IS NOT NULL
                                                                   THEN printf('%04d-01-01', w.year) END)
                        WHEN 'episode_released' THEN (
                            SELECT group_concat(e.date, char(10)) FROM works e
                            WHERE w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode' AND e.date IS NOT NULL
                              AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id AND v.copies > 0
                                          AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4)))
                                          AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))
                              AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))))
                        WHEN 'latest_episode' THEN CASE WHEN ?7 IS NULL OR EXISTS (
                            SELECT 1 FROM library_works v WHERE v.work_id = w.id
                              AND v.library_id IN (SELECT unhex(value) FROM json_each(?7))) THEN (
                            -- Its newest that's out, of those `episode_released` counts.
                            SELECT MAX(e.date) FROM works e INDEXED BY works_by_root_date
                            WHERE w.kind = 'show' AND e.root_id = w.id AND e.kind = 'episode' AND e.date <= ?6
                              AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id AND v.copies > 0
                                          AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4)))
                                          AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))
                              AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))) END
                        -- A show's: those of its episodes the profile sees.
                        WHEN 'edition' THEN CASE WHEN w.kind = 'show' THEN (
                            SELECT group_concat(lower(c.edition), char(10)) FROM works e JOIN visible_copies c ON c.work_id = e.id
                            WHERE e.root_id = w.id AND e.kind = 'episode' AND c.edition IS NOT NULL
                              AND (?8 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                   JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                                   AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?8))))
                              AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                              -- The episode, as `w` here for the rules' text, hiding the outer `w`.
                              AND (?5 IS NULL OR EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))))
                          ELSE (
                            SELECT group_concat(lower(c.edition), char(10)) FROM visible_copies c
                            WHERE c.work_id = w.id AND c.edition IS NOT NULL
                              AND (?8 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                   JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                                   AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?8))))
                              AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))) END
                        WHEN 'watch_state' THEN CASE WHEN w.kind = 'show' THEN
                            IFNULL((SELECT CASE WHEN ws.files > 0 AND ws.files_watched >= ws.files THEN 'watched'
                                                WHEN ws.files_watched > 0 OR ws.last_played IS NOT NULL
                                                  THEN 'in_progress'
                                                ELSE 'unwatched' END
                                    FROM watch ws WHERE ws.show_id = w.id), 'unwatched')
                          ELSE CASE WHEN IFNULL((SELECT st.watched FROM work_states st
                                                 WHERE st.profile_id = +?3 AND st.work_id = w.id), 0) = 1 THEN 'watched'
                                    WHEN EXISTS (SELECT 1 FROM progress pr WHERE pr.profile_id = +?3
                                                 AND pr.work_id = w.id) THEN 'in_progress'
                                    ELSE 'unwatched' END END
                      END AS "value?: String"
               FROM works w WHERE w.kind = +?1"#,
            self.kind,
            field,
            self.profile,
            libraries,
            rules,
            today,
            scope,
            copies_in
        )
        .fetch_all(db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.id, r.value.map(|v| v.split('\n').map(str::to_owned).collect()).unwrap_or_default()))
            .collect())
    }

    /// Each work of the kind with its number for `field`: moments in
    /// milliseconds, durations in minutes. One under `from`, when only those
    /// from it on are kept, may be more than it is.
    async fn numbers(&mut self, field: &str, from: Option<f64>) -> Result<Vec<(Uuid, Option<f64>)>, CatalogError> {
        let db = self.catalog.db.read();
        let (libraries, rules) = (self.access.libraries_json(), self.access.rules_json());
        let copies_in = self.copies_in();
        let today = self.catalog.context.today();
        let scope = self.libraries.as_deref().map(ids_json);
        let rows = sqlx::query!(
            r#"WITH watch_shows AS (
                 -- The shows in the rule's scope, when it reads their watch state.
                 SELECT sh.id FROM works sh WHERE sh.kind = 'show' AND ?1 = 'show' AND ?2 IN ('times_watched', 'last_watched')
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = sh.id
                               AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?3 AND k.show_id = x.id
      AND (k.libraries IS ?4 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?4 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?4)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?5 AND k.worked_out_on <= ?6
      AND (k.fresh_until IS NULL OR k.fresh_until > ?6)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?6) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MIN(c.part_of IS NULL) OR EXISTS (
               SELECT 1 FROM copies o WHERE o.work_id = w.id
                 AND o.part_of IS NULL
                 AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
             FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?3 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?3
    WHERE x.episodes IS NULL
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4))))
      AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))),
watch_live AS (
    -- Count both groups in one pass. When any numbered episode counts,
    -- even a NULL last watch comes from that group alone.
    SELECT show_id,
           CASE WHEN MAX(regular) THEN SUM(regular) ELSE SUM(counted) END AS episodes,
           CASE WHEN MAX(regular) THEN SUM(regular AND watched) ELSE SUM(counted AND watched) END AS episodes_watched,
           CASE WHEN MAX(regular) THEN SUM(regular AND file) ELSE SUM(counted AND file) END AS files,
           CASE WHEN MAX(regular) THEN SUM(regular AND file AND watched)
                ELSE SUM(counted AND file AND watched) END AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           CASE WHEN MAX(regular) THEN SUM(CASE WHEN regular AND file THEN times_watched ELSE 0 END)
                ELSE SUM(CASE WHEN counted AND file THEN times_watched ELSE 0 END) END AS times_watched,
           CASE WHEN MAX(regular) THEN MAX(last_watched) FILTER (WHERE regular)
                ELSE MAX(last_watched) FILTER (WHERE counted) END AS last_watched,
           CASE WHEN MAX(regular) THEN MAX(played) FILTER (WHERE regular)
                ELSE MAX(played) FILTER (WHERE counted) END AS last_played,
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM (SELECT *, counted AND numbered AS regular
          FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes))
    GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_lookup WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0)
               SELECT w.id AS "id!: Uuid",
                      CAST(CASE ?2
                        WHEN 'year' THEN w.year
                        WHEN 'decade' THEN (w.year / 10) * 10
                        WHEN 'critic_rating' THEN w.critic_rating
                        WHEN 'audience_rating' THEN w.audience_rating
                        WHEN 'audience_votes' THEN w.audience_votes
                        WHEN 'duration' THEN COALESCE((SELECT MAX(c.duration) FROM visible_copies c WHERE c.work_id = w.id
                                                                AND (?8 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                                                     JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                                                                     AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?8))))
                                                                AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))),
                                                      w.runtime) / 60000.0
                        WHEN 'added' THEN (SELECT MAX(v.added) FROM library_works v WHERE v.work_id = w.id
                                             AND (?4 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?4)))
                                             AND (?7 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?7))))
                        WHEN 'times_watched' THEN CASE WHEN w.kind = 'show'
                          THEN IFNULL((SELECT ws.times_watched FROM watch ws WHERE ws.show_id = w.id), 0)
                          ELSE (SELECT IFNULL(SUM(st.times_watched), 0) FROM work_states st
                                WHERE st.profile_id = +?3 AND st.work_id = w.id) END
                        WHEN 'last_watched' THEN CASE WHEN w.kind = 'show'
                          THEN (SELECT NULLIF(max(IFNULL(ws.last_watched, 0), IFNULL(ws.last_played, 0)), 0)
                                FROM watch ws WHERE ws.show_id = w.id)
                          ELSE NULLIF(max((SELECT IFNULL(MAX(st.last_watched), 0) FROM work_states st
                                           WHERE st.profile_id = +?3 AND st.work_id = w.id),
                                          (SELECT IFNULL(MAX(pr.updated), 0) FROM progress pr
                                           WHERE pr.profile_id = +?3 AND pr.work_id = w.id)), 0) END
                        WHEN 'my_rating' THEN (SELECT st.rating FROM work_states st
                                               WHERE st.profile_id = +?3 AND st.work_id = w.id)
                      END AS REAL) AS "value?: f64"
               FROM works w WHERE w.kind = +?1"#,
            self.kind,
            field,
            self.profile,
            libraries,
            rules,
            today,
            scope,
            copies_in
        )
        .fetch_all(db)
        .await?;
        let mut found: Vec<(Uuid, Option<f64>)> = rows.into_iter().map(|r| (r.id, r.value)).collect();
        if field == "added" && self.dated_by_episodes() {
            // A show's own row is never earlier than its newest episode
            // seen, so one it keeps out stays out.
            let near = |value: &Option<f64>| value.is_some_and(|v| from.is_none_or(|from| v >= from));
            self.read_arrived(found.iter().filter(|(_, value)| near(value)).map(|(show, _)| *show)).await?;
            for (show, value) in &mut found {
                if let Some(added) = self.arrived.get(show) {
                    *value = added.map(|added| added as f64);
                }
            }
        }
        Ok(found)
    }
}
