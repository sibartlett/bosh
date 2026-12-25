//! Which episodes of a double file (one file holding two episodes or more)
//! are listed on their own ([catalog.md](../../../specs/catalog.md#copies)).
//!
//! The first episode's copy holds the file, and each other's names it in
//! `copies.part_of`. One of those others is in its first's row, unless it
//! has a file of its own too. Which it is goes by the copies the profile
//! sees: those in its libraries whose files aren't gone. And by the
//! episodes it sees: where its limits hide the file's first, the next they
//! allow is the first of the file for that profile, on its own in every
//! list, with the rest in its row. So a season's list, Next up, a query of
//! works, a rule and the watch counts have the same episodes for one
//! profile, whichever library is browsed.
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

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// Whether the episode `w` has a file of its own, or is the first in one that
/// its limits let through, for access whose libraries are the parameter `?L`
/// and rules `?R`. Only for an episode those rules allow with a copy in one of
/// those libraries (its `library_works` row), which the query checks: with no
/// copy in another's file, that one is its own, so only a double file's copies
/// are looked at one by one, and its other episodes only for limits. They're
/// in the order a scan has them ([`crate::Catalog::add_copy`]'s).
pub const OWN_FILE_SQL: &str = r#"(SELECT MIN(c.part_of IS NULL) OR EXISTS (
    SELECT 1 FROM copies o WHERE o.work_id = w.id
      AND (o.part_of IS NULL OR (?R IS NOT NULL AND o.work_id = (
          SELECT w.id FROM copies y CROSS JOIN works w ON w.id = y.work_id
          WHERE (y.id = o.part_of OR y.part_of = o.part_of)
            AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
          ORDER BY y.part_of IS NOT NULL, (SELECT s."index" FROM works s WHERE s.id = w.parent_id), w."index", w.id
          LIMIT 1)))
      AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
           AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
           FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
           WHERE p.copy_id = o.id))
  FROM copies c WHERE c.work_id = w.id)"#;

/// The episode whose row `w` is in, when it has no file of its own
/// ([`OWN_FILE_SQL`]): the first its file has that the rules `?R` allow, for
/// access whose libraries are the parameter `?L`; NULL otherwise. Of several
/// files, the first to arrive. An episode with no copy in another's file is
/// passed over by the index alone.
pub const FOLLOWS_SQL: &str = r#"(SELECT CASE WHEN ?R IS NULL THEN m.work_id ELSE (
      SELECT w.id FROM copies y CROSS JOIN works w ON w.id = y.work_id
      WHERE (y.id = f.part_of OR y.part_of = f.part_of)
        AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
      ORDER BY y.part_of IS NOT NULL, (SELECT s."index" FROM works s WHERE s.id = w.parent_id), w."index", w.id
      LIMIT 1) END
  FROM copies f JOIN copies m ON m.id = f.part_of
  WHERE f.work_id = w.id AND f.part_of IS NOT NULL
    AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
         AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
         FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
         WHERE p.copy_id = f.id)
    AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id
         AND (o.part_of IS NULL OR (?R IS NOT NULL AND o.work_id = (
               SELECT w.id FROM copies y CROSS JOIN works w ON w.id = y.work_id
               WHERE (y.id = o.part_of OR y.part_of = o.part_of)
                 AND (?R IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY y.part_of IS NOT NULL, (SELECT s."index" FROM works s WHERE s.id = w.parent_id), w."index", w.id
               LIMIT 1)))
         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
              AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
              WHERE p.copy_id = o.id))
  ORDER BY m.added, m.id LIMIT 1)"#;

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
        let (works, libraries) = (crate::ids_json(works), access.libraries_json());
        let mut with: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for row in sqlx::query!(
            r#"WITH seen AS MATERIALIZED (
                 SELECT c.work_id, c.id, COALESCE(c.part_of, c.id) AS file,
                        COUNT(*) OVER (PARTITION BY c.work_id) AS copies
                 FROM (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)) a
                 CROSS JOIN visible_copies c ON c.work_id = a.id
                 WHERE ?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                       JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                       AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
               SELECT s.work_id AS "work!: Uuid", b.work_id AS "with!: Uuid"
               FROM seen s CROSS JOIN copies b ON b.id = s.file OR b.part_of = s.file
               WHERE b.work_id <> s.work_id GROUP BY s.work_id, b.work_id
               HAVING COUNT(DISTINCT s.id) = s.copies"#,
            works,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        {
            with.entry(row.work).or_default().push(row.with);
        }
        Ok(with)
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

    /// Every query has [`OWN_FILE_SQL`] or [`FOLLOWS_SQL`] as it's here, and
    /// asks of nothing but the copies the profile sees.
    #[test]
    fn every_query_goes_by_the_copies_a_profile_sees() {
        let mut found = [0, 0];
        let sources: Vec<_> = sources().into_iter().filter(|(name, _)| name != "double_files.rs").collect();
        let pieces = [(OWN_FILE_SQL, "(SELECT MIN(c.part_of IS NULL)"), (FOLLOWS_SQL, "(SELECT CASE WHEN ?")];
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
        // the filters, a season's watch state, a rule's library and a row's
        // others; and an episode's three lists.
        assert_eq!(found, [13, 3]);
    }

    /// Wherever a query finds the first episode of a file (`{file}`) that a
    /// profile's rules allow, in those two or apart, it's found alike.
    #[test]
    fn every_query_finds_a_files_first_alike() {
        let first = squashed(OWN_FILE_SQL);
        let start = "SELECT w.id FROM copies y CROSS JOIN works w ON w.id = y.work_id WHERE (y.id = ";
        let first = &first[first.find(start).unwrap()..];
        let first = &first[..first.find("LIMIT 1").unwrap()];
        let mut found = 0;
        for (name, source) in sources() {
            // Not this text itself.
            let source = squashed(source.split("#[cfg(test)]").next().unwrap());
            for (at, _) in source.match_indices("FROM copies y ") {
                let query = &source[at - "SELECT w.id ".len()..];
                let file = query.strip_prefix(start).and_then(|rest| Some(rest.split_once(" OR ")?.0));
                let asked = first.replace("o.part_of", file.unwrap_or_default());
                let same = query.starts_with(&asked) || alike(&asked, query).is_some();
                assert!(same, "a query in {name} finds a file's first episode its own way");
                found += 1;
            }
        }
        assert!(found > 20, "{found}");
    }
}
