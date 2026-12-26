//! Which episodes of a double file (one file holding two episodes or more)
//! are listed on their own ([catalog.md](../../../specs/catalog.md#copies)).
//!
//! The first episode's copy holds the file, and each other's names it in
//! `copies.part_of`. One of those others is in its first's row, unless it
//! has a file of its own too. Which it is goes by the copies the profile
//! sees: those in its libraries whose files aren't gone, and where its
//! limits allow every episode in the file ([`crate::FILE_SQL`]). So a
//! season's list, Next up, a query of works, a rule and the watch counts
//! have the same episodes for one profile, whichever library is browsed.
//!
//! Whether a file is gone is read from the copy's own parts, by the rule of
//! the `hidden_copies` view. The view lists every gone file first, which is
//! slow to do again for each show in Continue Watching when a large folder
//! has gone.
//!
//! SQLx checks each query as it's written, so every query that asks has the
//! text here ([`OWN_FILE_SQL`], [`FOLLOWS_SQL`]), and tests compare them.
//!
//! What plays goes by the file, not the lists: an episode with a file of its
//! own is on its own in a list, and still plays with the double file.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// Whether the episode `w` has a file of its own, or is the first in one, for
/// access whose libraries are the parameter `?L` and rules `?R`. Only for an
/// episode those rules allow with a copy in one of those libraries (its
/// `library_works` row), which the query checks: with no copy in another's
/// file, that one is its own, so only a double file's copies are looked at one
/// by one.
pub const OWN_FILE_SQL: &str = r#"(SELECT MIN(c.part_of IS NULL) OR EXISTS (
    SELECT 1 FROM copies o WHERE o.work_id = w.id
      AND o.part_of IS NULL
      AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
      AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
           AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
           FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
           WHERE p.copy_id = o.id))
  FROM copies c WHERE c.work_id = w.id)"#;

/// The episode whose row `w` is in, when it has no file of its own
/// ([`OWN_FILE_SQL`]): the first in its file, for access whose libraries are
/// the parameter `?L` and rules `?R`; NULL otherwise. Of several files, the
/// first to arrive. An episode with no copy in another's file is
/// passed over by the index alone.
pub const FOLLOWS_SQL: &str = r#"(SELECT m.work_id
  FROM copies f JOIN copies m ON m.id = f.part_of
  WHERE f.work_id = w.id AND f.part_of IS NOT NULL
    AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = f.part_of OR y.part_of = IFNULL(f.part_of, f.id))
      AND EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
    AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
         AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
         FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
         WHERE p.copy_id = f.id)
    AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id
         AND o.part_of IS NULL
         AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
              AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
              WHERE p.copy_id = o.id))
  ORDER BY m.added, m.id LIMIT 1)"#;

/// The files with several episodes, to check in memory what a profile sees
/// as [`crate::RULES_SQL`] and [`crate::FILE_SQL`] do in a query: where the
/// same episodes are checked for many profiles, or kept.
#[derive(Debug, Default)]
pub(crate) struct Files {
    /// Of each episode in one, its copies, the first of its rows first.
    copies: HashMap<Uuid, Vec<HeldCopy>>,
    /// The episodes in each.
    episodes: HashMap<Uuid, Vec<Uuid>>,
}

/// A copy of an episode in a file with others: that file's, or its own.
#[derive(Debug)]
pub(crate) struct HeldCopy {
    /// The copy that holds the file.
    pub(crate) file: Uuid,
    /// The episode that copy is of, when it isn't this one.
    first: Option<Uuid>,
    /// None for a copy without files.
    pub(crate) library: Option<Uuid>,
    /// It isn't hidden as gone.
    pub(crate) here: bool,
}

