//! A show's watch state for a profile ([catalog.md](../../../specs/catalog.md#a-shows-watch-state)):
//! one rule for the Watch status filter, the watched counts and badges, the
//! times watched, last watched and watched sorts, smart rules, and the
//! Jellyfin-compatible API's equivalents.
//!
//! - **What counts**: the show's episodes the person sees aired (by today,
//!   or with no date), with a copy in a library they see, let through by
//!   their limits; in every library they see, whichever is browsed, each
//!   episode once.
//! - **Its run**: those of its own seasons, or its specials when it has
//!   none of its own here.
//! - **Watched**: every episode of the run with a file of its own they see
//!   (a double episode's second is in its first's) watched, and at least one.
//!   **Started**: not watched, and one of those watched, or a place kept
//!   in an episode of the run. **Not started**: neither.
//! - **Times watched**: the run's files', added up. **Last watched**: the
//!   latest watched or place kept in an episode of the run.
//!
//! [`WATCH_SQL`] works it out, as text every query that needs it has (a
//! test compares them). Each profile's state of each show is kept in
//! `show_watch`, for the access it was worked out for, so a library of
//! shows is browsed without counting every episode: the query reads a kept
//! row where there's one for the same access that's still fresh (no
//! episode with a copy here has aired since), and works out the rest. The
//! migration's triggers remove a row whenever anything it was worked out
//! from changes, and `availability_of` (scanned.rs) when a double file's
//! copy goes or comes back, so a row read is the answer it would work out. The
//! [`WATCH_STATES`] job fills them again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::ids_json;
use crate::ranks::ProfileAccess;
use crate::{Access, Catalog, CatalogError, ShowCounts, WatchStatus};

/// The job that keeps each profile's show watch states: its subject is
/// [`WATCH_CHANGED`] or [`WATCH_ALL`].
pub const WATCH_STATES: &str = "background.watch_states";
/// Works out the shows with no kept state, or a stale one.
pub const WATCH_CHANGED: &str = "changed";
/// Works out every show again, as a check on the kept states.
pub const WATCH_ALL: &str = "all";
/// How often the shows with no kept state are worked out.
pub const WATCH_CHANGED_EVERY: Duration = Duration::from_secs(5 * 60);
/// How often every show is.
pub const WATCH_ALL_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Shows looked at for one write, at most: one write at a time holds the
/// database.
const SHOWS_PER_WRITE: i64 = 200;
/// Episodes worked out in one write, about: a show longer than this is
/// worked out alone.
const EPISODES_PER_WRITE: i64 = 5_000;

/// The rule's query, as common table expressions: after `WITH`, and a
/// `watch_shows (id)` table of the shows wanted. It makes `watch`: a row
/// for each wanted show with an episode counted, kept or worked out now
/// (`watch_live` has those worked out now, with when the state goes stale,
/// `watch_lookup` has each wanted show with its usable state). A kept
/// count of zero means no episode counts. Only a NULL from the left
/// join needs the episodes read, so there is no second set of kept IDs
/// to build and search. Its parameters, each its number in place of
/// its letter: `?P` the profile, `?T` today (YYYY-MM-DD), `?L` and
/// `?R` the access's libraries and rules.
///
/// The lookup names `library_works_by_root`: before it has statistics,
/// SQLite reads the whole of a library for each show instead.
///
/// SQLite can recompile these long queries each time SQLx clears and
/// rebinds parameters that might affect the plan. Unary `+` on those
/// parameters keeps their values but lets SQLite reuse the plan. Keep
/// the `+` on the parameter, since putting it on a column can prevent
/// SQLite from using its index. One parameter without it recompiles the
/// whole query, so the rest of each query needs it too: where a column is
/// compared with `=`, and in `LIMIT`.
pub const WATCH_SQL: &str = r#"watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?P AND k.show_id = x.id
      AND (k.libraries IS ?L OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?L IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?L)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?R AND k.worked_out_on <= ?T
      AND (k.fresh_until IS NULL OR k.fresh_until > ?T)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?T) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MIN(c.part_of IS NULL) OR EXISTS (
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
             FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?P AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?P
    WHERE x.episodes IS NULL
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?L IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?L))))
      AND (?R IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?R) r WHERE NOT (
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
           last_played FROM watch_live WHERE episodes > 0)"#;

