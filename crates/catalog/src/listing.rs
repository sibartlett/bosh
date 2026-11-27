//! What listings of shows beyond a show's own page read
//! (catalog.md#kinds, #home-and-rows): episodes across a show, a season
//! or a library, each in its place, in order or as they arrived; how many
//! of each show's episodes are here and watched; the shows a profile has
//! been watching; and where seasons and episodes sit. Each reads only what
//! the profile's [`Access`] sees (catalog.md#access), and counts copies in
//! the libraries it sees.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, now_ms};

/// Which episodes [`Catalog::episodes`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodesOf {
    /// A show's, here or not.
    Show(Uuid),
    /// A season's, here or not.
    Season(Uuid),
    /// Those with a copy in a library, of every show.
    Library(Uuid),
}

/// An episode in its place in its show.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeRow {
    pub id: Uuid,
    pub show: Uuid,
    pub show_title: String,
    /// The show's sort title, as its owner may have set it.
    pub show_sort_title: String,
    pub season: Uuid,
    /// 0 for specials.
    pub season_number: i64,
    pub season_title: String,
    /// Its number in its season: none for a file's not yet placed.
    pub number: Option<i64>,
    pub title: String,
    /// When it aired, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Milliseconds, from the provider.
    pub runtime: Option<i64>,
    /// Its copies in the libraries the profile sees, and those that play
    /// now.
    pub copies: i64,
    pub reachable: i64,
    /// Its newest copy's duration that's known, in milliseconds.
    pub duration: Option<i64>,
    /// When its first copy arrived in a library the profile sees; for
    /// [`EpisodesOf::Library`], in that library.
    pub added: Option<i64>,
    /// Whether it airs after today.
    pub to_air: bool,
    /// The episode whose file it's in (a double episode's first), when
    /// every copy of it is such a file's.
    pub follows: Option<Uuid>,
}

/// How many of a show's episodes are here and watched, for its card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShowCounts {
    /// Episodes with a copy of their own in a library the profile sees,
    /// specials apart (catalog.md#next-up) unless they're all it has here:
    /// a double episode's second, in its first's file, isn't counted.
    pub here: i64,
    /// Of them, those the profile has watched.
    pub watched: i64,
    /// Seasons with one of them, specials too.
    pub seasons: i64,
}

impl Catalog {
    /// Episodes of `of` that `access` sees, in their show's order (by
    /// season, specials last, then number; those not yet placed after, by
    /// date), or the latest to arrive first with `newest_first`; at most
    /// `limit`, or all of them.
    pub async fn episodes(
        &self,
        access: &Access,
        of: EpisodesOf,
        newest_first: bool,
        limit: Option<u32>,
    ) -> Result<Vec<EpisodeRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let (show, season, library) = match of {
            EpisodesOf::Show(id) => (Some(id), None, None),
            EpisodesOf::Season(id) => (None, Some(id), None),
            EpisodesOf::Library(id) => (None, None, Some(id)),
        };
        let today = now_ms(&self.context) / 1000;
        let limit = limit.map_or(-1, i64::from);
        Ok(sqlx::query!(
            r#"SELECT e.id AS "id!: Uuid", w.id AS "show!: Uuid", w.title AS show_title,
                      w.sort_title AS show_sort_title, s.id AS "season!: Uuid",
                      s."index" AS "season_number!: i64", s.title AS season_title,
                      e."index" AS "number?: i64", e.title, e.date, e.runtime,
                      IFNULL((SELECT SUM(lw.copies) FROM library_works lw WHERE lw.work_id = e.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "copies!: i64",
                      IFNULL((SELECT SUM(lw.reachable) FROM library_works lw WHERE lw.work_id = e.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "reachable!: i64",
                      (SELECT MIN(lw.added) FROM library_works lw WHERE lw.work_id = e.id AND lw.copies > 0
                         AND (?5 IS NULL OR lw.library_id = ?5)
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))) AS "added?: i64",
                      (SELECT c.duration FROM copies c WHERE c.work_id = e.id AND c.duration IS NOT NULL
                         ORDER BY c.added DESC LIMIT 1) AS "duration?: i64",
                      coalesce(e.date > date(?7, 'unixepoch'), 0) AS "to_air!: bool",
                      (SELECT m.work_id FROM copies f JOIN copies m ON m.id = f.part_of WHERE f.work_id = e.id
                         AND NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id AND c.part_of IS NULL)
                         ORDER BY m.added LIMIT 1) AS "follows?: Uuid"
               FROM works e JOIN works s ON s.id = e.parent_id AND s.kind = 'season' AND s."index" IS NOT NULL
               JOIN works w ON w.id = e.root_id AND w.kind = 'show'
               WHERE e.kind = 'episode'
                 AND (?3 IS NULL OR e.root_id = ?3)
                 AND (?4 IS NULL OR e.parent_id = ?4)
                 AND (?5 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id
                                            AND v.library_id = ?5 AND v.copies > 0))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?1 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY CASE WHEN ?6 THEN (SELECT MIN(lw.added) FROM library_works lw WHERE lw.work_id = e.id
                                             AND lw.copies > 0 AND (?5 IS NULL OR lw.library_id = ?5)
                                             AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                        END DESC,
                        w.sort_title, w.id, s."index" = 0, s."index", e."index" IS NULL, e."index", e.date, e.title, e.id
               LIMIT ?8"#,
            rules,
            libraries,
            show,
            season,
            library,
            newest_first,
            today,
            limit
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| EpisodeRow {
            id: r.id,
            show: r.show,
            show_title: r.show_title,
            show_sort_title: r.show_sort_title,
            season: r.season,
            season_number: r.season_number,
            season_title: r.season_title,
            number: r.number,
            title: r.title,
            date: r.date,
            runtime: r.runtime,
            copies: r.copies,
            reachable: r.reachable,
            duration: r.duration,
            added: r.added,
            to_air: r.to_air,
            follows: r.follows,
        })
        .collect())
    }