impl Files {
    /// The files `works` are in with others; every one there is for `None`.
    pub(crate) async fn read(conn: &mut sqlx::SqliteConnection, works: Option<&[Uuid]>) -> Result<Self, sqlx::Error> {
        let works = works.map(crate::ids_json);
        let rows = sqlx::query!(
            r#"WITH several AS MATERIALIZED (
                 SELECT y.part_of AS id FROM copies y WHERE ?1 IS NULL AND y.part_of IS NOT NULL
                 UNION
                 SELECT IFNULL(c.part_of, c.id) FROM json_each(?1) x CROSS JOIN copies c ON c.work_id = unhex(x.value)
                 WHERE c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)),
               episodes AS MATERIALIZED (
                 SELECT c.work_id AS id FROM several s CROSS JOIN copies c ON c.id = s.id
                 UNION
                 SELECT c.work_id FROM several s CROSS JOIN copies c ON c.part_of = s.id)
               SELECT c.work_id AS "work!: Uuid", IFNULL(c.part_of, c.id) AS "file!: Uuid", m.work_id AS "first?: Uuid",
                      (SELECT MIN(l.library_id) FROM copy_parts p JOIN files f ON f.id = p.file_id
                       JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id) AS "library?: Uuid",
                      (SELECT IFNULL(MIN(f.missing_since IS NULL OR f.drive_id IS NOT NULL OR l.holding <> 0), 1)
                       FROM copy_parts p JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                       WHERE p.copy_id = c.id) AS "here!: bool"
               FROM episodes e CROSS JOIN copies c ON c.work_id = e.id LEFT JOIN copies m ON m.id = c.part_of
               ORDER BY m.added, m.id"#,
            works
        )
        .fetch_all(conn)
        .await?;
        let mut files = Self::default();
        for r in rows {
            files.episodes.entry(r.file).or_default().push(r.work);
            let copy = HeldCopy { file: r.file, first: r.first, library: r.library, here: r.here };
            files.copies.entry(r.work).or_default().push(copy);
        }
        Ok(files)
    }

    /// The episodes in a file with others.
    pub(crate) fn episodes(&self) -> impl Iterator<Item = Uuid> {
        self.copies.keys().copied()
    }

    /// `work`'s copies; none when it's in no file with others.
    pub(crate) fn copies(&self, work: Uuid) -> &[HeldCopy] {
        self.copies.get(&work).map_or(&[], Vec::as_slice)
    }

    /// The other episodes in the file of `work`'s copy.
    pub(crate) fn others(&self, work: Uuid, copy: &HeldCopy) -> impl Iterator<Item = Uuid> {
        self.episodes.get(&copy.file).into_iter().flatten().copied().filter(move |other| *other != work)
    }

    /// `work`'s copies in the libraries the profile sees, each with whether
    /// its file is seen: every episode in it is in `allowed`, those its
    /// rules let through.
    fn seen<'a>(
        &'a self,
        access: &'a Access,
        allowed: &'a HashSet<Uuid>,
        work: Uuid,
    ) -> impl Iterator<Item = (&'a HeldCopy, bool)> {
        self.copies(work)
            .iter()
            .filter(|c| c.library.is_none_or(|library| access.files_in(library)))
            .map(move |c| (c, self.others(work, c).all(|other| allowed.contains(&other))))
    }

    /// Whether `access`, whose rules let `allowed` through, `work` among
    /// them, sees it by its files.
    pub(crate) fn sees(&self, access: &Access, allowed: &HashSet<Uuid>, work: Uuid) -> bool {
        seen_by_its_files(self.seen(access, allowed, work).map(|(copy, seen)| (seen, copy.here)))
    }

    /// The episode whose row `work` is in, as [`FOLLOWS_SQL`] finds it.
    pub(crate) fn follows(&self, access: &Access, allowed: &HashSet<Uuid>, work: Uuid) -> Option<Uuid> {
        let mut row = None;
        for (copy, seen) in self.seen(access, allowed, work) {
            // A copy without files is in no library, so only for every one.
            let listed = copy.library.map_or(access.libraries().is_none(), |library| access.sees_library(library));
            if !seen || !copy.here || !listed {
                continue;
            }
            // A file of its own: it's its own row.
            row = row.or(Some(copy.first?));
        }
        row
    }
}

/// Whether an episode is seen by its files, each whether it's seen and
/// whether it's here, not gone: hidden with one that isn't seen, unless one
/// that is, is here.
pub fn seen_by_its_files(files: impl Iterator<Item = (bool, bool)>) -> bool {
    let (mut hidden, mut here) = (false, false);
    for (seen, is_here) in files {
        hidden |= !seen;
        here |= seen && is_here;
    }
    !hidden || here
}