/// A show's watch state for a profile, as [`WATCH_SQL`] works it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShowWatch {
    /// The run's episodes, each of a double episode's two.
    pub episodes: i64,
    pub episodes_watched: i64,
    /// The run's episodes with a file of their own.
    pub files: i64,
    pub files_watched: i64,
    /// Seasons with an episode counted, specials too.
    pub seasons: i64,
    /// The run's files' times watched, added up.
    pub times_watched: i64,
    /// Milliseconds since 1970: the run's last watched, and last place
    /// kept.
    pub last_watched: Option<i64>,
    pub last_played: Option<i64>,
}

impl ShowWatch {
    /// Every file of the run watched, and at least one.
    pub fn watched(&self) -> bool {
        self.files > 0 && self.files_watched >= self.files
    }

    /// Where the profile is with the show, as the Watch status filter has
    /// it.
    pub fn status(&self) -> WatchStatus {
        if self.watched() {
            WatchStatus::Watched
        } else if self.files_watched > 0 || self.last_played.is_some() {
            WatchStatus::Started
        } else {
            WatchStatus::NotStarted
        }
    }

    /// Its counts, for a show's card and page.
    pub fn counts(&self) -> ShowCounts {
        ShowCounts {
            episodes: self.episodes,
            episodes_watched: self.episodes_watched,
            here: self.files,
            watched: self.files_watched,
            seasons: self.seasons,
        }
    }
}

/// What a pass over the shows changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchKept {
    pub profiles: u64,
    pub shows: u64,
    /// Asked to stop before the end: the profile it was keeping, and the
    /// last of its shows finished (none when it hadn't started), to go on
    /// from.
    pub stopped_at: Option<(Uuid, Option<Uuid>)>,
}

/// One profile's pass of [`Catalog::keep_watch_states`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchPass {
    /// States written that a reader didn't have already.
    pub written: u64,
    /// Asked to stop before the end.
    pub stopped: bool,
    /// The last show finished, to go on after.
    pub after: Option<Uuid>,
}

impl Catalog {
    /// The watch state of each of `shows` for `profile`, as `access` sees
    /// it; a show with no episode counted is left out. Whether it sees the
    /// shows is the caller's check.
    pub async fn show_watch(
        &self,
        access: &Access,
        profile: Uuid,
        shows: &[Uuid],
    ) -> Result<HashMap<Uuid, ShowWatch>, CatalogError> {
        let mut read = self.db.read().acquire().await?;
        show_watch_in(&mut read, access, profile, shows, &self.context.today()).await
    }

