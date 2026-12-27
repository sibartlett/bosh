//! What browsing reads (catalog.md#home-and-rows): a library's works by
//! when they arrived, for its Recently Added; works by id, for rows made
//! of them (Continue Watching); and the libraries a work is in, for its
//! page. Each reads only what the profile's [`Access`] sees
//! (catalog.md#access), and counts a work's copies in the libraries it
//! sees.

use std::collections::{HashMap, HashSet, VecDeque};

use futures_util::future::try_join_all;
use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, Continuing, Library, LibraryOf, MarkedBy, ShowWatch, WorkSummary};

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
    /// that `access` doesn't see changed (it may have just been hidden), a
    /// show or season may have changed only with episodes it doesn't see, or
    /// a collection of it changed or went.
    pub unlisted: bool,
}

/// A show's or a season's episodes in a library after a change number
/// ([`Catalog::trees_changed`]).
struct TreeChanged {
    /// Whether the profile sees one that was there before.
    before: bool,
    /// Whether it sees one added since.
    since: bool,
    /// Whether one changed with the show or season, itself changed since, or
    /// after it.
    changed: bool,
    /// Whether one the profile sees changed since.
    changed_seen: bool,
}

impl TreeChanged {
    /// Whether the profile sees any of them.
    fn seen(&self) -> bool {
        self.before || self.since
    }

    /// Whether the first it sees was added since.
    fn added(&self) -> bool {
        self.since && !self.before
    }

    /// Whether the show or season may have changed only with an episode the
    /// profile doesn't see: its number is that change's, and can't say
    /// whether it changed itself before.
    fn changed_unseen(&self) -> bool {
        self.changed && !self.changed_seen
    }
}

impl LibraryChanges {
    /// Whether nothing changed in it.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && !self.more && !self.unlisted
    }
}

/// A movie or a show that lately arrived, and the library it arrived in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeArrival {
    pub work: Uuid,
    pub library: Uuid,
    /// A show's newest episode's season, when numbered.
    pub season: Option<i64>,
    /// When it came to `library`, in milliseconds since 1970.
    pub added: i64,
}

/// A work, and when it arrived ([`Catalog::recent_arrivals`]).
#[derive(Debug, Clone)]
pub struct Arrived {
    pub added: i64,
    pub work: WorkSummary,
}

impl Arrived {
    /// Where it is among them, the newest highest.
    fn place(&self) -> (i64, Uuid) {
        (self.added, self.work.id)
    }
}

/// Whose arrivals are read, and what's left out of them.
#[derive(Clone, Copy)]
struct Unseen<'a> {
    access: &'a Access,
    rules: Option<&'a str>,
    profile: Uuid,
    /// The movies and shows on its Continue Watching, as JSON.
    on_the_row: &'a str,
}

/// Before every arrival, newest first.
const FIRST: (i64, Uuid) = (i64::MAX, Uuid::max());

/// Newest first.
fn newest_first(arrivals: &mut [HomeArrival]) {
    arrivals.sort_by_key(|arrival| std::cmp::Reverse((arrival.added, arrival.work)));
}

/// First turns come from the database in batches. Only libraries that
/// contributed a title need another turn, and only after every first turn.
#[derive(Default)]
struct Carousel {
    taken: HashSet<Uuid>,
    turns: Vec<HomeArrival>,
    again: VecDeque<std::vec::IntoIter<HomeArrival>>,
}

impl Carousel {
    fn take_turn(&mut self, mut library: std::vec::IntoIter<HomeArrival>) {
        if let Some(arrival) = library.find(|arrival| self.taken.insert(arrival.work)) {
            self.turns.push(arrival);
            self.again.push_back(library);
        }
    }
}

