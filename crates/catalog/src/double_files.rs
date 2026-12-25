//! Which episodes of a double file (one file holding two episodes or more)
//! are listed on their own ([catalog.md](../../../specs/catalog.md#copies)).
//!
//! The first episode's copy holds the file, and each other's names it in
//! `copies.part_of`. One of those others is in its first's row, unless it
//! has a file of its own too. Which it is goes by the copies the profile
//! sees: those in its libraries whose files aren't gone. So a season's
//! list, Next up, a query of works, a rule and the watch counts have the same
//! episodes for one profile, whichever library is browsed.
//!
//! Whether a file is gone is read from the copy's own parts, by the rule of
//! the `hidden_copies` view. The view lists every gone file first, which is
//! slow to do again for each show in Continue Watching when a large folder
//! has gone.
//!
//! SQLx checks each query as it's written, so every query that asks has the
//! text here ([`OWN_FILE_SQL`], [`FOLLOWS_SQL`]), and tests compare them.

/// Whether the episode `w` has a file of its own, for access whose libraries
/// are the parameter `?L`. Only for an episode with a copy in one of those
/// libraries (its `library_works` row), which the query checks: with no copy
/// in another's file, that one is its own, so only a double file's copies
/// are looked at one by one.
pub const OWN_FILE_SQL: &str = "(SELECT MIN(c.part_of IS NULL) OR EXISTS (
    SELECT 1 FROM copies o WHERE o.work_id = w.id AND o.part_of IS NULL
      AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
           AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
           FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
           WHERE p.copy_id = o.id))
  FROM copies c WHERE c.work_id = w.id)";

/// The episode whose file `w` is in, when it has none of its own, for access
/// whose libraries are the parameter `?L`; NULL otherwise. Of several, the
/// first to arrive. An episode with no copy in another's file is passed over
/// by the index alone.
pub const FOLLOWS_SQL: &str = "(SELECT m.work_id FROM copies f JOIN copies m ON m.id = f.part_of
  WHERE f.work_id = w.id AND f.part_of IS NOT NULL
    AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
         AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
         FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
         WHERE p.copy_id = f.id)
    AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id AND o.part_of IS NULL
         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
              AND (?L IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
              WHERE p.copy_id = o.id))
  ORDER BY m.added, m.id LIMIT 1)";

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
        let pieces = [(OWN_FILE_SQL, "(SELECT MIN(c.part_of IS NULL)"), (FOLLOWS_SQL, "(SELECT m.work_id FROM")];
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
        // the filters, a season's watch state, a rule's library and a file's
        // last number; and an episode's three lists.
        assert_eq!(found, [13, 3]);
    }
}