    /// The profiles there are, whose show watch states are kept.
    pub async fn watch_profiles(&self) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM profiles ORDER BY id"#)
            .fetch_all(self.db.read())
            .await?)
    }

    /// Works out and keeps `profile`'s watch state of the shows with none
    /// kept for `access`, or a stale one; with `everything`, of every show
    /// again; the shows after `after` when it's some. A few thousand
    /// episodes at a time, each in a write of its own; `stop` is asked
    /// between them. How many states it wrote that a reader didn't have
    /// already (in a pass over every show, those that differ: one a reader
    /// would have used that was wrong is logged), whether it was stopped
    /// before the end, and the last show it finished. A profile that's gone
    /// has nothing kept.
    pub async fn keep_watch_states(
        &self,
        profile: Uuid,
        access: &Access,
        everything: bool,
        after: Option<Uuid>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<WatchPass, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let mut pass = WatchPass { after, ..WatchPass::default() };
        loop {
            if stop() {
                pass.stopped = true;
                return Ok(pass);
            }
            let after = pass.after;
            let today = self.context.today();
            // The shows to work out next, read before the write so counting
            // them holds no one up: the write works each out again from
            // what it reads, so one changed meanwhile is still right.
            // Start by kind so an idle check needn't walk every track
            // and episode. After the first batch seek in root order (a
            // show is its own root). Without the index SQLite can check
            // and sort all remaining shows again for each batch.
            let candidates = sqlx::query!(
                r#"WITH shows AS (
                       SELECT id FROM works WHERE ?1 IS NULL AND kind = 'show'
                       UNION ALL
                       SELECT root_id FROM works INDEXED BY works_by_root WHERE root_id > ?1 AND kind = 'show')
                   SELECT w.id AS "id!: Uuid",
                          (SELECT COUNT(*) FROM works e WHERE e.root_id = w.id AND e.kind = 'episode') AS "episodes!: i64"
                   FROM shows w
                   WHERE ?2 OR NOT EXISTS (SELECT 1 FROM show_watch k WHERE k.profile_id = ?3 AND k.show_id = w.id
                                            AND k.libraries IS ?4 AND k.rules IS ?5
                                            AND k.worked_out_on <= ?6
                                            AND (k.fresh_until IS NULL OR k.fresh_until > ?6))
                   ORDER BY w.id LIMIT ?7"#,
                after,
                everything,
                profile,
                libraries,
                rules,
                today,
                SHOWS_PER_WRITE
            )
            .fetch_all(self.db.read())
            .await?;
            // As many shows as make a few thousand episodes, one at least.
            let mut shows = Vec::new();
            let mut episodes = 0i64;
            for show in &candidates {
                if !shows.is_empty() && episodes.saturating_add(show.episodes) > EPISODES_PER_WRITE {
                    break;
                }
                episodes = episodes.saturating_add(show.episodes);
                shows.push(show.id);
            }
            let Some(last) = shows.last().copied() else { break };
            let more = shows.len() < candidates.len()
                || i64::try_from(candidates.len()).unwrap_or(i64::MAX) >= SHOWS_PER_WRITE;
            let wanted = ids_json(&shows);
            let mut tx = self.db.write().await?;
            // What a reader would have used, to tell what changes.
            let before = if everything {
                kept_in(&mut tx, profile, access, &today, Some(&wanted)).await?
            } else {
                HashMap::new()
            };
            // Worked out again from nothing kept, in this write, so what's
            // kept is what it reads.
            sqlx::query!(
                "DELETE FROM show_watch WHERE profile_id = ?1 AND show_id IN (SELECT unhex(value) FROM json_each(?2))",
                profile,
                wanted
            )
            .execute(&mut *tx)
            .await?;
            let inserted = sqlx::query!(
                r#"WITH watch_shows AS (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?2 AND k.show_id = x.id
      AND (k.libraries IS ?4 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?4 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?4)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?5 AND k.worked_out_on <= ?3
      AND (k.fresh_until IS NULL OR k.fresh_until > ?3)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?3) AS aired,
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
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?2 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?2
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
               INSERT INTO show_watch (profile_id, show_id, libraries, rules, episodes, episodes_watched, files,
                                       files_watched, seasons, times_watched, last_watched, last_played,
                                       worked_out_on, fresh_until)
               SELECT ?2, x.id, ?4, ?5, IFNULL(l.episodes, 0), IFNULL(l.episodes_watched, 0), IFNULL(l.files, 0),
                      IFNULL(l.files_watched, 0), IFNULL(l.seasons, 0), IFNULL(l.times_watched, 0), l.last_watched,
                      l.last_played, ?3, l.fresh_until
               FROM watch_shows x LEFT JOIN watch_live l ON l.show_id = x.id
               WHERE EXISTS (SELECT 1 FROM profiles p WHERE p.id = +?2)
                 -- A show gone since it was picked has nothing kept.
                 AND EXISTS (SELECT 1 FROM works s WHERE s.id = x.id AND s.kind = 'show')"#,
                wanted,
                profile,
                today,
                libraries,
                rules
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let changed = if everything {
                let after = kept_in(&mut tx, profile, access, &today, Some(&wanted)).await?;
                let differ = after.iter().filter(|(show, state)| before.get(show) != Some(state)).count();
                let wrong = after.iter().filter(|(show, state)| before.get(show).is_some_and(|b| b != *state)).count();
                if wrong > 0 {
                    // A kept state a reader would have used, not what it
                    // works out: a change the triggers missed.
                    tracing::warn!(shows = wrong, "kept watch states were wrong and are put right");
                }
                u64::try_from(differ).unwrap_or(u64::MAX)
            } else {
                // None for a profile that's gone.
                inserted
            };
            tx.commit().await?;
            pass.written += changed;
            pass.after = Some(last);
            if !more {
                break;
            }
        }
        Ok(pass)
    }

    /// [`Catalog::keep_watch_states`] for every profile, each as `access`
    /// says it sees; when `from` is some, from its profile on, after its
    /// show in that profile.
    pub async fn keep_all_watch_states(
        &self,
        access: &dyn ProfileAccess,
        everything: bool,
        from: Option<(Uuid, Option<Uuid>)>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<WatchKept, CatalogError> {
        let mut kept = WatchKept::default();
        for profile in self.watch_profiles().await? {
            if from.is_some_and(|(from, _)| profile < from) {
                continue;
            }
            let after = from.filter(|(from, _)| *from == profile).and_then(|(_, show)| show);
            if stop() {
                kept.stopped_at = Some((profile, after));
                break;
            }
            let seen = match access.access(profile).await {
                Ok(seen) => seen,
                Err(err) => {
                    // Its shows are worked out as they're read meanwhile.
                    tracing::warn!("a profile's limits can't be read to keep its shows' watch states: {err}");
                    continue;
                }
            };
            let pass = self.keep_watch_states(profile, &seen, everything, after, stop).await?;
            if pass.written > 0 {
                kept.profiles += 1;
                kept.shows += pass.written;
            }
            if pass.stopped {
                kept.stopped_at = Some((profile, pass.after));
                break;
            }
        }
        Ok(kept)
    }

    /// The states kept for `profile` that a reader with `access` would use
    /// now, by show: for tests that hold them to [`Catalog::worked_out_watch_states`].
    #[doc(hidden)]
    pub async fn kept_watch_states(
        &self,
        access: &Access,
        profile: Uuid,
    ) -> Result<HashMap<Uuid, ShowWatch>, CatalogError> {
        let mut read = self.db.read().acquire().await?;
        kept_in(&mut read, profile, access, &self.context.today(), None).await
    }

    /// Every show's state for `profile` as `access` sees it, worked out
    /// from nothing kept (left out where no episode counts): for tests.
    #[doc(hidden)]
    pub async fn worked_out_watch_states(
        &self,
        access: &Access,
        profile: Uuid,
    ) -> Result<HashMap<Uuid, ShowWatch>, CatalogError> {
        let today = self.context.today();
        // In a write that's never kept: the kept states are set aside.
        let mut tx = self.db.write().await?;
        sqlx::query!("DELETE FROM show_watch WHERE profile_id = ?1", profile).execute(&mut *tx).await?;
        let shows = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM works WHERE kind = 'show'"#)
            .fetch_all(&mut *tx)
            .await?;
        let states = show_watch_in(&mut tx, access, profile, &shows, &today).await?;
        tx.rollback().await?;
        Ok(states)
    }
}