impl Catalog {
    /// `library`'s top-level works (movies, shows…) that `access` sees,
    /// the latest to arrive first, a show by its newest episode there that
    /// it sees: the built-in Recently Added's rule. Works without an arrival
    /// (wanted, never copied in; a show with no episode it sees) aren't
    /// among them. With `marked`, of movies only those a profile has
    /// watched, or hasn't: a show's mark is its episodes', which aren't read
    /// here.
    pub async fn recently_added(
        &self,
        access: &Access,
        library: Uuid,
        marked: Option<MarkedBy>,
        limit: u32,
    ) -> Result<Vec<WorkSummary>, CatalogError> {
        let found = self.recent_arrivals(access, library, marked, limit).await?;
        Ok(found.into_iter().map(|w| w.work).collect())
    }

    /// [`Catalog::recently_added`], each with when it arrived.
    ///
    /// With rules, works are read a page at a time by their own rows' dates.
    /// A show's is its newest episode's, seen or not, so never earlier than
    /// the one it's given here: reading stops once nothing left could come
    /// before what's found.
    pub async fn recent_arrivals(
        &self,
        access: &Access,
        library: Uuid,
        marked: Option<MarkedBy>,
        limit: u32,
    ) -> Result<Vec<Arrived>, CatalogError> {
        let whole = |page: u32| usize::try_from(page).unwrap_or(usize::MAX);
        let mut found: Vec<Arrived> = Vec::new();
        let (mut from, mut page) = (FIRST, limit);
        loop {
            let mut works = self.arrived_past(access, library, marked, from, page).await?;
            let Some(last) = works.last().map(Arrived::place) else { break };
            let read_all = works.len() < whole(page);
            // One found already is past the page too when its row changed meanwhile.
            works.retain(|w| !found.iter().any(|f| f.work.id == w.work.id));
            let ids: Vec<Uuid> =
                works.iter().filter(|w| matches!(w.work.kind.as_str(), "show" | "season")).map(|w| w.work.id).collect();
            if !ids.is_empty() {
                let seen = self.shows_arrived(access, &ids, Some(&[library])).await?;
                works.retain_mut(|w| {
                    let added = seen.get(&w.work.id).copied().unwrap_or(Some(w.added));
                    w.added = added.unwrap_or(w.added);
                    added.is_some()
                });
            }
            found.extend(works);
            found.sort_unstable_by_key(|w| std::cmp::Reverse(w.place()));
            found.truncate(whole(limit));
            let full = found.len() == whole(limit) && found.last().is_some_and(|w| w.place() >= last);
            if read_all || full {
                break;
            }
            (from, page) = (last, page.saturating_mul(2));
        }
        self.shows_as_seen(access, found.iter_mut().map(|w| &mut w.work)).await?;
        Ok(found)
    }

