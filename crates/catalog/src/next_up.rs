//! Next up and Continue Watching for shows ([catalog.md](../../../specs/catalog.md#next-up)):
//! a show's episodes as a profile may play them, and the rules that say
//! which plays next. The rules are pure functions of the episodes, tested
//! on their own; the queue's show source ([playback.md](../../../specs/playback.md#the-queue))
//! and the show's page read the same ones, so they agree.
//!
//! - **The order**: the show's seasons in order, specials (season 0) after
//!   and apart. Next up is never a special after the show's own episodes,
//!   and a special played doesn't move the show's place; after a special,
//!   the next special follows it. A show with none of its own episodes
//!   aired here has its specials as its run, as its counts do.
//! - **What's passed over**: an episode not yet aired, with no copy in a
//!   library the profile sees, or hidden by its limits (left out here
//!   altogether), so a gap never stops a show. A double episode's second
//!   is one step with its first.
//! - **Where it goes on**: after the episode watched most recently, when the
//!   one after it is unwatched; through a rewatch, the one after it, seen or
//!   not; otherwise the first unwatched after the furthest watched.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::double_files::Files;
use crate::ids_json;
use crate::played::{PeopleData, Resume};
use crate::{Access, Catalog, CatalogError, ShowCounts, WorkAccess};

/// Shows looked at for Continue Watching at a time, for each card it
/// holds.
const SHOWS_PER_CARD: u32 = 3;

/// Pages of shows looked at for Continue Watching, at most: past them,
/// shows played long ago aren't read on every Home. Shows caught up
/// aren't among them.
const SHOW_PAGES: u32 = 4;

/// An episode of a show, as Next up reads it for a profile.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShowEpisode {
    pub id: Uuid,
    /// Its season's number: 0 for specials.
    pub season: i64,
    pub number: Option<i64>,
    pub title: String,
    /// When it aired, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// From the provider.
    pub runtime: Option<i64>,
    /// Aired by today, or without a date (a file's).
    pub aired: bool,
    /// It has a copy in a library the profile sees.
    pub here: bool,
    /// The episode whose file holds it (a double episode's first), when
    /// every copy of it the profile sees is such a file's: it plays, and is
    /// a step, with that one.
    pub follows: Option<Uuid>,
    pub watched: bool,
    pub times_watched: i64,
    /// Milliseconds since 1970.
    pub last_watched: Option<i64>,
    /// Its latest place to resume that's offered (not held by a mark).
    pub resume: Option<Resume>,
}

impl ShowEpisode {
    /// Season 0's.
    pub fn special(&self) -> bool {
        self.season == 0
    }

    /// A step Next up may land on: aired, here, and not a double
    /// episode's second.
    pub fn playable(&self) -> bool {
        self.aired && self.here && self.follows.is_none()
    }

    /// Seen more than once: a rewatch.
    fn rewatched(&self) -> bool {
        self.times_watched > 1
    }
}

/// Whether the show's specials are its run: none of its own episodes has
/// aired with a copy here (as [`Catalog::show_counts`] counts it).
pub fn specials_are_the_run(episodes: &[ShowEpisode]) -> bool {
    !episodes.iter().any(|e| !e.special() && e.aired && e.here)
}

/// Whether the profile has started the show: watched an episode of its
/// run.
pub fn started(episodes: &[ShowEpisode]) -> bool {
    let specials = specials_are_the_run(episodes);
    episodes.iter().any(|e| e.special() == specials && e.watched)
}

/// The first playable episode after `from` among those of the same kind
/// (specials, or the show's own), that `wanted` takes.
fn after(episodes: &[ShowEpisode], from: usize, wanted: impl Fn(&ShowEpisode) -> bool) -> Option<usize> {
    let special = episodes.get(from)?.special();
    episodes
        .iter()
        .enumerate()
        .skip(from + 1)
        .find(|(_, e)| e.special() == special && e.playable() && wanted(e))
        .map(|(at, _)| at)
}

/// The episode of the show's run watched most recently, if any: the
/// latest `last_watched`, the later in order on a tie.
fn last_watched(episodes: &[ShowEpisode]) -> Option<usize> {
    let specials = specials_are_the_run(episodes);
    episodes
        .iter()
        .enumerate()
        .filter(|(_, e)| e.special() == specials && e.watched)
        .filter_map(|(at, e)| e.last_watched.map(|when| (when, at)))
        .max()
        .map(|(_, at)| at)
}

/// Whether the show's own episode at `at`, watched most recently, is
/// part of going through the show again: seen more than once, and
/// either the show's first or the one before it in order also seen
/// again and watched just before it. A single episode seen again (a
/// favorite) isn't.
fn going_through_again(episodes: &[ShowEpisode], at: usize) -> bool {
    let this = &episodes[at];
    if !this.rewatched() {
        return false;
    }
    // A double episode's second is one step with its first: the step
    // before is the one before its first.
    let start = this.follows.and_then(|first| episodes[..at].iter().position(|e| e.id == first)).unwrap_or(at);
    let before = episodes[..start].iter().rposition(|e| e.special() == this.special() && e.playable());
    let Some(before) = before else { return true };
    let previous = &episodes[before];
    let step = |n: usize, e: &ShowEpisode| n == at || n == start || n == before || e.follows == Some(previous.id);
    // The one before it was watched again, and nothing else of the show's
    // since.
    previous.rewatched()
        && previous.last_watched.is_some_and(|when| {
            episodes.iter().enumerate().all(|(n, e)| {
                step(n, e) || e.special() != this.special() || e.last_watched.is_none_or(|other| other <= when)
            })
        })
}