/// The states kept for `profile` that a reader with `access` would use on
/// `today` (YYYY-MM-DD), of `shows` (a JSON array) or every show.
async fn kept_in(
    conn: &mut sqlx::SqliteConnection,
    profile: Uuid,
    access: &Access,
    today: &str,
    shows: Option<&str>,
) -> Result<HashMap<Uuid, ShowWatch>, CatalogError> {
    let (libraries, rules) = (access.libraries_json(), access.rules_json());
    Ok(sqlx::query!(
        r#"SELECT show_id AS "show!: Uuid", episodes, episodes_watched, files, files_watched, seasons,
                  times_watched, last_watched, last_played
           FROM show_watch k WHERE k.profile_id = ?1 AND k.libraries IS ?2 AND k.rules IS ?3
             AND k.worked_out_on <= ?4
             AND (k.fresh_until IS NULL OR k.fresh_until > ?4)
             -- Keep both columns of the primary key in the lookup. An OR
             -- here scans the entire profile twice per daily batch.
             AND k.show_id IN (SELECT unhex(value) FROM json_each(?5)
                               UNION ALL
                               SELECT show_id FROM show_watch WHERE ?5 IS NULL AND profile_id = ?1)"#,
        profile,
        libraries,
        rules,
        today,
        shows
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        let watch = ShowWatch {
            episodes: r.episodes,
            episodes_watched: r.episodes_watched,
            files: r.files,
            files_watched: r.files_watched,
            seasons: r.seasons,
            times_watched: r.times_watched,
            last_watched: r.last_watched,
            last_played: r.last_played,
        };
        (r.show, watch)
    })
    .collect())
}