    /// The works of [`Catalog::recent_arrivals`] by their own rows, at most
    /// `limit` past `from`: a show's date is its newest episode's, seen or
    /// not, and its counts are of every episode.
    async fn arrived_past(
        &self,
        access: &Access,
        library: Uuid,
        marked: Option<MarkedBy>,
        from: (i64, Uuid),
        limit: u32,
    ) -> Result<Vec<Arrived>, CatalogError> {
        let (from_added, from_work) = from;
        let limit = i64::from(limit);
        let (profile, watched) = MarkedBy::parts(marked);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year, lw.added AS "added!: i64",
                      (SELECT IFNULL(SUM(v.copies), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "copies!: i64",
                      (SELECT IFNULL(SUM(v.reachable), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "reachable!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.added <= ?7
                 AND (lw.added < ?7 OR lw.work_id < ?8)
                 AND (?5 IS NULL OR w.kind <> 'movie'
                      OR ?6 = EXISTS (SELECT 1 FROM work_states st WHERE st.profile_id = ?5 AND st.work_id = w.id
                                        AND st.watched = 1))
                 AND (?3 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?3)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY lw.added DESC, w.id DESC LIMIT ?2"#,
            library,
            limit,
            libraries,
            rules,
            profile,
            watched,
            from_added,
            from_work
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| Arrived {
            added: r.added,
            work: WorkSummary {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                copies: r.copies,
                reachable: r.reachable,
            },
        })
        .collect())
    }

    /// Home's carousel (catalog.md#homes-carousel): the latest movies and
    /// shows to arrive that play, at most `limit`, each once, `libraries`
    /// (those `access` sees) taking turns in their order. Without what
    /// `profile` has watched, taken off Continue Watching or has on it
    /// (`continuing`, the row as Home shows it).
    ///
    /// Whether it has watched a show goes by all `access` sees, whichever
    /// libraries are asked for.
    pub async fn home_arrivals(
        &self,
        access: &Access,
        profile: Uuid,
        libraries: &[Uuid],
        continuing: &[Continuing],
        limit: usize,
    ) -> Result<Vec<HomeArrival>, CatalogError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let on_the_row: Vec<Uuid> = continuing.iter().map(|c| c.show.unwrap_or(c.work)).collect();
        let on_the_row = crate::ids_json(&on_the_row);
        let rules = access.rules_json();
        let unseen = Unseen { access, rules: rules.as_deref(), profile, on_the_row: &on_the_row };
        let mut carousel = Carousel::default();
        // Two reads per library. A full carousel never needs a later batch.
        for batch in libraries.chunks(3) {
            let shown = batch.iter().copied().filter(|library| access.sees_library(*library));
            let arrivals = try_join_all(shown.map(|library| async move {
                let (movies, shows) = tokio::try_join!(
                    self.unseen_arrivals(unseen, library, "movie", FIRST, limit),
                    self.show_arrivals(unseen, library, limit)
                )?;
                let movies = movies.into_iter().map(|(added, work)| HomeArrival { work, library, season: None, added });
                // A library that holds both has them as one list.
                let mut both: Vec<HomeArrival> = movies.chain(shows).collect();
                newest_first(&mut both);
                Ok::<_, CatalogError>(both)
            }))
            .await?;
            for library in arrivals {
                carousel.take_turn(library.into_iter());
                if carousel.turns.len() == limit {
                    return Ok(carousel.turns);
                }
            }
        }
        while carousel.turns.len() < limit
            && let Some(library) = carousel.again.pop_front()
        {
            carousel.take_turn(library);
        }
        Ok(carousel.turns)
    }

    /// `library`'s latest shows to arrive for [`Catalog::home_arrivals`],
    /// newest first, at most `limit`, each by its newest episode there that
    /// `access` sees, has aired and plays.
    ///
    /// Read by the shows' own rows, newest first, a few at a time, so Home
    /// doesn't sort every episode it can reach on each load. A show's
    /// `added` there is its newest episode's, whether or not that one can be
    /// featured, so none past those read can be newer than it says: once
    /// `limit` found are as new, they're the ones.
    async fn show_arrivals(
        &self,
        unseen: Unseen<'_>,
        library: Uuid,
        limit: usize,
    ) -> Result<Vec<HomeArrival>, CatalogError> {
        let mut found: Vec<HomeArrival> = Vec::new();
        let mut from = FIRST;
        // Twice as many each time, for a profile that has watched them all.
        let mut page = limit.saturating_mul(2);
        loop {
            let mut shows = self.unseen_arrivals(unseen, library, "show", from, page).await?;
            let Some(last) = shows.last().copied() else { return Ok(found) };
            let ids: Vec<Uuid> = shows.iter().map(|(_, show)| *show).collect();
            let watch = self.show_watch(unseen.access, unseen.profile, &ids).await?;
            shows.retain(|(_, show)| !watch.get(show).is_some_and(ShowWatch::watched));
            for few in shows.chunks(limit.max(1)) {
                if found.get(limit.saturating_sub(1)).is_some_and(|last| (last.added, last.work) >= few[0]) {
                    return Ok(found);
                }
                found.extend(self.newest_episodes(unseen, library, few).await?);
                newest_first(&mut found);
                found.truncate(limit);
            }
            (from, page) = (last, page.saturating_mul(2));
        }
    }

    /// Each of `shows`' newest episode in `library` that `access` sees, has
    /// aired and plays, for [`Catalog::show_arrivals`].
    async fn newest_episodes(
        &self,
        unseen: Unseen<'_>,
        library: Uuid,
        shows: &[(i64, Uuid)],
    ) -> Result<Vec<HomeArrival>, CatalogError> {
        let shows: Vec<Uuid> = shows.iter().map(|(_, show)| *show).collect();
        let silent = crate::ids_json(&self.silent_episodes(unseen.access, Some(&shows), Some(library)).await?);
        let shows = crate::ids_json(&shows);
        let (rules, today) = (unseen.rules, self.context.today());
        let rows = sqlx::query!(
            r#"SELECT show AS "show!: Uuid", season AS "season?: i64", added AS "added!: i64" FROM (
                   SELECT lw.root_id AS show, season."index" AS season, lw.added,
                          ROW_NUMBER() OVER (
                              PARTITION BY lw.root_id ORDER BY lw.added DESC, season."index" DESC, w."index" DESC, w.id
                          ) AS rank
                   -- Without statistics SQLite would read the library for each show.
                   FROM json_each(?3) x
                   CROSS JOIN library_works lw INDEXED BY library_works_by_root
                       ON lw.library_id = ?1 AND lw.root_id = unhex(x.value) AND lw.kind = 'episode'
                   CROSS JOIN works w ON w.id = lw.work_id
                   LEFT JOIN works season ON season.id = w.parent_id
                   WHERE lw.reachable > 0 AND lw.added IS NOT NULL AND (w.date IS NULL OR w.date <= ?4)
                     AND lw.work_id NOT IN (SELECT unhex(value) FROM json_each(?5))
                     AND (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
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
          SELECT (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?2, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?2, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
               WHERE rank = 1"#,
            library,
            rules,
            shows,
            today,
            silent
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| HomeArrival { work: r.show, library, season: r.season, added: r.added }).collect())
    }

    /// `library`'s latest works of `kind` (`movie` or `show`) to arrive that
    /// the profile sees and that play, with when they came, newest first, at
    /// most `limit` past `from`: without the movies it has watched (a show's
    /// watched mark is its episodes'), and what's on Continue Watching or was
    /// taken off it.
    async fn unseen_arrivals(
        &self,
        unseen: Unseen<'_>,
        library: Uuid,
        kind: &str,
        from: (i64, Uuid),
        limit: usize,
    ) -> Result<Vec<(i64, Uuid)>, CatalogError> {
        let Unseen { rules, profile, on_the_row, .. } = unseen;
        let (from_added, from_work) = from;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        // INDEXED BY: read newest first until there are enough. With
        // statistics, SQLite sees that a library holds one kind, so reads and
        // sorts every movie in it instead.
        let rows = sqlx::query!(
            r#"SELECT lw.work_id AS "work!: Uuid", lw.added AS "added!: i64"
               FROM library_works lw INDEXED BY library_works_by_added CROSS JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.kind = ?3 AND lw.added <= ?6
                 AND (lw.added < ?6 OR lw.work_id < ?7)
                 AND lw.parent_id IS NULL AND lw.reachable > 0
                 AND NOT EXISTS (SELECT 1 FROM work_states s WHERE s.profile_id = ?4 AND s.work_id = lw.work_id
                                   AND (s.watched = 1 OR s.hidden = 1))
                 AND lw.work_id NOT IN (SELECT unhex(value) FROM json_each(?5))
                 AND (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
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
          SELECT (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?2, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?2, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY lw.added DESC, lw.work_id DESC LIMIT ?8"#,
            library,
            rules,
            kind,
            profile,
            on_the_row,
            from_added,
            from_work,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.added, r.work)).collect())
    }

    /// Each of `works` that's there and that `access` sees, with its
    /// copies that it gets and how many of them play now.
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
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
        for (episode, (copies, reachable)) in self.copies_seen(access, works).await? {
            if let Some(work) = found.get_mut(&episode) {
                (work.copies, work.reachable) = (copies, reachable);
            }
        }
        Ok(found)
    }

    /// Counts the shows among `works` again by the episodes `access` sees,
    /// each once however many of its libraries hold it (catalog.md#storage).
    /// `library_works` counts them for each library, those that a label or an
    /// age limit hides too. Without rules a show in one library has that
    /// count already, and its episodes aren't read. A season keeps the sum of
    /// its libraries' counts: [`Catalog::show_seasons`] has its episodes.
    pub(crate) async fn shows_as_seen(
        &self,
        access: &Access,
        works: impl Iterator<Item = &mut WorkSummary>,
    ) -> Result<(), CatalogError> {
        let mut shows: Vec<&mut WorkSummary> = works.filter(|w| w.kind == "show").collect();
        let ids = |shows: &[&mut WorkSummary]| shows.iter().map(|w| w.id).collect::<Vec<_>>();
        if access.rules().is_empty() && !shows.is_empty() {
            let several = self.in_several_libraries(access, &ids(&shows)).await?;
            shows.retain(|w| several.contains(&w.id));
        }
        if shows.is_empty() {
            return Ok(());
        }
        let ids = ids(&shows);
        let (wanted, libraries) = (crate::ids_json(&ids), access.libraries_json());
        let (rules, silent) =
            (access.rules_json(), crate::ids_json(&self.silent_episodes(access, Some(&ids), None).await?));
        let counts: HashMap<Uuid, (i64, i64)> = sqlx::query!(
            r#"SELECT v.root_id AS "show!: Uuid",
                      COUNT(DISTINCT v.work_id) FILTER (WHERE v.copies > 0) AS "copies!: i64",
                      COUNT(DISTINCT v.work_id) FILTER (WHERE v.reachable > 0
                          AND v.work_id NOT IN (SELECT unhex(value) FROM json_each(?4))) AS "reachable!: i64"
               FROM libraries b CROSS JOIN library_works v INDEXED BY library_works_by_root
                 ON v.library_id = b.id AND v.root_id IN (SELECT unhex(value) FROM json_each(?1)) AND v.kind = 'episode'
               CROSS JOIN works w ON w.id = v.work_id
               WHERE (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               GROUP BY v.root_id"#,
            wanted,
            libraries,
            rules,
            silent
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

    /// Those of `works` with a copy in more than one library that `access`
    /// sees.
    async fn in_several_libraries(&self, access: &Access, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let (wanted, libraries) = (crate::ids_json(works), access.libraries_json());
        Ok(sqlx::query_scalar!(
            r#"SELECT v.work_id AS "work!: Uuid" FROM library_works v
               WHERE v.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND v.copies > 0
                 AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               GROUP BY v.work_id HAVING COUNT(*) > 1"#,
            wanted,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect())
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
    /// begun before `since` was read but made after is told as it is. A show
    /// and a season go by the episodes `access` sees: those added with the
    /// first it sees come before the rest.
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
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.parent_id AS "parent?: Uuid", w.root_id AS "root!: Uuid",
                      IFNULL(v.added_seq > ?2, 0) AS "added!: bool"
               FROM library_works v JOIN works w ON w.id = v.work_id
               WHERE v.library_id = ?1 AND w.kind IN ('movie', 'show', 'season', 'episode')
                 AND (w.seq > ?2 OR v.added_seq > ?2
                      OR EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id AND c.seq > ?2))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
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
                             AND NOT (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))))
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
        // By the episodes seen, when some may not be: of the shows and
        // seasons changed, and of those above an episode added, which may be
        // the first of them seen.
        let (mut above, mut trees) = (Vec::new(), HashMap::new());
        if rules.is_some() {
            let changed = rows.iter().filter(|row| matches!(row.kind.as_str(), "show" | "season"));
            let mut asked: Vec<Uuid> = changed.map(|row| row.id).collect();
            let mut named: HashSet<Uuid> = asked.iter().copied().collect();
            for row in rows.iter().filter(|row| row.added && row.kind == "episode") {
                above.extend([Some(row.root), row.parent].into_iter().flatten().filter(|tree| named.insert(*tree)));
            }
            let seen = self.sees_all(access, &above).await?;
            above.retain(|tree| seen.contains(tree));
            asked.extend(&above);
            trees = self.trees_changed(access, library, since, &asked).await?;
        }
        // Each work and whether it was added, those a first episode seen adds
        // before their episodes.
        let first = above.into_iter().filter(|id| trees.get(id).is_some_and(TreeChanged::added));
        let mut told: Vec<(Uuid, bool)> = first.map(|id| (id, true)).collect();
        for row in rows {
            match trees.get(&row.id) {
                Some(tree) if tree.added() || (row.added && tree.seen()) => told.push((row.id, true)),
                Some(tree) if !tree.seen() || tree.changed_unseen() => changes.unlisted = true,
                _ => told.push((row.id, row.added)),
            }
        }
        changes.more |= told.len() > listed;
        for (work, added) in told.into_iter().take(listed) {
            if added { changes.added.push(work) } else { changes.updated.push(work) }
        }
        Ok(changes)
    }

    /// How the episodes `access` sees in `library` of each show and season
    /// among `trees` changed after change `since`; none for one with no
    /// episodes there, as one only asked for.
    async fn trees_changed(
        &self,
        access: &Access,
        library: Uuid,
        since: i64,
        trees: &[Uuid],
    ) -> Result<HashMap<Uuid, TreeChanged>, CatalogError> {
        let (trees, rules) = (crate::ids_json(trees), access.rules_json());
        // Each question up to the first episode that answers it: the rules
        // are slow to check, and a show may have a thousand.
        Ok(sqlx::query!(
            r#"WITH asked (which, by_rules) AS (
                   VALUES ('here', 0), ('before', 1), ('since', 1), ('changed', 0), ('changed_seen', 1))
               SELECT t.id AS "tree!: Uuid", MAX(asked.which = 'before') AS "before!: bool",
                      MAX(asked.which = 'since') AS "since!: bool", MAX(asked.which = 'changed') AS "changed!: bool",
                      MAX(asked.which = 'changed_seen') AS "changed_seen!: bool"
               FROM json_each(?1) x CROSS JOIN works t ON t.id = unhex(x.value) CROSS JOIN asked
               WHERE (asked.which NOT IN ('changed', 'changed_seen') OR t.seq > ?3)
                 AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_parent
                             CROSS JOIN works w ON w.id = v.work_id
                             WHERE v.library_id = ?2 AND v.kind = 'episode'
                               AND v.parent_id IN (SELECT t.id UNION ALL SELECT s.id FROM works s
                                                   WHERE s.parent_id = t.id AND t.kind = 'show')
                               AND CASE asked.which WHEN 'here' THEN 1
                                        WHEN 'before' THEN IFNULL(v.added_seq, 0) <= ?3
                                        WHEN 'since' THEN v.added_seq > ?3
                                        WHEN 'changed' THEN w.seq >= t.seq
                                        ELSE w.seq > ?3 END
                               AND (asked.by_rules = 0 OR (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))))
               GROUP BY t.id"#,
            trees,
            library,
            since,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| {
            let changed =
                TreeChanged { before: r.before, since: r.since, changed: r.changed, changed_seen: r.changed_seen };
            (r.tree, changed)
        })
        .collect())
    }

    /// The libraries `access` sees, in the shared order.
    pub async fn libraries_seen(&self, access: &Access) -> Result<Vec<Library>, CatalogError> {
        Ok(self.libraries().await?.into_iter().filter(|l| access.sees_library(l.id)).collect())
    }
}