/// What plays after the episode at `from` (catalog.md#next-up), going on
/// in order through a rewatch (`again`): after a special, the next
/// special; otherwise the show's next episode, unwatched, else the first
/// unwatched after the furthest the profile has gotten to. `None` when it's
/// caught up.
pub fn next_from(episodes: &[ShowEpisode], from: usize, again: bool) -> Option<usize> {
    let this = episodes.get(from)?;
    if this.special() && !specials_are_the_run(episodes) {
        return after(episodes, from, |_| true);
    }
    let next = after(episodes, from, |_| true);
    if again {
        return next;
    }
    if let Some(next) = next.filter(|n| !episodes[*n].watched) {
        return Some(next);
    }
    let furthest = episodes
        .iter()
        .enumerate()
        .filter(|(_, e)| e.special() == this.special() && e.watched)
        .map(|(at, _)| at)
        .max()
        .unwrap_or(0);
    after(episodes, from.max(furthest), |e| !e.watched)
}

/// The show's next episode for the profile (catalog.md#next-up): after the
/// episode of its run it watched most recently. `None` when it hasn't
/// watched one, or it's caught up.
pub fn next_up(episodes: &[ShowEpisode]) -> Option<usize> {
    let last = last_watched(episodes)?;
    next_from(episodes, last, going_through_again(episodes, last))
}

/// The show's first episode to play: its own first playable, else its
/// first special.
pub fn first_episode(episodes: &[ShowEpisode]) -> Option<usize> {
    let first = |special: bool| episodes.iter().position(|e| e.special() == special && e.playable());
    first(false).or_else(|| first(true))
}

/// What a show offers to watch on: the episode part way through, when
/// that's the newest or the next one, else its next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowPlace {
    /// Part way through: resume it.
    Resume(usize),
    /// Its next episode, resumed when it was left part way before the one
    /// last finished, else begun.
    Next { at: usize, resumes: bool },
}

impl ShowPlace {
    /// The episode it names.
    pub fn at(self) -> usize {
        match self {
            Self::Resume(at) | Self::Next { at, .. } => at,
        }
    }
}

/// Whether an episode of the same kind as `this` (specials, or the show's
/// own) was finished or marked watched after `when`.
fn finished_since(episodes: &[ShowEpisode], this: &ShowEpisode, when: i64) -> bool {
    episodes
        .iter()
        .any(|e| e.special() == this.special() && e.watched && e.last_watched.is_some_and(|other| other > when))
}

/// Whether the place kept in `this` one is an old rewatch's: the episode was
/// seen before, and another of its kind was finished since. What comes to it
/// in turn (the show's Play, a queue) begins it.
fn old_rewatch(episodes: &[ShowEpisode], this: &ShowEpisode) -> bool {
    this.watched && this.resume.is_some_and(|r| finished_since(episodes, this, r.updated))
}

/// Whether what comes to `this` one in turn goes on from its place: one left
/// in this viewing, or the first time through, whatever was finished since.
fn goes_on(episodes: &[ShowEpisode], this: &ShowEpisode) -> bool {
    this.resume.is_some() && !old_rewatch(episodes, this)
}

/// The show's place for Continue Watching, and when it was made: the
/// episode it last stopped part way, when it stopped there after it last
/// finished one, else its next episode, resumed where it was left before
/// that. One being seen again counts while it's the last played of its
/// kind, so an old rewatch never holds the show back. `None` when there's
/// neither.
pub fn show_place(episodes: &[ShowEpisode]) -> Option<(ShowPlace, i64)> {
    let resumed = episodes
        .iter()
        .enumerate()
        .filter(|(_, e)| e.here && goes_on(episodes, e))
        .filter_map(|(at, e)| e.resume.map(|r| (r.updated, at)))
        .max();
    let last = last_watched(episodes).and_then(|at| episodes[at].last_watched);
    match (resumed, last) {
        (Some((when, at)), last) if last.is_none_or(|last| when >= last) => Some((ShowPlace::Resume(at), when)),
        (_, Some(last)) => {
            next_up(episodes).map(|at| (ShowPlace::Next { at, resumes: goes_on(episodes, &episodes[at]) }, last))
        }
        _ => None,
    }
}

/// The episodes that follow on from the episode at `from`, by
/// [`next_from`] and then in order (seen ones passed over unless going
/// through again): the queue's show source. From nowhere, the show's
/// place, else its first episode.
pub fn following(episodes: &[ShowEpisode], from: Option<(usize, bool)>) -> Vec<usize> {
    let (first, again) = match from {
        Some((at, again)) => (next_from(episodes, at, again), again),
        None => match show_place(episodes) {
            Some((place, _)) => {
                // Through a rewatch, it goes on through it.
                let again = episodes[place.at()].watched
                    || last_watched(episodes).is_some_and(|last| going_through_again(episodes, last));
                (Some(place.at()), again)
            }
            None => (first_episode(episodes), false),
        },
    };
    let specials = specials_are_the_run(episodes);
    let mut found = Vec::new();
    let mut at = first;
    while let Some(here) = at {
        found.push(here);
        at = if episodes[here].special() && !specials {
            after(episodes, here, |_| true)
        } else {
            after(episodes, here, |e| again || !e.watched)
        };
    }
    found
}