    /// How many of each of `shows`' episodes are here for `access` and
    /// watched by `profile`. Whether it sees the shows is the caller's
    /// check.
    pub async fn show_counts(
        &self,
        access: &Access,
        profile: Uuid,
        shows: &[Uuid],
    ) -> Result<HashMap<Uuid, ShowCounts>, CatalogError> {
        let wanted = crate::played::as_json(shows);
        let libraries = access.libraries_json();
        Ok(sqlx::query!(
            r#"SELECT e.root_id AS "show!: Uuid",
                      CASE WHEN SUM(s."index" <> 0) > 0 THEN SUM(s."index" <> 0) ELSE COUNT(*) END AS "here!: i64",
                      IFNULL(CASE WHEN SUM(s."index" <> 0) > 0 THEN SUM(s."index" <> 0 AND st.watched = 1)
                                  ELSE SUM(st.watched = 1) END, 0) AS "watched!: i64",
                      COUNT(DISTINCT e.parent_id) AS "seasons!: i64"
               FROM works e JOIN works s ON s.id = e.parent_id
               LEFT JOIN work_states st ON st.work_id = e.id AND st.profile_id = ?2
               WHERE e.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND e.kind = 'episode'
                 AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = e.id AND lw.copies > 0
                               AND (?3 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                 AND EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id AND c.part_of IS NULL)
               GROUP BY e.root_id"#,
            wanted,
            profile,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.show, ShowCounts { here: r.here, watched: r.watched, seasons: r.seasons }))
        .collect())
    }

    /// The shows `access` sees whose episodes `profile` has watched or
    /// played part of, the latest first, with when it last did: where a
    /// show's next episode is looked for (catalog.md#next-up).
    pub async fn shows_watching(
        &self,
        access: &Access,
        profile: Uuid,
        limit: u32,
    ) -> Result<Vec<(Uuid, i64)>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let limit = i64::from(limit);
        Ok(sqlx::query!(
            r#"SELECT w.id AS "show!: Uuid", MAX(a.at) AS "at!: i64"
               FROM (SELECT work_id, last_watched AS at FROM work_states
                       WHERE profile_id = ?1 AND watched = 1 AND last_watched IS NOT NULL
                     UNION ALL SELECT work_id, updated AS at FROM progress WHERE profile_id = ?1) a
               JOIN works e ON e.id = a.work_id AND e.kind = 'episode'
               JOIN works w ON w.id = e.root_id AND w.kind = 'show'
               WHERE (?3 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
                 AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               GROUP BY w.id ORDER BY MAX(a.at) DESC, w.id LIMIT ?2"#,
            profile,
            limit,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.show, r.at))
        .collect())
    }

    /// Where each of `works` that's a season or an episode sits: its parent
    /// and its show.
    pub async fn parents(&self, works: &[Uuid]) -> Result<HashMap<Uuid, (Uuid, Uuid)>, CatalogError> {
        let wanted = crate::played::as_json(works);
        Ok(sqlx::query!(
            r#"SELECT id AS "id!: Uuid", parent_id AS "parent!: Uuid", root_id AS "show!: Uuid" FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND kind IN ('season', 'episode')
                 AND parent_id IS NOT NULL"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.id, (r.parent, r.show)))
        .collect())
    }

    /// When each of `works` first arrived in a library `access` sees, or
    /// in `library` (a show's and a season's, their newest episode's), for
    /// those that have.
    pub async fn arrivals(
        &self,
        access: &Access,
        works: &[Uuid],
        library: Option<Uuid>,
    ) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::played::as_json(works);
        let libraries = access.libraries_json();
        Ok(sqlx::query!(
            r#"SELECT lw.work_id AS "work!: Uuid",
                      CASE WHEN w.kind IN ('show', 'season') THEN MAX(lw.added) ELSE MIN(lw.added) END AS "added!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND lw.added IS NOT NULL
                 AND (?3 IS NULL OR lw.library_id = ?3)
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               GROUP BY lw.work_id"#,
            wanted,
            libraries,
            library
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.work, r.added))
        .collect())
    }
}