impl Catalog {
    /// The works that play with each of `works` whichever of its copies
    /// `access` sees plays: those every one of them has in its file. An
    /// episode in a double file and in a file of its own has none, as which
    /// of the two plays isn't known. Works that play alone are left out.
    pub async fn always_play_with(
        &self,
        access: &Access,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, Vec<Uuid>>, CatalogError> {
        let (works, libraries, rules) = (crate::ids_json(works), access.libraries_json(), access.rules_json());
        let mut with: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for row in sqlx::query!(
            r#"WITH seen AS MATERIALIZED (
                 SELECT c.work_id, c.id, COALESCE(c.part_of, c.id) AS file,
                        COUNT(*) OVER (PARTITION BY c.work_id) AS copies
                 FROM (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)) a
                 CROSS JOIN visible_copies c ON c.work_id = a.id
                 WHERE (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                        JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                        AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                   AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))))
               SELECT s.work_id AS "work!: Uuid", b.work_id AS "with!: Uuid"
               FROM seen s CROSS JOIN copies b ON b.id = s.file OR b.part_of = s.file
               WHERE b.work_id <> s.work_id GROUP BY s.work_id, b.work_id
               HAVING COUNT(DISTINCT s.id) = s.copies"#,
            works,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        {
            with.entry(row.work).or_default().push(row.with);
        }
        Ok(with)
    }

    /// The copies `access` gets of each of `works` that's an episode in a
    /// file with others, and how many of them play now: those in its
    /// libraries whose file its rules allow whole ([`crate::FILE_SQL`]).
    /// Others' are as `library_works` counts them, as are all of them for
    /// access without rules, for which this has none.
    pub(crate) async fn copies_seen(
        &self,
        access: &Access,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, (i64, i64)>, CatalogError> {
        let Some(rules) = access.rules_json().filter(|_| !works.is_empty()) else { return Ok(HashMap::new()) };
        let (works, libraries, rules) = (crate::ids_json(works), access.libraries_json(), Some(rules));
        Ok(sqlx::query!(
            r#"WITH several AS MATERIALIZED (
                 -- Each once, though it's asked for twice: its copies are counted.
                 SELECT DISTINCT w.id FROM json_each(?1) x CROSS JOIN works w ON w.id = unhex(x.value)
                 WHERE w.kind = 'episode'
                   AND EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                               AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))),
               per_copy AS MATERIALIZED (
                 -- As a work's availability is worked out (scanned.rs).
                 SELECT c.work_id,
                        CASE WHEN c.origin = 'scanned' AND COUNT(*) > 1
                                  AND (MIN(p.position) <> 1 OR MAX(p.position) <> COUNT(*)) THEN 0
                             ELSE MIN(f.missing_since IS NULL AND l.reachable = 1) END AS ok
                 FROM several s CROSS JOIN visible_copies c ON c.work_id = s.id JOIN copy_parts p ON p.copy_id = c.id
                 JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                 WHERE (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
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
                 GROUP BY c.id, l.library_id)
               SELECT s.id AS "work!: Uuid", COUNT(p.work_id) AS "copies!: i64", IFNULL(SUM(p.ok), 0) AS "reachable!: i64"
               FROM several s LEFT JOIN per_copy p ON p.work_id = s.id GROUP BY s.id"#,
            works,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.work, (r.copies, r.reachable)))
        .collect())
    }

    /// The episodes, of `shows` or of every show, that play, but by no copy
    /// `access` gets ([`Self::copies_seen`]): their file with others is
    /// hidden from it, and theirs elsewhere is away or, with `library`, in
    /// another than that. What goes by an episode's `library_works.reachable`
    /// leaves them out: with `library`, what goes by its row for that alone
    /// (rather than with `access` narrowed to it). None for access without
    /// rules.
    pub(crate) async fn silent_episodes(
        &self,
        access: &Access,
        shows: Option<&[Uuid]>,
        library: Option<Uuid>,
    ) -> Result<Vec<Uuid>, CatalogError> {
        if access.rules().is_empty() {
            return Ok(Vec::new());
        }
        // Few are in a file with others and have a copy that's away. Of some
        // shows, from their episodes, any with a copy away (what's asked next
        // is only of those in a file with others); of all, from the files
        // with others: each reads far less than the other would.
        let maybe = match shows {
            Some(shows) => {
                let shows = crate::ids_json(shows);
                sqlx::query_scalar!(
                    r#"SELECT v.work_id AS "work!: Uuid" FROM (SELECT unhex(value) AS id FROM json_each(?1)) s
                       CROSS JOIN libraries b CROSS JOIN library_works v INDEXED BY library_works_by_root
                         ON v.library_id = b.id AND v.root_id = s.id AND v.kind = 'episode'
                       WHERE (?2 IS NULL OR v.library_id = ?2) GROUP BY v.work_id
                       HAVING SUM(v.reachable) > 0 AND (?2 IS NOT NULL OR SUM(v.copies) > SUM(v.reachable))"#,
                    shows,
                    library
                )
                .fetch_all(self.db.read())
                .await?
            }
            None => {
                sqlx::query_scalar!(
                    r#"SELECT f.work_id AS "work!: Uuid" FROM (
                           SELECT c.work_id FROM copies c WHERE c.part_of IS NOT NULL
                           UNION SELECT c.work_id FROM copies p CROSS JOIN copies c ON c.id = p.part_of
                                 WHERE p.part_of IS NOT NULL) f
                       WHERE (SELECT SUM(v.reachable) > 0 AND (?1 IS NOT NULL OR SUM(v.copies) > SUM(v.reachable))
                              FROM library_works v
                              WHERE v.work_id = f.work_id AND (?1 IS NULL OR v.library_id = ?1))"#,
                    library
                )
                .fetch_all(self.db.read())
                .await?
            }
        };
        let within = library.map(|library| access.narrowed(vec![library]));
        let seen = self.copies_seen(within.as_ref().unwrap_or(access), &maybe).await?;
        Ok(seen.into_iter().filter(|(_, (_, plays))| *plays == 0).map(|(id, _)| id).collect())
    }

    /// The other works in `copy`'s file ([`in_file_of`]).
    pub async fn in_file_of(&self, copy: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(in_file_of(self.db.read(), copy).await?)
    }
}