/// When any of `episodes` was last finished, marked or stopped part way.
fn latest(episodes: &[ShowEpisode]) -> i64 {
    episodes.iter().flat_map(|e| [e.last_watched, e.resume.map(|r| r.updated)]).flatten().max().unwrap_or(0)
}

/// A card of Continue Watching (catalog.md#home-and-rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Continuing {
    /// The movie, episode or other work to play.
    pub work: Uuid,
    /// An episode's show.
    pub show: Option<Uuid>,
    /// A show's next episode, not begun ("Next episode"), rather than one
    /// part way through.
    pub next: bool,
    /// When it was last played, in milliseconds since 1970.
    pub at: i64,
}

impl Catalog {
    /// `show`'s episodes that `access` sees, in order (its seasons, then
    /// specials), with `profile`'s state on each: what Next up reads.
    pub async fn show_episodes(
        &self,
        access: &Access,
        profile: Uuid,
        show: Uuid,
    ) -> Result<Vec<ShowEpisode>, CatalogError> {
        self.show_episodes_in(access, access, profile, show).await
    }

    /// [`Catalog::show_episodes`] here in `access`'s libraries. A double
    /// file's go by all the profile sees (`all`), as they do elsewhere.
    async fn show_episodes_in(
        &self,
        access: &Access,
        all: &Access,
        profile: Uuid,
        show: Uuid,
    ) -> Result<Vec<ShowEpisode>, CatalogError> {
        let today = self.context.today();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let all = all.libraries_json();
        let mut read = self.db.read().begin().await?;
        let mut episodes: Vec<ShowEpisode> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", s."index" AS "season!: i64", w."index" AS "number?: i64", w.title,
                      w.date, w.runtime AS "runtime?: i64",
                      (w.date IS NULL OR w.date <= ?4) AS "aired!: bool",
                      EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.copies > 0
                        AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))) AS "here!: bool",
                      (SELECT m.work_id
                        FROM copies f JOIN copies m ON m.id = f.part_of
                        WHERE f.work_id = w.id AND f.part_of IS NOT NULL
                          AND (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = f.part_of OR y.part_of = IFNULL(f.part_of, f.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                          AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                               AND (?6 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?6))))
                               FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                               WHERE p.copy_id = f.id)
                          AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id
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
                                    AND (?6 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?6))))
                                    FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                                    WHERE p.copy_id = o.id))
                        ORDER BY m.added, m.id LIMIT 1) AS "follows?: Uuid",
                      COALESCE(st.watched, 0) AS "watched!: bool", COALESCE(st.times_watched, 0) AS "times!: i64",
                      st.last_watched
               FROM works w JOIN works s ON s.id = w.parent_id
               LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = ?3
               WHERE w.root_id = ?1 AND w.kind = 'episode' AND s."index" IS NOT NULL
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY s."index" = 0, s."index", w."index" IS NULL, w."index", w.date, w.title, w.id"#,
            show,
            libraries,
            profile,
            today,
            rules,
            all
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|r| ShowEpisode {
            id: r.id,
            season: r.season,
            number: r.number,
            title: r.title,
            date: r.date,
            runtime: r.runtime,
            aired: r.aired,
            here: r.here,
            follows: r.follows,
            watched: r.watched,
            times_watched: r.times,
            last_watched: r.last_watched,
            resume: None,
        })
        .collect();
        // A place held by a mark isn't offered, as `people_data` reads it.
        let resumes = sqlx::query!(
            r#"SELECT p.work_id AS "work!: Uuid", p.position, p.updated, p.duration AS "duration?: i64"
               FROM resume_places p JOIN works w ON w.id = p.work_id
               WHERE p.profile_id = ?1 AND w.root_id = ?2 AND w.kind = 'episode'
               ORDER BY p.updated"#,
            profile,
            show
        )
        .fetch_all(&mut *read)
        .await?;
        let at: HashMap<Uuid, usize> = episodes.iter().enumerate().map(|(n, e)| (e.id, n)).collect();
        for row in resumes {
            let Some(episode) = at.get(&row.work).and_then(|n| episodes.get_mut(*n)) else { continue };
            let held = episode.watched && episode.last_watched.is_none_or(|when| row.updated <= when);
            if !held {
                episode.resume = Some(Resume { position: row.position, duration: row.duration, updated: row.updated });
            }
        }
        Ok(episodes)
    }

    /// Whether `work`, come to in turn as a queue's next title, begins from
    /// its start though `profile` has a place in it: an old rewatch's, which
    /// its show's Play passes by too (catalog.md#next-up). A film has no such
    /// place, nor has an episode not seen before, resumed whatever was
    /// finished since.
    pub async fn begins_in_turn(&self, access: &Access, profile: Uuid, work: Uuid) -> Result<bool, CatalogError> {
        let data = self.people_data(profile, &[work]).await?;
        Ok(self.begin_in_turn(access, profile, &data).await?.contains(&work))
    }

    /// Those of the works in `data`, as [`Catalog::people_data`] read it for
    /// `profile`, that [`Catalog::begins_in_turn`]: each show read once.
    pub async fn begin_in_turn(
        &self,
        access: &Access,
        profile: Uuid,
        data: &HashMap<Uuid, PeopleData>,
    ) -> Result<HashSet<Uuid>, CatalogError> {
        let again: Vec<Uuid> = data.iter().filter(|(_, d)| d.watched && d.resume.is_some()).map(|(w, _)| *w).collect();
        if again.is_empty() {
            return Ok(HashSet::new());
        }
        let shows: HashSet<Uuid> = self.parents(&again).await?.into_values().map(|(_, show)| show).collect();
        let mut begin = HashSet::new();
        for show in shows {
            let episodes = self.show_episodes(access, profile, show).await?;
            begin.extend(episodes.iter().filter(|e| again.contains(&e.id) && old_rewatch(&episodes, e)).map(|e| e.id));
        }
        Ok(begin)
    }

    /// `show`'s episodes for each of `profiles`, as [`Catalog::show_episodes`]
    /// gives them for the profile and its access, read once for them all:
    /// the ranking of background work asks for every profile with a place
    /// in the show.
    pub async fn shows_episodes_for(
        &self,
        show: Uuid,
        profiles: &[(Uuid, &Access)],
    ) -> Result<Vec<(Uuid, Vec<ShowEpisode>)>, CatalogError> {
        if profiles.is_empty() {
            return Ok(Vec::new());
        }
        let today = self.context.today();
        let ids: Vec<Uuid> = profiles.iter().map(|(p, _)| *p).collect();
        let wanted = ids_json(&ids);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.parent_id AS "season_id!: Uuid", s."index" AS "season!: i64",
                      w."index" AS "number?: i64", w.title, w.date, w.runtime AS "runtime?: i64", w.min_age,
                      (w.date IS NULL OR w.date <= ?2) AS "aired!: bool"
               FROM works w JOIN works s ON s.id = w.parent_id
               WHERE w.root_id = ?1 AND w.kind = 'episode' AND s."index" IS NOT NULL
               ORDER BY s."index" = 0, s."index", w."index" IS NULL, w."index", w.date, w.title, w.id"#,
            show,
            today
        )
        .fetch_all(&mut *read)
        .await?;
        // Each episode's libraries with a copy of it.
        let mut libraries: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for r in sqlx::query!(
            r#"SELECT lw.work_id AS "work!: Uuid", lw.library_id AS "library!: Uuid" FROM library_works lw
                   JOIN works w ON w.id = lw.work_id
               WHERE w.root_id = ?1 AND w.kind = 'episode' AND lw.copies > 0"#,
            show
        )
        .fetch_all(&mut *read)
        .await?
        {
            libraries.entry(r.work).or_default().push(r.library);
        }
        let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
        let files = Files::read(&mut read, Some(&ids)).await?;
        // Labels: the show's, and its seasons' and episodes' own.
        let mut labels: HashMap<Uuid, Vec<String>> = HashMap::new();
        for r in sqlx::query!(
            r#"SELECT t.work_id AS "work!: Uuid", t.value FROM work_tags t JOIN works w ON w.id = t.work_id
               WHERE w.root_id = ?1 AND t.kind = 'label'"#,
            show
        )
        .fetch_all(&mut *read)
        .await?
        {
            labels.entry(r.work).or_default().push(r.value);
        }
        let mut states: HashMap<(Uuid, Uuid), (bool, i64, Option<i64>)> = HashMap::new();
        for r in sqlx::query!(
            r#"SELECT st.profile_id AS "profile!: Uuid", st.work_id AS "work!: Uuid",
                      COALESCE(st.watched, 0) AS "watched!: bool", COALESCE(st.times_watched, 0) AS "times!: i64",
                      st.last_watched
               FROM work_states st JOIN works w ON w.id = st.work_id
               WHERE w.root_id = ?1 AND w.kind = 'episode'
                 AND st.profile_id IN (SELECT unhex(value) FROM json_each(?2))"#,
            show,
            wanted
        )
        .fetch_all(&mut *read)
        .await?
        {
            states.insert((r.profile, r.work), (r.watched, r.times, r.last_watched));
        }
        let resumes = sqlx::query!(
            r#"SELECT p.profile_id AS "profile!: Uuid", p.work_id AS "work!: Uuid", p.position, p.updated,
                      p.duration AS "duration?: i64"
               FROM resume_places p JOIN works w ON w.id = p.work_id
               WHERE w.root_id = ?1 AND w.kind = 'episode'
                 AND p.profile_id IN (SELECT unhex(value) FROM json_each(?2))
               ORDER BY p.updated"#,
            show,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        drop(read);
        let none = Vec::new();
        let show_labels = labels.get(&show).unwrap_or(&none);
        let mut out = Vec::with_capacity(profiles.len());
        for (profile, access) in profiles {
            let allowed: HashSet<Uuid> = rows
                .iter()
                .filter(|r| {
                    let own = [labels.get(&r.id), labels.get(&r.season_id)].into_iter().flatten().flatten().cloned();
                    access.allows(&WorkAccess {
                        kind: "episode".to_owned(),
                        min_age: r.min_age.and_then(|a| u8::try_from(a).ok()),
                        labels: show_labels.clone(),
                        own_labels: own.collect(),
                    })
                })
                .map(|r| r.id)
                .collect();
            let mut episodes: Vec<ShowEpisode> = rows
                .iter()
                .filter(|r| allowed.contains(&r.id) && files.sees(access, &allowed, r.id))
                .map(|r| {
                    let (watched, times_watched, last_watched) =
                        states.get(&(*profile, r.id)).copied().unwrap_or((false, 0, None));
                    ShowEpisode {
                        id: r.id,
                        season: r.season,
                        number: r.number,
                        title: r.title.clone(),
                        date: r.date.clone(),
                        runtime: r.runtime,
                        aired: r.aired,
                        here: libraries.get(&r.id).is_some_and(|l| l.iter().any(|l| access.sees_library(*l))),
                        follows: files.follows(access, &allowed, r.id),
                        watched,
                        times_watched,
                        last_watched,
                        resume: None,
                    }
                })
                .collect();
            let at: HashMap<Uuid, usize> = episodes.iter().enumerate().map(|(n, e)| (e.id, n)).collect();
            for row in resumes.iter().filter(|r| r.profile == *profile) {
                let Some(episode) = at.get(&row.work).and_then(|n| episodes.get_mut(*n)) else { continue };
                let held = episode.watched && episode.last_watched.is_none_or(|when| row.updated <= when);
                if !held {
                    episode.resume =
                        Some(Resume { position: row.position, duration: row.duration, updated: row.updated });
                }
            }
            out.push((*profile, episodes));
        }
        Ok(out)
    }

    /// The episodes of `show` (or of its season `season`) that marking it
    /// covers, as `access` sees them: those aired with a copy here; the
    /// whole show's leave specials out, unless they're its run
    /// (catalog.md#next-up).
    pub async fn episodes_to_mark(
        &self,
        access: &Access,
        profile: Uuid,
        show: Uuid,
        season: Option<i64>,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let episodes = self.show_episodes(access, profile, show).await?;
        let specials = specials_are_the_run(&episodes);
        Ok(episodes
            .into_iter()
            .filter(|e| e.aired && e.here && season.map_or(e.special() == specials, |n| e.season == n))
            .map(|e| e.id)
            .collect())
    }

    /// Continue Watching for `profile`, as `access` sees it, the latest
    /// first (catalog.md#home-and-rows): movies and other works part way
    /// through, and each show's place, an episode part way or its next
    /// one. Works and shows taken off it stay off until played again. A
    /// show's next episode goes by all the profile sees (`all`), whichever
    /// libraries the row is of (`access`).
    pub async fn continue_watching(
        &self,
        access: &Access,
        all: &Access,
        profile: Uuid,
        limit: u32,
    ) -> Result<Vec<Continuing>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let limit_i = i64::from(limit);
        let mut cards: Vec<Continuing> = sqlx::query!(
            r#"SELECT p.work_id AS "work!: Uuid", MAX(p.updated) AS "at!: i64" FROM progress p
               JOIN works w ON w.id = p.work_id
               LEFT JOIN work_states s ON s.profile_id = p.profile_id AND s.work_id = p.work_id
               WHERE p.profile_id = ?1 AND w.kind <> 'episode' AND COALESCE(s.hidden, 0) = 0
                 AND NOT (COALESCE(s.watched, 0) = 1 AND p.updated <= COALESCE(s.last_watched, p.updated))
                 AND (?3 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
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
               GROUP BY p.work_id ORDER BY MAX(p.updated) DESC, p.work_id LIMIT ?2"#,
            profile,
            limit_i,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| Continuing { work: r.work, show: None, next: false, at: r.at })
        .collect();
        // The shows whose episodes it played or marked most recently, that
        // it sees and hasn't taken off.
        // Looked at a page at a time, till the cards are found or the shows
        // run out (SHOW_PAGES at most). A show sure to have nothing to offer
        // (caught up) isn't read, so caught-up shows played since don't
        // push one in progress past the pages; one Next up's rules find
        // nothing in gives no card.
        let today = self.context.today();
        let page = i64::from(limit.saturating_mul(SHOWS_PER_CARD).max(1));
        let mut offset = 0_i64;
        let mut found = 0;
        // A show moved up between pages is read once.
        let mut read = HashSet::new();
        for _ in 0..SHOW_PAGES {
            if found >= limit {
                break;
            }
            let shows = sqlx::query!(
                r#"SELECT w.id AS "show!: Uuid", MAX(x.at) AS "at!: i64" FROM (
                   SELECT work_id, last_watched AS at FROM work_states
                   WHERE profile_id = ?1 AND last_watched IS NOT NULL
                   UNION ALL SELECT work_id, updated FROM progress WHERE profile_id = ?1) x
               -- CROSS JOIN keeps the profile's few plays first: without it,
               -- SQLite may read every episode and look each up among them.
               CROSS JOIN works e ON e.id = x.work_id AND e.kind = 'episode'
               JOIN works w ON w.id = e.root_id
               WHERE -- Only what it did on episodes it sees, as Next up reads them.
                 -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                 AND COALESCE((SELECT h.hidden FROM work_states h WHERE h.profile_id = ?1 AND h.work_id = w.id), 0) = 0
                 -- Not one sure to have no card: caught up on what's aired here,
                 -- nothing seen again (a rewatch goes on through seen ones) and
                 -- nothing part way. Next up's rules decide the rest.
                 AND (EXISTS (SELECT 1 FROM progress pp JOIN works pe ON pe.id = pp.work_id
                              WHERE pp.profile_id = ?1 AND pe.root_id = w.id AND pe.kind = 'episode')
                      OR EXISTS (SELECT 1 FROM works pe JOIN work_states ps ON ps.work_id = pe.id AND ps.profile_id = ?1
                                 WHERE pe.root_id = w.id AND pe.kind = 'episode' AND ps.times_watched > 1)
                      OR EXISTS (SELECT 1 FROM works pe
                                 LEFT JOIN work_states ps ON ps.work_id = pe.id AND ps.profile_id = ?1
                                 WHERE pe.root_id = w.id AND pe.kind = 'episode' AND COALESCE(ps.watched, 0) = 0
                                   AND (pe.date IS NULL OR pe.date <= ?6)
                                   AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = pe.id AND lw.copies > 0
                                     AND (?3 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?3))))))
                 AND (?3 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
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
               GROUP BY w.id ORDER BY MAX(x.at) DESC, w.id LIMIT ?2 OFFSET ?5"#,
                profile,
                page,
                libraries,
                rules,
                offset,
                today
            )
            .fetch_all(self.db.read())
            .await?;
            let last_page = i64::try_from(shows.len()).unwrap_or(0) < page;
            offset += page;
            for show in shows {
                if found >= limit {
                    break;
                }
                if !read.insert(show.show) {
                    continue;
                }
                let episodes = self.show_episodes_in(access, all, profile, show.show).await?;
                if let Some((place, at)) = show_place(&episodes) {
                    // Its next episode is dated by the latest play or mark
                    // of the episodes it sees, specials' too.
                    let (next, at) = match place {
                        ShowPlace::Resume(_) => (false, at),
                        ShowPlace::Next { resumes, .. } => (!resumes, at.max(latest(&episodes))),
                    };
                    cards.push(Continuing { work: episodes[place.at()].id, show: Some(show.show), next, at });
                    found += 1;
                }
            }
            if last_page {
                break;
            }
        }
        cards.sort_by(|a, b| b.at.cmp(&a.at).then(a.work.cmp(&b.work)));
        cards.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(cards)
    }

    /// How many of each of `shows`' own episodes (specials apart, unless
    /// they're all it has) have aired with a copy here, as `access` sees
    /// them, and how many of those `profile` has watched: its watch state
    /// (catalog.md#a-shows-watch-state). A show with none is left out.
    /// Whether it sees the shows is the caller's check.
    pub async fn show_counts(
        &self,
        access: &Access,
        profile: Uuid,
        shows: &[Uuid],
    ) -> Result<HashMap<Uuid, ShowCounts>, CatalogError> {
        Ok(self.show_watch(access, profile, shows).await?.into_iter().map(|(show, w)| (show, w.counts())).collect())
    }

    /// The show `season` is of, and its number; `None` when it isn't a
    /// season.
    pub async fn show_of_season(&self, season: Uuid) -> Result<Option<(Uuid, i64)>, CatalogError> {
        Ok(sqlx::query!(
            r#"SELECT root_id AS "show!: Uuid", "index" AS "number!: i64" FROM works
               WHERE id = ?1 AND kind = 'season' AND "index" IS NOT NULL"#,
            season
        )
        .fetch_optional(self.db.read())
        .await?
        .map(|r| (r.show, r.number)))
    }

    /// The episodes `work` shares a file with (a double episode's other
    /// half) that `access` sees: marked with it, as they play as one.
    pub async fn played_with_seen(&self, access: &Access, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // Every episode in a file it sees is one it sees.
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT b.work_id AS "with!: Uuid"
               FROM visible_copies a JOIN copies b ON b.id <> a.id
                 AND (b.part_of = a.id OR a.part_of = b.id OR (a.part_of IS NOT NULL AND b.part_of = a.part_of))
               WHERE a.work_id = ?1 AND b.work_id <> a.work_id
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                      JOIN locations l ON l.id = f.location_id WHERE p.copy_id = a.id
                      AND l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = a.part_of OR y.part_of = IFNULL(a.part_of, a.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))"#,
            work,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?)
    }
}

