//! What browsing reads (catalog.md#home-and-rows): a library's works by
//! when they arrived, for its Recently Added; works by id, for rows made
//! of them (Continue Watching); and the libraries a work is in, for its
//! page. Each reads only what the profile's [`Access`] sees
//! (catalog.md#access), and counts a work's copies in the libraries it
//! sees.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, Library, LibraryOf, WorkSummary};

/// What changed in a library ([`Catalog::library_changes`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryChanges {
    /// New to it.
    pub added: Vec<Uuid>,
    /// Changed, or with a copy that changed.
    pub updated: Vec<Uuid>,
    /// Whether more changed than are listed.
    pub more: bool,
    /// Whether something changed that isn't listed: a movie, show, season
    /// or episode left it or lost a copy there (what left isn't kept), one
    /// that `access` doesn't see changed (it may have just been hidden), or
    /// a collection of it changed or went.
    pub unlisted: bool,
}

impl LibraryChanges {
    /// Whether nothing changed in it.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && !self.more && !self.unlisted
    }
}

/// A movie or a show's newest playable arrival, and the library it arrived in.
#[derive(Clone)]
pub struct HomeArrival {
    pub work: Uuid,
    pub library: Uuid,
    pub season: Option<i64>,
}

impl Catalog {
    /// `library`'s top-level works (movies, shows…) that `access` sees,
    /// the latest to arrive first: the built-in Recently Added's rule.
    /// Works without an arrival (wanted, never copied in) aren't among
    /// them.
    pub async fn recently_added(
        &self,
        access: &Access,
        library: Uuid,
        limit: u32,
    ) -> Result<Vec<WorkSummary>, CatalogError> {
        let limit = i64::from(limit);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let mut works = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year,
                      (SELECT IFNULL(SUM(v.copies), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "copies!: i64",
                      (SELECT IFNULL(SUM(v.reachable), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "reachable!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.added IS NOT NULL
                 AND (?3 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                 AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY lw.added DESC, w.id DESC LIMIT ?2"#,
            library,
            limit,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| WorkSummary {
            id: r.id,
            kind: r.kind,
            title: r.title,
            sort_title: r.sort_title,
            year: r.year,
            copies: r.copies,
            reachable: r.reachable,
        })
        .collect::<Vec<_>>();
        self.shows_as_seen(access, works.iter_mut()).await?;
        Ok(works)
    }

    /// The latest playable movie and episode arrivals, with at most one
    /// entry per show or movie and the library of its latest eligible copy.
    ///
    /// Only the movies and shows the profile may see, with a copy that
    /// plays, that came in last are looked at, by their top-level rows (a
    /// show's `added` is its newest episode's), so Home doesn't sort every
    /// episode it can reach on each load. A show whose newest episode can't
    /// play, hasn't aired or isn't allowed is ranked by an older one that
    /// is, and may fall behind one past the candidates.
    pub async fn home_arrivals(&self, access: &Access, limit: u32) -> Result<Vec<HomeArrival>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let today = self.context.today();
        let rows = sqlx::query_as::<_, (Uuid, Uuid, Option<i64>)>(
            r#"WITH candidates AS (
                   -- The latest top-level rows, newest first, from
                   -- `library_works_arrivals`: read until there are enough,
                   -- not every movie and show grouped and sorted. A work has
                   -- a row in each library it's in, so as many rows as there
                   -- are libraries it sees are read for each candidate.
                   SELECT root FROM (SELECT w.id AS root, lw.added FROM library_works lw JOIN works w ON w.id = lw.work_id
                   WHERE lw.parent_id IS NULL AND lw.kind IN ('movie', 'show') AND lw.added IS NOT NULL
                     AND lw.reachable > 0
                     AND (?1 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?1)))
                     AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
                   ORDER BY lw.added DESC, lw.work_id DESC
                   LIMIT ?5 * MAX(1, (SELECT COUNT(*) FROM libraries l
                                        WHERE ?1 IS NULL OR l.id IN (SELECT unhex(value) FROM json_each(?1)))))
                   GROUP BY root ORDER BY MAX(added) DESC, root DESC LIMIT ?5
               ), arrivals AS (
                   SELECT c.root AS work, lw.library_id AS library, season."index" AS season, lw.added,
                          ROW_NUMBER() OVER (
                              PARTITION BY c.root
                              ORDER BY lw.added DESC, season."index" DESC, w."index" DESC, lw.library_id
                          ) AS rank
                   -- In this order: from the few candidates, not every episode.
                   FROM candidates c CROSS JOIN libraries l
                   CROSS JOIN library_works lw ON lw.library_id = l.id AND lw.root_id = c.root
                   CROSS JOIN works w ON w.id = lw.work_id
                   LEFT JOIN works season ON w.kind = 'episode' AND season.id = w.parent_id
                   WHERE w.kind IN ('movie', 'episode') AND lw.reachable > 0 AND lw.added IS NOT NULL
                     AND (w.kind <> 'episode' OR w.date IS NULL OR w.date <= ?3)
                     AND (?1 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?1)))
                     AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               )
               SELECT work, library, season FROM arrivals WHERE rank = 1
               ORDER BY added DESC, work DESC LIMIT ?4"#,
        )
        .bind(libraries)
        .bind(rules)
        .bind(today)
        .bind(i64::from(limit))
        .bind(i64::from(limit) * 4)
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|(work, library, season)| HomeArrival { work, library, season }).collect())
    }

    /// Each of `works` that's there and that `access` sees, with its
    /// copies in the libraries it sees and how many of them play now.
    pub async fn work_summaries(
        &self,
        access: &Access,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, WorkSummary>, CatalogError> {
        let wanted = crate::ids_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let mut found: HashMap<Uuid, WorkSummary> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year,
                      IFNULL(SUM(lw.copies), 0) AS "copies!: i64", IFNULL(SUM(lw.reachable), 0) AS "reachable!: i64"
               FROM works w LEFT JOIN library_works lw ON lw.work_id = w.id
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               GROUP BY w.id
               HAVING ?2 IS NULL OR COUNT(lw.work_id) > 0"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| {
            let summary = WorkSummary {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                copies: r.copies,
                reachable: r.reachable,
            };
            (r.id, summary)
        })
        .collect();
        self.shows_as_seen(access, found.values_mut()).await?;
        Ok(found)
    }

    /// Counts the shows among `works` again by the episodes `access`'s
    /// rules let through: a label on a season or an episode hides it, so a
    /// show's episodes here, and whether one plays, are of those it sees.
    /// Nothing to do without rules.
    pub(crate) async fn shows_as_seen(
        &self,
        access: &Access,
        works: impl Iterator<Item = &mut WorkSummary>,
    ) -> Result<(), CatalogError> {
        let Some(rules) = access.rules_json() else { return Ok(()) };
        let mut shows: Vec<&mut WorkSummary> = works.filter(|w| w.kind == "show").collect();
        if shows.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = shows.iter().map(|w| w.id).collect();
        let (wanted, libraries) = (crate::ids_json(&ids), access.libraries_json());
        let rules = Some(rules);
        let counts: HashMap<Uuid, (i64, i64)> = sqlx::query!(
            r#"SELECT v.root_id AS "show!: Uuid", SUM(v.copies > 0) AS "copies!: i64",
                      SUM(v.reachable > 0) AS "reachable!: i64"
               FROM library_works v JOIN works w ON w.id = v.work_id
               WHERE v.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND v.kind = 'episode'
                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               GROUP BY v.root_id"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.show, (r.copies, r.reachable)))
        .collect();
        for show in &mut shows {
            let (copies, reachable) = counts.get(&show.id).copied().unwrap_or((0, 0));
            show.copies = copies;
            show.reachable = reachable;
        }
        Ok(())
    }

    /// The libraries `work` is in that `access` sees, in the shared order,
    /// each with its language.
    pub async fn libraries_of(&self, access: &Access, work: Uuid) -> Result<Vec<LibraryOf>, CatalogError> {
        let libraries = access.libraries_json();
        Ok(sqlx::query!(
            r#"SELECT b.id AS "id!: Uuid", b.name, b.kind, b.language FROM library_works lw JOIN libraries b ON b.id = lw.library_id
               WHERE lw.work_id = ?1 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               ORDER BY b.position, b.name"#,
            work,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|row| LibraryOf { id: row.id, name: row.name, kind: row.kind, language: row.language })
        .collect())
    }

    /// The libraries `work`, its parent or its root (an episode's season
    /// and show) is in: where a change to the ratings or labels it's seen
    /// by may be written.
    pub async fn libraries_seen_by(&self, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT lw.library_id AS "id!: Uuid" FROM library_works lw
               WHERE lw.work_id = ?1
                  OR lw.work_id IN (SELECT w.parent_id FROM works w WHERE w.id = ?1 AND w.parent_id IS NOT NULL)
                  OR lw.work_id IN (SELECT w.root_id FROM works w WHERE w.id = ?1)"#,
            work
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The catalog's change counter now (catalog.md#changes): what
    /// [`Catalog::library_changes`] counts from.
    pub async fn change_number(&self) -> Result<i64, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT value AS "value!: i64" FROM catalog_seq WHERE id = 1"#)
            .fetch_optional(self.db.read())
            .await?
            .unwrap_or(0))
    }

    /// The movies, shows, seasons and episodes in `library` that `access`
    /// sees and that changed after change `since` (they, or a copy of
    /// theirs), the latest first, `at_most` of them: those that first had a
    /// copy here after it (a show or a season: its first episode here) are
    /// added, the rest updated, both by the change counter, so a write
    /// begun before `since` was read but made after is told as it is.
    /// What left the library isn't kept, so isn't among them; `unlisted`
    /// says whether anything left it, or lost a copy there, or changed there
    /// without `access` seeing it, as what an edited rating or label just hid,
    /// or a collection of it changed or went, after `since`.
    /// `more` says whether more changed.
    pub async fn library_changes(
        &self,
        access: &Access,
        library: Uuid,
        since: i64,
        at_most: u32,
    ) -> Result<LibraryChanges, CatalogError> {
        let rules = access.rules_json();
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", IFNULL(v.added_seq > ?2, 0) AS "added!: bool"
               FROM library_works v JOIN works w ON w.id = v.work_id
               WHERE v.library_id = ?1 AND w.kind IN ('movie', 'show', 'season', 'episode')
                 AND (w.seq > ?2 OR v.added_seq > ?2
                      OR EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id AND c.seq > ?2))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY w.seq DESC, w.id
               LIMIT ?4"#,
            library,
            since,
            rules,
            // One more, to know whether there are more.
            i64::from(at_most) + 1
        )
        .fetch_all(self.db.read())
        .await?;
        // From the works changed, by their index: planned otherwise, it reads the whole library.
        let unlisted = sqlx::query_scalar!(
            r#"SELECT (l.removed_seq > ?2
                       OR EXISTS (SELECT 1 FROM collections c WHERE c.library_id = l.id AND c.seq > ?2)
                       OR (?3 IS NOT NULL AND EXISTS (
                           SELECT 1 FROM works w INDEXED BY works_by_seq
                           CROSS JOIN library_works v ON v.work_id = w.id
                           WHERE v.library_id = l.id AND w.kind IN ('movie', 'show', 'season', 'episode')
                             AND w.seq > ?2
                             AND NOT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))))
                      AS "unlisted!: bool"
               FROM libraries l WHERE l.id = ?1"#,
            library,
            since,
            rules
        )
        .fetch_optional(self.db.read())
        .await?;
        let mut changes = LibraryChanges { unlisted: unlisted.unwrap_or(false), ..LibraryChanges::default() };
        let listed = usize::try_from(at_most).unwrap_or(usize::MAX);
        changes.more = rows.len() > listed;
        for row in rows.into_iter().take(listed) {
            if row.added { changes.added.push(row.id) } else { changes.updated.push(row.id) }
        }
        Ok(changes)
    }

    /// The libraries `access` sees, in the shared order.
    pub async fn libraries_seen(&self, access: &Access) -> Result<Vec<Library>, CatalogError> {
        Ok(self.libraries().await?.into_iter().filter(|l| access.sees_library(l.id)).collect())
    }
}
