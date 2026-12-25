//! How long a list of titles runs
//! ([catalog.md](../../../specs/catalog.md#how-long-a-list-runs)): what the
//! top of a collection's, a playlist's and a box set's page says.

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

impl Catalog {
    /// How long `works` run in all, in whole minutes, a title there twice
    /// counted twice; `None` where nothing says. `access` sees all of them.
    ///
    /// Each counts as a sort by run time has it
    /// ([`WorksSort::Runtime`](crate::WorksSort::Runtime)): its longest copy
    /// among those `access` sees in `libraries`, where the list looks (`None`
    /// for everywhere), else what its metadata expects. A show counts for
    /// nothing, as how much of it plays depends on who's watching, and so
    /// does a title nothing gives a length for. Two episodes in one file
    /// count once.
    pub async fn run_time(
        &self,
        access: &Access,
        libraries: Option<Vec<Uuid>>,
        works: &[Uuid],
    ) -> Result<Option<i64>, CatalogError> {
        if works.is_empty() {
            return Ok(None);
        }
        let works = crate::ids_json(works);
        let libraries = access.and(&Access::new(libraries, Vec::new())).libraries_json();
        let ms = sqlx::query_scalar!(
            r#"WITH asked AS MATERIALIZED (
                 SELECT unhex(value) AS id, COUNT(*) AS times FROM json_each(?1) GROUP BY value),
               -- Each one's longest copy, and the first copy of its file, which two episodes in it share; of
               -- several as long, the same file for both.
               held AS MATERIALIZED (SELECT id, times, length, file FROM (
                 SELECT a.id, a.times, c.duration AS length, COALESCE(c.part_of, c.id) AS file,
                        ROW_NUMBER() OVER (PARTITION BY a.id ORDER BY c.duration DESC, COALESCE(c.part_of, c.id)) AS nth
                 FROM asked a CROSS JOIN visible_copies c ON c.work_id = a.id
                 WHERE c.duration > 0
                   AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                        JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                        AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                 ) WHERE nth = 1)
               SELECT CAST(TOTAL(ms) AS INTEGER) AS "ms!: i64" FROM (
                 SELECT MAX(length) * MAX(times) AS ms FROM held GROUP BY file
                 UNION ALL
                 SELECT w.runtime * a.times FROM asked a CROSS JOIN works w ON w.id = a.id
                 WHERE w.kind <> 'show' AND w.runtime > 0 AND a.id NOT IN (SELECT id FROM held))"#,
            works,
            libraries
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(Some(ms / 60_000).filter(|minutes| *minutes > 0))
    }
}
