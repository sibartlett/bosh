//! How long a list of titles runs
//! ([catalog.md](../../../specs/catalog.md#how-long-a-list-runs)): what the
//! top of a collection's, a playlist's and a box set's page says, and each
//! row of the playlists.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// How long each of some titles runs, to add up lists of them.
#[derive(Default)]
pub struct RunTimes(HashMap<Uuid, Length>);

struct Length {
    ms: i64,
    /// The first copy of the file it's in, which two episodes there share;
    /// none for what its metadata expects.
    file: Option<Uuid>,
}

impl RunTimes {
    /// How long `works` run in all, in whole minutes, a title there twice
    /// counted twice, and two episodes in one file once; `None` where
    /// nothing says.
    #[must_use]
    pub fn minutes(&self, works: &[Uuid]) -> Option<i64> {
        let mut times: HashMap<&Uuid, i64> = HashMap::new();
        for work in works {
            *times.entry(work).or_default() += 1;
        }
        let (mut ms, mut files) = (0, HashMap::<Uuid, (i64, i64)>::new());
        for (work, times) in times {
            let Some(length) = self.0.get(work) else { continue };
            if let Some(file) = length.file {
                let (longest, most) = files.entry(file).or_default();
                (*longest, *most) = ((*longest).max(length.ms), (*most).max(times));
            } else {
                ms += length.ms * times;
            }
        }
        ms += files.values().map(|(longest, most)| longest * most).sum::<i64>();
        Some(ms / 60_000).filter(|minutes| *minutes > 0)
    }
}

impl Catalog {
    /// How long each of `works` runs. `access` sees all of them.
    ///
    /// Each counts as a sort by run time has it
    /// ([`WorksSort::Runtime`](crate::WorksSort::Runtime)): its longest copy
    /// among those `access` sees in `libraries`, where the list looks (`None`
    /// for everywhere), else what its metadata expects. A show counts for
    /// nothing, as how much of it plays depends on who's watching, and so
    /// does a title nothing gives a length for.
    pub async fn run_times(
        &self,
        access: &Access,
        libraries: Option<Vec<Uuid>>,
        works: &[Uuid],
    ) -> Result<RunTimes, CatalogError> {
        if works.is_empty() {
            return Ok(RunTimes::default());
        }
        let works = crate::ids_json(works);
        let rules = access.rules_json();
        let libraries = access.and(&Access::new(libraries, Vec::new())).libraries_json();
        let rows = sqlx::query!(
            r#"WITH asked AS MATERIALIZED (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)),
               -- Each one's longest copy, and the first copy of its file, which two episodes in it share; of
               -- several as long, the same file for both.
               held AS MATERIALIZED (SELECT id, length, file FROM (
                 SELECT a.id, c.duration AS length, COALESCE(c.part_of, c.id) AS file,
                        ROW_NUMBER() OVER (PARTITION BY a.id ORDER BY c.duration DESC, COALESCE(c.part_of, c.id)) AS nth
                 FROM asked a CROSS JOIN visible_copies c ON c.work_id = a.id
                 WHERE c.duration > 0
                   AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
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
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                 ) WHERE nth = 1)
               SELECT id AS "work!: Uuid", length AS "ms!: i64", file AS "file: Uuid" FROM held
               UNION ALL
               SELECT w.id, w.runtime, NULL FROM asked a CROSS JOIN works w ON w.id = a.id
               WHERE w.kind <> 'show' AND w.runtime > 0 AND a.id NOT IN (SELECT id FROM held)"#,
            works,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(RunTimes(rows.into_iter().map(|row| (row.work, Length { ms: row.ms, file: row.file })).collect()))
    }

    /// How long `works` run in all, as [`RunTimes::minutes`] adds them up.
    pub async fn run_time(
        &self,
        access: &Access,
        libraries: Option<Vec<Uuid>>,
        works: &[Uuid],
    ) -> Result<Option<i64>, CatalogError> {
        Ok(self.run_times(access, libraries, works).await?.minutes(works))
    }
}