/// [`Catalog::show_watch`] on `conn`, `today` as YYYY-MM-DD.
async fn show_watch_in(
    conn: &mut sqlx::SqliteConnection,
    access: &Access,
    profile: Uuid,
    shows: &[Uuid],
    today: &str,
) -> Result<HashMap<Uuid, ShowWatch>, CatalogError> {
    let wanted = ids_json(shows);
    let (libraries, rules) = (access.libraries_json(), access.rules_json());
    Ok(sqlx::query!(
        r#"WITH watch_shows AS (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?2 AND k.show_id = x.id
      AND (k.libraries IS ?4 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?4 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?4)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?5 AND k.worked_out_on <= ?3
      AND (k.fresh_until IS NULL OR k.fresh_until > ?3)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?3) AS aired,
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
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?2 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?2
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
           SELECT show_id AS "show!: Uuid", episodes AS "episodes!: i64", episodes_watched AS "episodes_watched!: i64",
                  files AS "files!: i64", files_watched AS "files_watched!: i64", seasons AS "seasons!: i64",
                  times_watched AS "times_watched!: i64", last_watched AS "last_watched?: i64",
                  last_played AS "last_played?: i64"
           FROM watch"#,
        wanted,
        profile,
        today,
        libraries,
        rules
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        let watch = ShowWatch {
            episodes: r.episodes,
            episodes_watched: r.episodes_watched,
            files: r.files,
            files_watched: r.files_watched,
            seasons: r.seasons,
            times_watched: r.times_watched,
            last_watched: r.last_watched,
            last_played: r.last_played,
        };
        (r.show, watch)
    })
    .collect())
}

/// Keeps the profiles' show watch states ([`WATCH_STATES`]): those with
/// none kept or a stale one, or every show again.
pub struct WatchStates {
    catalog: Catalog,
    access: Arc<dyn ProfileAccess>,
}

impl WatchStates {
    pub fn new(catalog: Catalog, access: Arc<dyn ProfileAccess>) -> Arc<Self> {
        Arc::new(Self { catalog, access })
    }

    /// Its schedules, in the Upkeep class, both checks: the shows with no
    /// state kept every five minutes, every show once a day (which usually
    /// finds every kept state right).
    pub fn schedules() -> [Schedule; 2] {
        [
            Schedule {
                name: format!("{WATCH_STATES}.{WATCH_CHANGED}"),
                every: WATCH_CHANGED_EVERY,
                kind: WATCH_STATES,
                subject: WATCH_CHANGED.to_owned(),
                class: Class::Upkeep,
                check: true,
            },
            Schedule {
                name: format!("{WATCH_STATES}.{WATCH_ALL}"),
                every: WATCH_ALL_EVERY,
                kind: WATCH_STATES,
                subject: WATCH_ALL.to_owned(),
                class: Class::Upkeep,
                // A check too: a pass that finds every kept state right
                // changes nothing, and isn't kept as a run.
                check: true,
            },
        ]
    }
}

impl Handler for WatchStates {
    fn kind(&self) -> &'static str {
        WATCH_STATES
    }

    /// One at a time, whichever its subject.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(WATCH_STATES, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let stop = || job.should_stop();
            let everything = match job.subject.as_str() {
                WATCH_CHANGED => false,
                WATCH_ALL => true,
                _ => return Err(JobError::give_up("the subject isn't changed or all")),
            };
            // A pass over every show goes on after the show it stopped
            // after, in the profile it stopped in; one over those with
            // nothing kept starts again, finding only what's left.
            let from = job.checkpoint.as_deref().filter(|_| everything).and_then(from_checkpoint);
            let kept = self
                .catalog
                .keep_all_watch_states(self.access.as_ref(), everything, from, &stop)
                .await
                .map_err(|err| JobError::retry(err.to_string()))?;
            job.done(kept.shows);
            if kept.shows == 0 {
                job.nothing_to_do();
            } else {
                job.summary(counted(kept.shows, kept.profiles));
                tracing::debug!(profiles = kept.profiles, shows = kept.shows, "shows' watch states were kept");
            }
            if let Some((profile, show)) = kept.stopped_at {
                if everything {
                    job.checkpoint(&checkpoint(profile, show)).await?;
                }
                return Ok(Done::Stopped);
            }
            Ok(Done::Finished)
        })
    }
}

/// A run's summary: "Counted 2 shows for 1 profile".
fn counted(shows: u64, profiles: u64) -> String {
    format!("Counted {} for {}", jobs::counted(shows, "show", "shows"), jobs::counted(profiles, "profile", "profiles"))
}

/// Where a stopped pass goes on: the profile's id, then the last show's
/// when there's one.
fn checkpoint(profile: Uuid, show: Option<Uuid>) -> Vec<u8> {
    let mut bytes = profile.as_bytes().to_vec();
    bytes.extend(show.iter().flat_map(|s| *s.as_bytes()));
    bytes
}