/// What a show's Play plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowNext {
    pub episode: ShowEpisode,
    pub why: NextWhy,
    /// It goes on from its place, rather than from its start.
    pub resumes: bool,
}

/// Why a show's Play plays the episode it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextWhy {
    /// Part way through: Resume.
    Resume,
    /// Its next episode.
    Next,
    /// Not begun: its first.
    Start,
    /// Caught up: from the first again.
    CaughtUp,
}

/// What `episodes`' show's Play plays: its place, else its first episode
/// (caught up, when it has watched one), each resumed where it was left the
/// first time.
pub fn show_next(episodes: &[ShowEpisode]) -> Option<ShowNext> {
    let (at, why) = match show_place(episodes) {
        Some((ShowPlace::Resume(at) | ShowPlace::Next { at, resumes: true }, _)) => (at, NextWhy::Resume),
        Some((ShowPlace::Next { at, resumes: false }, _)) => (at, NextWhy::Next),
        None => (first_episode(episodes)?, if started(episodes) { NextWhy::CaughtUp } else { NextWhy::Start }),
    };
    Some(ShowNext { episode: episodes[at].clone(), why, resumes: goes_on(episodes, &episodes[at]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An episode: season, number, and here and aired.
    fn ep(season: i64, number: i64) -> ShowEpisode {
        ShowEpisode {
            id: Uuid::from_u128(u128::try_from(season * 100 + number).unwrap()),
            season,
            number: Some(number),
            aired: true,
            here: true,
            ..ShowEpisode::default()
        }
    }

    fn seen(mut e: ShowEpisode, when: i64) -> ShowEpisode {
        e.watched = true;
        e.times_watched = 1;
        e.last_watched = Some(when);
        e
    }

    fn again(mut e: ShowEpisode, when: i64) -> ShowEpisode {
        e = seen(e, when);
        e.times_watched = 2;
        e
    }

    /// Stopped part way at `updated`.
    fn part(e: ShowEpisode, updated: i64) -> ShowEpisode {
        ShowEpisode { resume: Some(Resume { position: 600_000, duration: Some(2_400_000), updated }), ..e }
    }

    fn code(episodes: &[ShowEpisode], at: Option<usize>) -> Option<(i64, i64)> {
        at.map(|at| (episodes[at].season, episodes[at].number.unwrap()))
    }

    #[test]
    fn next_up_is_the_one_after_the_last_watched() {
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 20), ep(1, 3), ep(2, 1)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 3)));
        // Across seasons.
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 20), ep(2, 1)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((2, 1)));
        // Nothing watched: no next up; caught up: none.
        assert_eq!(next_up(&[ep(1, 1)]), None);
        assert_eq!(next_up(&[seen(ep(1, 1), 1), seen(ep(1, 2), 2)]), None);
    }

    #[test]
    fn missing_and_to_air_episodes_are_passed_over() {
        let missing = ShowEpisode { here: false, ..ep(1, 2) };
        let to_air = ShowEpisode { aired: false, ..ep(1, 4) };
        let episodes = vec![seen(ep(1, 1), 10), missing, ep(1, 3), to_air];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 3)));
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 3), 20), ShowEpisode { aired: false, ..ep(1, 4) }];
        assert_eq!(next_up(&episodes), None, "only a to-air episode left: caught up");
    }

    #[test]
    fn a_double_episode_is_one_step() {
        let first = ep(1, 1);
        let second = ShowEpisode { follows: Some(first.id), ..ep(1, 2) };
        let episodes = vec![seen(first.clone(), 10), seen(second.clone(), 10), ep(1, 3)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 3)));
        // The pair's first is next, never its second.
        let episodes = vec![seen(ep(1, 0), 5), first, second, ep(1, 3)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 1)));
    }

    #[test]
    fn specials_stay_out_of_next_up() {
        // Specials come after the show's own seasons.
        let episodes = vec![seen(ep(1, 1), 10), ep(1, 2), seen(ep(0, 1), 50), ep(0, 2)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 2)), "a special played doesn't move the place");
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 20), ep(0, 1)];
        assert_eq!(next_up(&episodes), None, "never a special after the show's own");
        // After a special, the next special.
        let episodes = vec![ep(1, 1), seen(ep(0, 1), 50), seen(ep(0, 2), 5), ep(0, 3)];
        assert_eq!(code(&episodes, next_from(&episodes, 1, false)), Some((0, 2)), "seen or not");
        assert_eq!(code(&episodes, next_from(&episodes, 3, false)), None);
    }

    #[test]
    fn a_show_with_only_specials_here_goes_through_them() {
        // Its own episodes missing: its specials are its run.
        let missing = ShowEpisode { here: false, ..ep(1, 1) };
        let episodes = vec![missing.clone(), seen(ep(0, 1), 10), seen(ep(0, 2), 20), ep(0, 3)];
        assert!(specials_are_the_run(&episodes) && started(&episodes));
        assert_eq!(code(&episodes, next_up(&episodes)), Some((0, 3)));
        assert!(matches!(show_place(&episodes), Some((ShowPlace::Next { at: 3, resumes: false }, 20))));
        // Past a seen one, to the first unwatched.
        let episodes = vec![missing, seen(ep(0, 1), 10), seen(ep(0, 2), 5), ep(0, 3)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((0, 3)));
        assert_eq!(following(&episodes, Some((1, false))), vec![3]);
        // One of its own here: specials are apart again.
        let episodes = vec![ep(1, 1), seen(ep(0, 1), 10), ep(0, 2)];
        assert!(!specials_are_the_run(&episodes) && !started(&episodes));
        assert_eq!(next_up(&episodes), None);
    }

    #[test]
    fn a_rewatch_goes_on_in_order() {
        // Going through again: the one after, seen or not.
        let episodes = vec![again(ep(1, 1), 100), again(ep(1, 2), 110), seen(ep(1, 3), 30), ep(1, 4)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 3)));
        // Starting again from the first goes on too.
        let episodes = vec![again(ep(1, 1), 100), seen(ep(1, 2), 20), ep(1, 3)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 2)));
    }

    #[test]
    fn otherwise_the_first_unwatched_after_the_furthest() {
        // A favorite seen again: back to where it had gotten to.
        let episodes = vec![seen(ep(1, 1), 10), again(ep(1, 2), 100), seen(ep(1, 3), 30), seen(ep(1, 4), 40), ep(1, 5)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 5)));
        // A gap filled: on from the furthest.
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 100), seen(ep(1, 3), 30), ep(1, 4)];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 4)));
        // A favorite double episode seen again is one step, not a rewatch
        // of the show.
        let first = ep(1, 2);
        let second = ShowEpisode { follows: Some(first.id), ..ep(1, 3) };
        let episodes = vec![
            seen(ep(1, 1), 10),
            again(first, 100),
            again(second, 100),
            seen(ep(1, 4), 40),
            seen(ep(1, 5), 50),
            ep(1, 6),
        ];
        assert_eq!(code(&episodes, next_up(&episodes)), Some((1, 6)));
    }

    #[test]
    fn continue_watching_offers_the_newest_place() {
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 20), part(ep(1, 3), 50), ep(1, 4)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(2), 50)));
        // Finished another since: its next episode.
        let episodes = vec![seen(ep(1, 1), 10), seen(ep(1, 2), 90), part(ep(1, 3), 50), ep(1, 4)];
        assert_eq!(
            show_place(&episodes),
            Some((ShowPlace::Next { at: 2, resumes: true }, 90)),
            "resumed where it was left"
        );
        // The next one never begun, whatever was left elsewhere.
        let episodes = vec![part(ep(1, 1), 50), seen(ep(1, 2), 90), ep(1, 3)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Next { at: 2, resumes: false }, 90)));
        // Never started: none.
        assert_eq!(show_place(&[ep(1, 1)]), None);
    }

    #[test]
    fn a_rewatchs_place_counts_while_its_the_last_play() {
        // Seen again and stopped after everything finished.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(1, 2), 20), ep(1, 3)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(0), 50)));
        assert_eq!(show_next(&episodes).unwrap().why, NextWhy::Resume);
        assert_eq!(following(&episodes, None)[..3], [0, 1, 2], "on through it, seen or not");
        // Another finished since: the show goes on from that one.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(1, 2), 60), ep(1, 3)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Next { at: 2, resumes: false }, 60)));
        // Another stopped part way since: that one.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(1, 2), 20), part(ep(1, 3), 70)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(2), 70)));
        // Caught up: only while it's the last played.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(1, 2), 20)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(0), 50)));
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(1, 2), 60)];
        assert_eq!(show_place(&episodes), None);
        // A copy gone from here has no place to offer.
        let gone = ShowEpisode { here: false, ..part(seen(ep(1, 1), 10), 50) };
        assert_eq!(
            show_place(&[gone, seen(ep(1, 2), 20), ep(1, 3)]),
            Some((ShowPlace::Next { at: 2, resumes: false }, 20))
        );
    }

    #[test]
    fn only_a_place_the_show_has_gone_on_past_is_an_old_rewatchs() {
        // Come to in turn, the seen one stopped before another was finished begins again.
        let episodes = vec![seen(ep(1, 1), 60), part(seen(ep(1, 2), 20), 50), ep(1, 3)];
        assert!(old_rewatch(&episodes, &episodes[1]));
        // Stopped since: this viewing's place.
        let episodes = vec![seen(ep(1, 1), 60), part(seen(ep(1, 2), 20), 70), ep(1, 3)];
        assert!(!old_rewatch(&episodes, &episodes[1]));
        // Not seen before, it's a first viewing's place whenever that was; without one there's none.
        let episodes = vec![seen(ep(1, 1), 60), part(ep(1, 2), 50), seen(ep(1, 3), 10)];
        assert!(!old_rewatch(&episodes, &episodes[1]) && !old_rewatch(&episodes, &episodes[2]));
        // A special finished since is no going on.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), seen(ep(0, 1), 60)];
        assert!(!old_rewatch(&episodes, &episodes[0]));
    }

    #[test]
    fn a_special_seen_again_gives_way_to_later_specials_and_the_shows_own() {
        // A special finished since doesn't move an episode's place.
        let episodes = vec![part(seen(ep(1, 1), 10), 50), ep(1, 2), seen(ep(0, 1), 60)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(0), 50)));
        // A special's own place yields to one finished since, of either kind.
        let special = part(seen(ep(0, 1), 15), 50);
        let episodes = vec![seen(ep(1, 1), 10), ep(1, 2), special.clone(), ep(0, 2)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Resume(2), 50)));
        let episodes = vec![seen(ep(1, 1), 10), ep(1, 2), special.clone(), seen(ep(0, 2), 60)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Next { at: 1, resumes: false }, 10)));
        let episodes = vec![seen(ep(1, 1), 60), ep(1, 2), special, ep(0, 2)];
        assert_eq!(show_place(&episodes), Some((ShowPlace::Next { at: 1, resumes: false }, 60)));
    }

    #[test]
    fn play_starts_or_starts_again() {
        let episodes = vec![ep(0, 1), ep(1, 1), ep(1, 2)];
        let first = show_next(&episodes).unwrap();
        assert_eq!((first.episode.season, first.why), (1, NextWhy::Start));
        let episodes = vec![seen(ep(1, 1), 1), seen(ep(1, 2), 2)];
        assert_eq!(show_next(&episodes).unwrap().why, NextWhy::CaughtUp);
        assert_eq!(show_next(&[ShowEpisode { here: false, ..ep(1, 1) }]), None);
        // Its first passed over, then the rest seen: from where it was left; an old rewatch's, from the start.
        let episodes = vec![part(ep(1, 1), 1), seen(ep(1, 2), 2)];
        assert_eq!(show_place(&episodes), None);
        let first = show_next(&episodes).unwrap();
        assert_eq!((first.why, first.resumes), (NextWhy::CaughtUp, true));
        let episodes = vec![part(seen(ep(1, 1), 1), 2), seen(ep(1, 2), 3)];
        let first = show_next(&episodes).unwrap();
        assert_eq!((first.why, first.resumes), (NextWhy::CaughtUp, false));
    }

    #[test]
    fn the_queue_follows_on_in_order() {
        let episodes = vec![seen(ep(1, 1), 10), ep(1, 2), seen(ep(1, 3), 5), ep(1, 4), ep(1, 5), ep(0, 1), ep(0, 2)];
        assert_eq!(following(&episodes, Some((0, false))), [1, 3, 4], "seen ones passed over");
        assert_eq!(following(&episodes, Some((5, false))), [6], "specials after a special");
        assert_eq!(following(&episodes, None), [1, 3, 4], "from the show: its next up");
        // From the show, through a rewatch: on in order, seen or not.
        let episodes = vec![again(ep(1, 1), 100), again(ep(1, 2), 110), seen(ep(1, 3), 30), ep(1, 4)];
        assert_eq!(following(&episodes, None), [2, 3]);
    }
}