/// The other works in `copy`'s file, a double file's other episodes: they
/// play as it plays, so a queue passes over them, and they're watched once
/// it's finished.
pub(crate) async fn in_file_of(
    db: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    copy: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT DISTINCT b.work_id AS "work!: Uuid" FROM copies a
           CROSS JOIN copies b ON b.id = COALESCE(a.part_of, a.id) OR b.part_of = COALESCE(a.part_of, a.id)
           WHERE a.id = ?1 AND b.work_id <> a.work_id"#,
        copy
    )
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_copies::{alike, sources, squashed};

    const FOLLOWS: &str = "(SELECT m.work_id FROM copies f JOIN copies m ON m.id = f.part_of WHERE f.work_id = w.id";

    /// Every query has [`OWN_FILE_SQL`] or [`FOLLOWS_SQL`] as it's here, and
    /// asks of nothing but the copies the profile sees.
    #[test]
    fn every_query_goes_by_the_copies_a_profile_sees() {
        let mut found = [0, 0];
        let sources: Vec<_> = sources().into_iter().filter(|(name, _)| name != "double_files.rs").collect();
        let pieces = [(OWN_FILE_SQL, "(SELECT MIN(c.part_of IS NULL)"), (FOLLOWS_SQL, FOLLOWS)];
        for (name, source) in &sources {
            let source = squashed(source);
            for ((piece, start), found) in pieces.iter().zip(&mut found) {
                let piece = squashed(piece);
                for (at, _) in source.match_indices(start) {
                    // The watch states' own text names its libraries by letter too.
                    let same = source[at..].starts_with(&piece) || alike(&piece, &source[at..]).is_some();
                    assert!(same, "a query in {name} differs from the text here: {start}");
                    *found += 1;
                }
            }
            for any in
                ["(SELECT 1 FROM copies c WHERE c.work_id = w.id AND c.part_of IS NULL", "MAX(c.part_of IS NULL)"]
            {
                assert!(!source.contains(any), "a query in {name} goes by copies the profile may not see: {any}");
            }
            assert_eq!(
                source.matches(r#"AS "follows?: Uuid""#).count(),
                source.matches(pieces[1].1).count(),
                "a query in {name} finds the episode another follows its own way"
            );
        }
        // The watch states' text and its six queries, two lists of works,
        // the filters, a season's watch state and a rule's library; and an
        // episode's three lists and those a search found.
        assert_eq!(found, [12, 4]);
    }
}