fn from_checkpoint(bytes: &[u8]) -> Option<(Uuid, Option<Uuid>)> {
    let profile = Uuid::from_slice(bytes.get(..16)?).ok()?;
    Some((profile, bytes.get(16..).and_then(|show| Uuid::from_slice(show).ok())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_copies::{alike, squashed};

    #[test]
    fn a_runs_summary_counts_in_words() {
        assert_eq!(counted(1, 1), "Counted 1 show for 1 profile");
        assert_eq!(counted(2000, 4), "Counted 2,000 shows for 4 profiles");
    }

    #[test]
    fn a_checkpoint_reads_back_as_written() {
        let (profile, show) = (Uuid::from_u128(7), Uuid::from_u128(9));
        assert_eq!(from_checkpoint(&checkpoint(profile, Some(show))), Some((profile, Some(show))));
        assert_eq!(from_checkpoint(&checkpoint(profile, None)), Some((profile, None)));
        assert_eq!(from_checkpoint(&[1, 2, 3]), None, "garbled: from the start");
    }

    #[test]
    fn every_query_works_a_shows_watch_state_out_alike() {
        let canonical = squashed(WATCH_SQL);
        let start = "watch_lookup AS MATERIALIZED (";
        let (mut uses, mut matched) = (0, 0);
        for (_, source) in crate::sql_copies::sources() {
            let source = squashed(&source);
            for (at, _) in source.match_indices(start) {
                uses += 1;
                if alike(&canonical, &source[at..]).is_some() {
                    matched += 1;
                }
            }
        }
        // Its two queries here, the filter's, the sorts' and the rules'
        // two; this file's constant and the test's own text start alike but
        // name their parameters by letter.
        assert_eq!(uses, 8, "{uses} found");
        assert_eq!(matched + 2, uses, "a query works a show's watch state out differently from WATCH_SQL");
    }

    #[test]
    fn a_copy_that_binds_a_parameter_in_the_wrong_place_differs() {
        let canonical = squashed(WATCH_SQL);
        let good = canonical.replace("?P", "?2").replace("?T", "?3").replace("?L", "?4").replace("?R", "?5");
        assert!(alike(&canonical, &good).is_some());
        // The rules bound where the libraries go, once.
        let swapped = good.replacen("k.libraries IS ?4", "k.libraries IS ?5", 1);
        assert!(alike(&canonical, &swapped).is_none());
        // Two letters bound to one parameter.
        let same = canonical.replace("?P", "?2").replace("?T", "?2").replace("?L", "?4").replace("?R", "?5");
        assert!(alike(&canonical, &same).is_none());
    }

    #[test]
    fn a_query_with_watch_state_keeps_its_plan() {
        let start = WATCH_SQL.lines().next().unwrap();
        let mut seen = 0;
        for (file, source) in crate::sql_copies::sources() {
            for sql in source.split("r#\"").skip(1).filter_map(|rest| rest.split("\"#").next()) {
                if !sql.contains(start) {
                    continue;
                }
                seen += 1;
                let why = "without a `+` recompiles the query each time (see WATCH_SQL)";
                assert!(!sql.contains("LIMIT ?"), "{file}: LIMIT {why}");
                for (at, _) in sql.match_indices(" = ?") {
                    let compared = sql[..at].rsplit(char::is_whitespace).next().unwrap_or_default();
                    // A function's result has no index, and a genre's doesn't
                    // change the plan with the statistics Bosh gathers.
                    let fine = compared.ends_with(')') || compared == "g.value";
                    assert!(fine, "{file}: a parameter compared with {compared} {why}");
                }
            }
        }
        assert!(seen > 1, "{seen} found");
    }

    #[test]
    fn a_shows_status_follows_its_run() {
        let none = ShowWatch::default();
        assert_eq!(none.status(), WatchStatus::NotStarted);
        let begun = ShowWatch { files: 3, last_played: Some(1), ..ShowWatch::default() };
        assert_eq!(begun.status(), WatchStatus::Started);
        let some = ShowWatch { files: 3, files_watched: 1, ..ShowWatch::default() };
        assert_eq!(some.status(), WatchStatus::Started);
        let all = ShowWatch { files: 3, files_watched: 3, last_played: Some(1), ..ShowWatch::default() };
        assert_eq!(all.status(), WatchStatus::Watched);
    }
}
