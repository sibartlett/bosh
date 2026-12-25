//! Which episodes of a double file (one file holding two episodes or more)
//! are listed on their own ([catalog.md](../../../specs/catalog.md#copies)).
//!
//! The first episode's copy holds the file, and each other's names it in
//! `copies.part_of`. One of those others is in its first's row, unless it
//! has a file of its own too. Both are by the copies the profile sees:
//! those in its libraries whose files aren't gone. So a season's list, Next
//! up, a search, a rule and the watch counts have the same episodes for one
//! profile, whichever library is browsed.
//!
//! SQLx checks each query as it's written, so every query that asks has the
//! text here ([`OWN_FILE_SQL`], [`FOLLOWS_SQL`]), and tests compare them.

/// Whether the episode `w` has a file of its own, for access whose libraries
/// are the parameter `?L`; NULL without a copy. The query has seen that it
/// has a copy in one of those libraries (its `library_works` row), which is
/// its own when no copy of it is in another's file, so only a double file's
/// copies are looked at one by one.
pub const OWN_FILE_SQL: &str = "(SELECT CASE MIN(c.part_of IS NULL) WHEN 0 THEN EXISTS (
    SELECT 1 FROM visible_copies o WHERE o.work_id = w.id AND o.part_of IS NULL
      AND (?L IS NULL OR EXISTS (SELECT 1 FROM copy_parts p JOIN files pf ON pf.id = p.file_id
           JOIN locations l ON l.id = pf.location_id WHERE p.copy_id = o.id
           AND l.library_id IN (SELECT unhex(value) FROM json_each(?L)))))
  ELSE MIN(c.part_of IS NULL) END FROM copies c WHERE c.work_id = w.id)";

/// The episode whose file `w` is in, when it has none of its own, for access
/// whose libraries are the parameter `?L`; NULL otherwise. Of several, the
/// first to arrive.
pub const FOLLOWS_SQL: &str = "(SELECT m.work_id FROM visible_copies f JOIN copies m ON m.id = f.part_of
  WHERE f.work_id = w.id
    AND (?L IS NULL OR EXISTS (SELECT 1 FROM copy_parts p JOIN files pf ON pf.id = p.file_id
         JOIN locations l ON l.id = pf.location_id WHERE p.copy_id = f.id
         AND l.library_id IN (SELECT unhex(value) FROM json_each(?L))))
    -- By `f`, so that it's asked only of an episode in another's file.
    AND NOT EXISTS (SELECT 1 FROM visible_copies o WHERE o.work_id = f.work_id AND o.part_of IS NULL
         AND (?L IS NULL OR EXISTS (SELECT 1 FROM copy_parts p JOIN files pf ON pf.id = p.file_id
              JOIN locations l ON l.id = pf.location_id WHERE p.copy_id = o.id
              AND l.library_id IN (SELECT unhex(value) FROM json_each(?L)))))
  ORDER BY m.added, m.id LIMIT 1)";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_copies::{sources, unnumbered};

    /// Every query has [`OWN_FILE_SQL`] or [`FOLLOWS_SQL`] as it's here, and
    /// asks of nothing but the copies the profile sees.
    #[test]
    fn every_query_goes_by_the_copies_a_profile_sees() {
        let (own, follows) = (unnumbered(OWN_FILE_SQL), unnumbered(FOLLOWS_SQL));
        let (mut owns, mut followed) = (0, 0);
        for (name, source) in sources().into_iter().filter(|(name, _)| name != "double_files.rs") {
            let source = unnumbered(&source);
            let count = |what: &str| source.matches(what).count();
            // The watch states' own text names its libraries by letter too.
            let same = source.replace("?L", "?R").matches(&own.replace("?L", "?R")).count();
            assert_eq!(same, count("CASE MIN(c.part_of IS NULL)"), "a query in {name} differs from OWN_FILE_SQL");
            let same_follows = source.matches(&follows.replace("?L", "?R")).count();
            assert_eq!(same_follows, count(r#"AS "follows?: Uuid""#), "a query in {name} differs from FOLLOWS_SQL");
            for any in
                ["(SELECT 1 FROM copies c WHERE c.work_id = w.id AND c.part_of IS NULL", "MAX(c.part_of IS NULL)"]
            {
                assert_eq!(count(any), 0, "a query in {name} goes by copies the profile may not see: {any}");
            }
            owns += same;
            followed += same_follows;
        }
        // The watch states' text and its six queries, two lists of works,
        // the filters, a season's watch state and a rule's library; and an
        // episode's three lists.
        assert_eq!((owns, followed), (12, 3));
    }
}
