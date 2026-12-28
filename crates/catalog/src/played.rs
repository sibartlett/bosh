//! What playing reads and writes (playback.md#progress-and-markers): a
//! work's copies with their files, for playback to choose one and decide
//! how it plays, and a profile's progress on a work, with its watched state
//! (catalog.md#peoples-data).
//!
//! The rules of people's data are the catalog's: a resume point after the
//! first minute, watched at 90 % of the duration, a position carried to
//! another copy of the same edition. Playback reports where a session is;
//! the catalog decides what that means.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, DataField, PeopleChange};

/// A resume point is kept only past the first minute.
pub const RESUME_AFTER_MS: i64 = 60_000;
/// Watched at this share of the duration.
pub const WATCHED_AT: f64 = 0.9;
/// Whether a position marks a work watched: past 90 % of the duration,
/// or past where the credits start (a [`crate::Timeline::credits_from`]).
pub fn past_watched(position: i64, duration: Option<i64>, credits: Option<i64>) -> bool {
    duration.is_some_and(|d| d > 0 && position as f64 >= d as f64 * WATCHED_AT)
        || credits.is_some_and(|c| c > 0 && position >= c)
}

/// The first position [`past_watched`]: the earlier of 90 % of the
/// duration and the credits' start. `None` when neither is known.
pub fn watched_from(duration: Option<i64>, credits: Option<i64>) -> Option<i64> {
    // Rounded up: the position at 90 % is itself past.
    let share = duration.filter(|d| *d > 0).map(|d| (d as f64 * WATCHED_AT).ceil() as i64);
    [share, credits.filter(|c| *c > 0)].into_iter().flatten().min()
}

/// Copies whose durations differ by less than this share are resumed at
/// the same position; others at the same share, taken back.
const SAME_LENGTH: f64 = 0.02;
/// How far a position carried by share is taken back.
const CARRIED_BACK_MS: i64 = 10_000;

/// A work, with its copies, to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkToPlay {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    /// The language it was made in, from its details (`en`, `ja`): its
    /// own, else its show's or other top's (playback.md#audio).
    pub original_language: Option<String>,
    /// Newest first.
    pub copies: Vec<CopyToPlay>,
}

/// What a show's episodes' copies hold, each different picture and audio
/// track once ([`Catalog::show_formats`]): tracks alike but for their
/// codec are one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShowFormats {
    pub pictures: Vec<PictureFormat>,
    /// Each different audio stream of a file, those of the newest copy
    /// first.
    pub audio: Vec<ShowAudio>,
}

/// An audio stream of a show's episode's file ([`ShowFormats`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowAudio {
    /// JSON, with only what a track's marks, words and order are read
    /// from: its index, language, title, channels, and whether the file
    /// marks it default, original, an audio description or commentary.
    pub stream: String,
    /// Whether its file marks any of its audio original: where none is,
    /// the show's original language says which is (playback.md#audio).
    pub file_marks: bool,
}

/// A copy's picture, as its first file was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureFormat {
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// `sdr`, `hdr10`, `dolby_vision`…
    pub dynamic_range: Option<String>,
}

/// A copy of a work, with its parts in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyToPlay {
    pub id: Uuid,
    pub edition: Option<String>,
    /// Progress is kept per edition key ('' for none).
    pub edition_key: String,
    /// Milliseconds, from its parts.
    pub duration: Option<i64>,
    pub added: i64,
    pub parts: Vec<PartToPlay>,
}

impl CopyToPlay {
    /// Whether every part can be read now: its location reachable, its
    /// file there.
    pub fn reachable(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|p| p.reachable)
    }

    /// Why it can't play now, if it can't: a file of it is missing, else
    /// one is in a location that's offline.
    pub fn unplayable(&self) -> Option<Unplayable> {
        if self.parts.iter().any(|p| p.missing) {
            Some(Unplayable::Missing)
        } else if self.reachable() {
            None
        } else {
            Some(Unplayable::Offline)
        }
    }
}

/// Why a copy or a file can't play now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unplayable {
    /// A scan found its file gone from a location that's online.
    Missing,
    /// Its location can't be reached now: it plays when that's back.
    Offline,
}

/// A file a copy plays, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartToPlay {
    pub file: Uuid,
    pub connection: Uuid,
    pub root: String,
    pub path: String,
    pub size: i64,
    /// Its location is reachable and the file isn't missing.
    pub reachable: bool,
    /// A scan found it gone from its location, which is holding its
    /// missing files (scanning.md#finding-changes): it won't play when an
    /// offline location is back.
    pub missing: bool,
    pub container: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// The transcoder's probe, whole, as JSON; none until probed.
    pub probe: Option<String>,
    /// Where in the file the part starts and ends, in milliseconds.
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// The subtitle files beside it, as the scan last found them.
    pub subtitles: Vec<crate::SubtitleSidecar>,
}

impl PartToPlay {
    /// Why it can't be read now, if it can't: it's missing, else its
    /// location is offline.
    pub fn unplayable(&self) -> Option<Unplayable> {
        if self.missing {
            Some(Unplayable::Missing)
        } else if self.reachable {
            None
        } else {
            Some(Unplayable::Offline)
        }
    }
}

/// Where a profile was in a work's edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub position: i64,
    /// The copy it was in, if it's still there, and its duration then.
    pub copy: Option<Uuid>,
    pub duration: Option<i64>,
}

impl Progress {
    /// Where to resume in `copy`, `duration` long (catalog.md#peoples-data,
    /// resuming on another copy): the same position in the same copy, or
    /// one whose duration differs by less than 2 %; otherwise the same
    /// share of the duration, taken back by up to 10 seconds.
    pub fn position_in(&self, copy: Uuid, duration: Option<i64>) -> i64 {
        let (Some(was), Some(now)) = (self.duration.filter(|d| *d > 0), duration.filter(|d| *d > 0)) else {
            return self.position;
        };
        if self.copy == Some(copy) || ((now - was).abs() as f64) < was as f64 * SAME_LENGTH {
            return self.position;
        }
        let share = self.position as f64 / was as f64;
        let carried = (share * now as f64) as i64;
        (carried - CARRIED_BACK_MS).max(0)
    }
}

/// Where a profile got to in a copy of a work, for the catalog to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedTo {
    pub profile: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub edition_key: String,
    pub position: i64,
    /// The copy's duration, as played.
    pub duration: Option<i64>,
    /// Where the copy's credits start, as played
    /// ([`crate::Timeline::credits_from`]): watched from there.
    pub credits: Option<i64>,
}

/// What the catalog made of a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// Kept as the resume point.
    Resume,
    /// Within the first minute: no resume point, and an earlier one for
    /// the edition goes (the person started over).
    TooEarly,
    /// Past 90 % or the credits: the work is marked watched and the edition's resume
    /// point goes.
    Watched,
    /// The work is gone: nothing kept.
    Gone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    Player,
    Offline,
    Sync { dated: bool },
}

impl Catalog {
    /// The pictures and audio tracks of `show`'s episodes' copies in the
    /// libraries `access` sees, of the episodes it sees, each different one
    /// once, those of the newest copy first (a different one's newest
    /// copy): what its page's Picture and sound sums up
    /// (web.md#a-works-page), so streams at one place in the file across
    /// episodes come in a fixed order. One query: a copy's first file has
    /// its picture in columns, its audio streams in its probe.
    pub async fn show_formats(&self, access: &Access, show: Uuid) -> Result<ShowFormats, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // Keep streams binary while selecting the fields playback uses. Build the
        // JSON object once per distinct track, then group again because missing,
        // null and false marks can all produce the same object. Materialize
        // audio so SQLite needn't build it twice when every title differs.
        let rows = sqlx::query!(
            r#"WITH seen AS (
                 SELECT p.file_id AS id, MAX(c.added) AS added
                 FROM works w JOIN visible_copies c ON c.work_id = w.id
                 JOIN copy_parts p ON p.copy_id = c.id
                      AND p.position = (SELECT MIN(q.position) FROM copy_parts q WHERE q.copy_id = c.id)
                 WHERE w.root_id = ?1 AND w.kind = 'episode'
                   AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts q JOIN files g ON g.id = q.file_id
                                                  JOIN locations m ON m.id = g.location_id
                                                  WHERE q.copy_id = c.id
                                                    AND m.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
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
                 GROUP BY p.file_id
               ), tracks AS (
                 SELECT jsonb_extract(a.value, '$.index', '$.language', '$.title', '$.channels',
                                      '$.default', '$.original', '$.audio_description', '$.commentary') AS fields,
                        MAX(CASE WHEN a.value ->> '$.original' THEN 1 ELSE 0 END) OVER (PARTITION BY f.id) AS file_marks,
                        seen.added
                 FROM seen JOIN files f ON f.id = seen.id,
                      jsonb_each(CASE WHEN json_valid(f.probe) THEN f.probe END, '$.streams') a
                 WHERE CASE WHEN a.type = 'object' THEN a.value ->> '$.kind' END = 'audio'
               ), distinct_tracks AS (
                 SELECT fields, file_marks, MAX(added) AS added FROM tracks GROUP BY fields, file_marks
               ), audio AS MATERIALIZED (
                 SELECT json_object('index', fields ->> '$[0]', 'kind', 'audio', 'codec', '',
                                  'language', fields ->> '$[1]', 'title', fields ->> '$[2]',
                                  'channels', CAST(fields ->> '$[3]' AS INTEGER),
                                  'default', json(CASE WHEN fields ->> '$[4]' THEN 'true' ELSE 'false' END),
                                  'original', json(CASE WHEN fields ->> '$[5]' THEN 'true' ELSE 'false' END),
                                  'audio_description', json(CASE WHEN fields ->> '$[6]' THEN 'true' ELSE 'false' END),
                                  'commentary', json(CASE WHEN fields ->> '$[7]' THEN 'true' ELSE 'false' END))
                          AS stream, file_marks, added
                 FROM distinct_tracks
               )
               SELECT f.width, f.height, f.dynamic_range, NULL AS "stream?: String", NULL AS "file_marks?: bool",
                      MAX(seen.added) AS "newest?: i64"
               FROM seen JOIN files f ON f.id = seen.id
               WHERE f.width IS NOT NULL OR f.dynamic_range IS NOT NULL
               GROUP BY f.width, f.height, f.dynamic_range
               UNION ALL
               SELECT NULL, NULL, NULL, stream, file_marks, MAX(added) FROM audio GROUP BY stream, file_marks
               ORDER BY 6 DESC, 4"#,
            show,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let mut formats = ShowFormats::default();
        for row in rows {
            match row.stream {
                Some(stream) => formats.audio.push(ShowAudio { stream, file_marks: row.file_marks.unwrap_or(false) }),
                None => formats.pictures.push(PictureFormat {
                    width: row.width,
                    height: row.height,
                    dynamic_range: row.dynamic_range,
                }),
            }
        }
        Ok(formats)
    }

    /// A work `access` sees and its copies in the libraries it sees,
    /// newest first, each with its parts; `None` if there's no such work,
    /// or it isn't seen (catalog.md#access): a copy elsewhere isn't read.
    pub async fn work_to_play(&self, access: &Access, work: Uuid) -> Result<Option<WorkToPlay>, CatalogError> {
        self.to_play(access, work, false).await
    }

    /// [`Catalog::work_to_play`], with the copies hidden as gone
    /// (catalog.md#when-works-go) too, for the day their record is kept: a
    /// download made of one still reports what was played of it.
    pub async fn work_to_play_kept(&self, access: &Access, work: Uuid) -> Result<Option<WorkToPlay>, CatalogError> {
        self.to_play(access, work, true).await
    }

    async fn to_play(&self, access: &Access, work: Uuid, kept: bool) -> Result<Option<WorkToPlay>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // One snapshot, so a copy isn't read without its parts.
        let mut read = self.db.read().begin().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year,
                      COALESCE(
                          NULLIF(CASE WHEN json_valid(w.details) THEN json_extract(w.details, '$.original_language') END, ''),
                          (SELECT NULLIF(CASE WHEN json_valid(r.details) THEN json_extract(r.details, '$.original_language') END, '')
                           FROM works r WHERE r.id = w.root_id)) AS "original_language?: String"
               FROM works w
               WHERE w.id = ?1
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                      OR (?4 AND EXISTS (SELECT 1 FROM copies hc JOIN copy_parts hp ON hp.copy_id = hc.id
                                         JOIN files hf ON hf.id = hp.file_id JOIN locations hl ON hl.id = hf.location_id
                                         WHERE hc.work_id = w.id AND hc.id IN (SELECT copy_id FROM hidden_copies)
                                           AND hl.library_id IN (SELECT unhex(value) FROM json_each(?2)))))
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
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND (h.here OR ?4)), 1) FROM (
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            work,
            libraries,
            rules,
            kept
        )
        .fetch_optional(&mut *read)
        .await?
        else {
            return Ok(None);
        };
        let parts = sqlx::query!(
            r#"SELECT c.id AS "copy!: Uuid", c.edition, c.edition_key, c.duration AS "copy_duration?: i64",
                      c.added AS "added!: i64", f.id AS "file!: Uuid", l.connection_id AS "connection!: Uuid",
                      l.root, f.path, f.size, l.reachable AS "location_reachable!: bool", f.missing_since,
                      f.container, f.width, f.height, f.probe, p.start, p."end" AS "end_at", f.sidecars
               FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
               JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1
                 AND (?3 OR c.id NOT IN (SELECT copy_id FROM hidden_copies))
                 AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts q JOIN files g ON g.id = q.file_id
                                                JOIN locations m ON m.id = g.location_id
                                                WHERE q.copy_id = c.id
                                                  AND m.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
               ORDER BY c.added DESC, c.id DESC, p.position"#,
            work,
            libraries,
            kept,
            rules
        )
        .fetch_all(&mut *read)
        .await?;
        let mut copies: Vec<CopyToPlay> = Vec::new();
        for part in parts {
            if copies.last().is_none_or(|c| c.id != part.copy) {
                copies.push(CopyToPlay {
                    id: part.copy,
                    edition: part.edition,
                    edition_key: part.edition_key,
                    duration: part.copy_duration,
                    added: part.added,
                    parts: Vec::new(),
                });
            }
            if let Some(copy) = copies.last_mut() {
                copy.parts.push(PartToPlay {
                    file: part.file,
                    connection: part.connection,
                    root: part.root,
                    path: part.path,
                    size: part.size,
                    reachable: part.location_reachable && part.missing_since.is_none(),
                    missing: part.missing_since.is_some(),
                    container: part.container,
                    width: part.width,
                    height: part.height,
                    probe: part.probe,
                    start: part.start,
                    end: part.end_at,
                    subtitles: crate::local::subtitles_of(&part.sidecars),
                });
            }
        }
        Ok(Some(WorkToPlay {
            id: row.id,
            kind: row.kind,
            title: row.title,
            year: row.year,
            original_language: row.original_language,
            copies,
        }))
    }

    /// Where `profile` was in `work`'s edition `edition_key`, if anywhere:
    /// a place held by marking it watched isn't (catalog.md#peoples-data),
    /// so a play that names no start begins at the start.
    pub async fn progress(
        &self,
        profile: Uuid,
        work: Uuid,
        edition_key: &str,
    ) -> Result<Option<Progress>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT p.position, p.copy_id AS "copy?: Uuid", p.duration AS "duration?: i64"
               FROM resume_places p
               LEFT JOIN work_states s ON s.profile_id = p.profile_id AND s.work_id = p.work_id
               WHERE p.profile_id = ?1 AND p.work_id = ?2 AND p.edition_key = ?3
                 AND NOT (COALESCE(s.watched, 0) = 1 AND p.updated <= COALESCE(s.last_watched, p.updated))"#,
            profile,
            work,
            edition_key
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| Progress { position: r.position, copy: r.copy, duration: r.duration }))
    }

    /// Keeps where a profile got to (catalog.md#peoples-data): a resume
    /// point past the first minute; watched at 90 % of the duration, or
    /// past the copy's credits marker. A work played again is no longer
    /// hidden from Continue Watching.
    pub async fn played_to(&self, played: &PlayedTo) -> Result<Kept, CatalogError> {
        let now = self.context.now_ms();
        Ok(self.keep_played(played, now, Report::Player).await?.unwrap_or(Kept::Gone))
    }

    /// Keeps where a profile got to while it played offline, at `at`
    /// (a downloaded copy, playback.md#converted-downloads), as
    /// [`Catalog::played_to`] does, when it's newer than what the profile
    /// has for the work: its resume point in the edition and when it was
    /// last watched. A time ahead of the clock is taken as now. `None`
    /// when what's kept is newer, and nothing changed.
    pub async fn played_offline(&self, played: &PlayedTo, at: i64) -> Result<Option<Kept>, CatalogError> {
        let at = at.min(self.context.now_ms());
        self.keep_played(played, at, Report::Offline).await
    }

    /// A sync tool can correct the date of a resume point. Sending
    /// the same place back without a date leaves its date alone.
    pub async fn sync_position(&self, played: &PlayedTo, at: Option<i64>) -> Result<Kept, CatalogError> {
        let now = self.context.now_ms();
        let report = Report::Sync { dated: at.is_some() };
        Ok(self.keep_played(played, at.unwrap_or(now).min(now), report).await?.unwrap_or(Kept::Gone))
    }

    async fn keep_played(&self, played: &PlayedTo, now: i64, report: Report) -> Result<Option<Kept>, CatalogError> {
        let only_newer = report == Report::Offline;
        let watched = past_watched(played.position, played.duration, played.credits);
        let mut tx = self.db.write().await?;
        let exists = sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1"#, played.work)
            .fetch_optional(&mut *tx)
            .await?
            .is_some();
        if !exists {
            return Ok(Some(Kept::Gone));
        }
        let (rewatch, was_hidden, last_watched) = sqlx::query!(
            r#"SELECT watched AS "w!: bool", hidden AS "h!: bool", last_watched FROM work_states
               WHERE profile_id = ?1 AND work_id = ?2"#,
            played.profile,
            played.work
        )
        .fetch_optional(&mut *tx)
        .await?
        .map_or((false, false, None), |r| (r.w, r.h, r.last_watched));
        // Whether the edition offered a place to resume before: a held one
        // isn't offered.
        let held = |updated: i64| rewatch && last_watched.is_none_or(|at| updated <= at);
        let before = sqlx::query!(
            "SELECT position, updated FROM progress WHERE profile_id = ?1 AND work_id = ?2 AND edition_key = ?3",
            played.profile,
            played.work,
            played.edition_key
        )
        .fetch_optional(&mut *tx)
        .await?;
        // Offline: what was kept since wins.
        if only_newer
            && (before.as_ref().is_some_and(|row| row.updated >= now) || last_watched.is_some_and(|at| at >= now))
        {
            return Ok(None);
        }
        let offered_before = before.as_ref().is_some_and(|row| !held(row.updated));
        let moved = before.as_ref().is_none_or(|row| {
            row.position != played.position || (matches!(report, Report::Sync { dated: true }) && row.updated != now)
        });
        let kept = if watched {
            Kept::Watched
        } else if played.position < RESUME_AFTER_MS {
            Kept::TooEarly
        } else {
            Kept::Resume
        };
        // A sync from before the last watch can't replace or clear
        // a later rewatch. A zero doesn't erase a held place either.
        if matches!(report, Report::Sync { .. })
            && (held(now)
                || (kept == Kept::TooEarly && !offered_before)
                || (kept == Kept::Resume && offered_before && !moved))
        {
            return Ok(Some(kept));
        }
        let seq = crate::watched::next_seq(&mut tx, played.profile).await?;
        let (marks, times) = match kept {
            Kept::Watched => (true, 1),
            _ => (false, 0),
        };
        let last_watched = marks.then_some(now);
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (profile_id, work_id) DO UPDATE SET
                 watched = MAX(watched, excluded.watched),
                 times_watched = times_watched + excluded.times_watched,
                 last_watched = COALESCE(excluded.last_watched, last_watched),
                 hidden = 0,
                 seq = excluded.seq",
            played.profile,
            played.work,
            marks,
            times,
            last_watched,
            seq
        )
        .execute(&mut *tx)
        .await?;
        // An episode played puts its show back on Continue Watching.
        let show_was_hidden = sqlx::query_scalar!(
            r#"UPDATE work_states SET hidden = 0, seq = ?3
               WHERE profile_id = ?1 AND hidden = 1
                 AND work_id = (SELECT root_id FROM works WHERE id = ?2 AND kind = 'episode')
               RETURNING work_id AS "work!: Uuid""#,
            played.profile,
            played.work,
            seq
        )
        .fetch_optional(&mut *tx)
        .await?;
        // A double episode's file finished finishes both episodes: they
        // play as one (catalog.md#next-up).
        let mut with = Vec::new();
        if kept == Kept::Watched {
            with = crate::double_files::in_file_of(&mut *tx, played.copy).await?;
            // Its copy may be of a work merged into another meanwhile.
            with.retain(|work| *work != played.work);
            if only_newer {
                // Offline: an episode with something kept since is left as it is.
                let mut older = Vec::with_capacity(with.len());
                for other in with {
                    let newer = sqlx::query_scalar!(
                        r#"SELECT 1 AS "x!: i64" FROM work_states
                             WHERE profile_id = ?1 AND work_id = ?2 AND last_watched >= ?3
                           UNION ALL
                           SELECT 1 FROM progress WHERE profile_id = ?1 AND work_id = ?2 AND updated >= ?3
                           LIMIT 1"#,
                        played.profile,
                        other,
                        now
                    )
                    .fetch_optional(&mut *tx)
                    .await?;
                    if newer.is_none() {
                        older.push(other);
                    }
                }
                with = older;
            }
            for other in &with {
                sqlx::query!(
                    "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
                     VALUES (?1, ?2, 1, 1, ?3, ?4)
                     ON CONFLICT (profile_id, work_id) DO UPDATE SET
                         watched = 1, times_watched = times_watched + 1, last_watched = excluded.last_watched,
                         seq = excluded.seq",
                    played.profile,
                    other,
                    now,
                    seq
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query!("DELETE FROM progress WHERE profile_id = ?1 AND work_id = ?2", played.profile, other)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if kept == Kept::Resume {
            // The copy may have gone since it started: kept without it.
            sqlx::query!(
                "INSERT INTO progress (profile_id, work_id, edition_key, position, copy_id, duration, rewatch,
                     updated, seq)
                 VALUES (?1, ?2, ?3, ?4, (SELECT id FROM copies WHERE id = ?5), ?6, ?7, ?8, ?9)
                 ON CONFLICT (profile_id, work_id, edition_key) DO UPDATE SET
                     position = excluded.position, copy_id = excluded.copy_id, duration = excluded.duration,
                     rewatch = excluded.rewatch, updated = excluded.updated, seq = excluded.seq",
                played.profile,
                played.work,
                played.edition_key,
                played.position,
                played.copy,
                played.duration,
                rewatch,
                now,
                seq
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "DELETE FROM progress WHERE profile_id = ?1 AND work_id = ?2 AND edition_key = ?3",
                played.profile,
                played.work,
                played.edition_key
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        // Said when a place moves, is offered or goes (clients space out
        // what they ask again for a place moving on), when it's watched,
        // and when it's back on Continue Watching.
        let mut fields = Vec::new();
        let offered_now = kept == Kept::Resume && !held(now);
        if offered_before != offered_now || (offered_now && moved) {
            fields.push(DataField::Progress);
        }
        if kept == Kept::Watched {
            fields.push(DataField::Watched);
        }
        if was_hidden {
            fields.push(DataField::Hidden);
        }
        if !fields.is_empty() {
            self.changed(PeopleChange::one(played.profile, played.work, seq, fields));
        }
        if let Some(show) = show_was_hidden {
            self.changed(PeopleChange::one(played.profile, show, seq, vec![DataField::Hidden]));
        }
        for other in with {
            let fields = vec![DataField::Watched, DataField::Progress];
            self.changed(PeopleChange::one(played.profile, other, seq, fields));
        }
        Ok(Some(kept))
    }
}

/// A profile's watch state on a work (catalog.md#peoples-data), as
/// listings show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeopleData {
    pub watched: bool,
    pub times_watched: i64,
    /// Milliseconds since 1970.
    pub last_watched: Option<i64>,
    /// The latest resume point among its editions, if any, made since it
    /// was last marked watched.
    pub resume: Option<Resume>,
    /// The latest resume point from before it was marked watched: held,
    /// and back as `resume` once it's marked unwatched.
    pub held: Option<Resume>,
    /// Taken off Continue Watching until it's played again.
    pub hidden: bool,
    /// In My List since, milliseconds since 1970; `None` when not.
    pub listed: Option<i64>,
    /// The profile's own rating, 1 to 10.
    pub rating: Option<i64>,
}

impl PeopleData {
    /// When it was last played: marked watched, or moved on where it's
    /// resumed, part way through another viewing included.
    pub fn last_played(&self) -> Option<i64> {
        self.last_watched.max(self.resume.map(|r| r.updated))
    }

    /// Whether a resume point last moved at `updated` is held: from before
    /// the work was marked watched (catalog.md#next-up). Matches
    /// [`Catalog::resumable`]'s query.
    fn holds(&self, updated: i64) -> bool {
        self.watched && self.last_watched.is_none_or(|at| updated <= at)
    }
}

/// Where a profile may resume a work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resume {
    pub position: i64,
    /// The copy's duration, as played.
    pub duration: Option<i64>,
    /// Milliseconds since 1970.
    pub updated: i64,
}

impl Catalog {
    /// `profile`'s watch state on each of `works` it has one for.
    pub async fn people_data(&self, profile: Uuid, works: &[Uuid]) -> Result<HashMap<Uuid, PeopleData>, CatalogError> {
        let wanted = crate::ids_json(works);
        let mut read = self.db.read().begin().await?;
        let mut data: HashMap<Uuid, PeopleData> = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", watched AS "watched!: bool", times_watched, last_watched,
                      hidden AS "hidden!: bool", listed, rating
               FROM work_states WHERE profile_id = ?1 AND work_id IN (SELECT unhex(value) FROM json_each(?2))"#,
            profile,
            wanted
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|row| {
            let data = PeopleData {
                watched: row.watched,
                times_watched: row.times_watched,
                last_watched: row.last_watched,
                resume: None,
                held: None,
                hidden: row.hidden,
                listed: row.listed,
                rating: row.rating,
            };
            (row.work, data)
        })
        .collect();
        let resumes = sqlx::query!(
            r#"SELECT p.work_id AS "work!: Uuid", p.position, p.updated, p.duration AS "duration?: i64"
               FROM resume_places p
               WHERE p.profile_id = ?1 AND p.work_id IN (SELECT unhex(value) FROM json_each(?2))
               ORDER BY p.updated"#,
            profile,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        // In order, so the latest edition's is kept.
        for row in resumes {
            let entry = data.entry(row.work).or_default();
            let resume = Resume { position: row.position, duration: row.duration, updated: row.updated };
            if entry.holds(row.updated) {
                entry.held = Some(resume);
            } else {
                entry.resume = Some(resume);
            }
        }
        Ok(data)
    }

    /// The works of `kinds` that `profile` may resume and `access` sees, the
    /// latest first, episodes among them (the Jellyfin-compatible API's
    /// Resume; Home's Continue Watching is [`Catalog::continue_watching`]):
    /// at most `limit` after the first `offset`, and how many in all.
    /// `within` keeps those in a library, or of a show or a season. A work
    /// taken off it stays off until it's played again (an episode, its
    /// show), and a place held by marking it watched isn't offered
    /// (catalog.md#next-up).
    pub async fn resumable(
        &self,
        access: &Access,
        profile: Uuid,
        kinds: &[&str],
        within: Option<Uuid>,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<Uuid>, i64), CatalogError> {
        let (offset, limit) = (i64::from(offset), i64::from(limit));
        let kinds = serde_json::Value::from(kinds).to_string();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH found AS MATERIALIZED (
               SELECT p.work_id, MAX(p.updated) AS updated FROM progress p JOIN works w ON w.id = p.work_id
               LEFT JOIN work_states s ON s.profile_id = p.profile_id AND s.work_id = p.work_id
               WHERE p.profile_id = ?1 AND COALESCE(s.hidden, 0) = 0
                 AND NOT (COALESCE(s.watched, 0) = 1 AND p.updated <= COALESCE(s.last_watched, p.updated))
                 AND (w.kind <> 'episode' OR COALESCE((SELECT h.hidden FROM work_states h
                                                       WHERE h.profile_id = p.profile_id AND h.work_id = w.root_id), 0) = 0)
                 AND w.kind IN (SELECT value FROM json_each(?5))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?6 IS NULL OR v.library_id = ?6
                                  OR (w.kind = 'episode' AND (w.parent_id = ?6 OR w.root_id = ?6)))
                             AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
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
               GROUP BY p.work_id),
               page AS (SELECT work_id, ROW_NUMBER() OVER (ORDER BY updated DESC, work_id) AS n FROM found
                        ORDER BY n LIMIT ?2 OFFSET ?7)
               -- A row with no work past the end, for the count.
               SELECT (SELECT COUNT(*) FROM found) AS "total!: i64", page.work_id AS "work?: Uuid"
               FROM (SELECT 1) LEFT JOIN page ORDER BY page.n"#,
            profile,
            limit,
            libraries,
            rules,
            kinds,
            within,
            offset
        )
        .fetch_all(self.db.read())
        .await?;
        let total = rows.first().map_or(0, |r| r.total);
        Ok((rows.into_iter().filter_map(|r| r.work).collect(), total))
    }

    /// Of each unavailable title's visible copies, how many are missing
    /// and how many would play once a folder comes back. A stack with even
    /// one missing part is missing; one whose discs skip a number is
    /// neither, as no folder brings the rest.
    pub async fn unavailable_copies(
        &self,
        access: &Access,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, (i64, i64)>, CatalogError> {
        if works.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = crate::ids_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH unavailable AS (
                 SELECT x.id, c.id AS copy, MAX(f.missing_since IS NOT NULL) AS missing, MIN(l.reachable) = 0 AS away,
                        c.origin = 'scanned' AND COUNT(*) > 1 AND (MIN(p.position) <> 1 OR MAX(p.position) <> COUNT(*)) AS skips
                 FROM works x JOIN works w ON w.id = x.id OR (x.kind = 'show' AND w.root_id = x.id AND w.kind = 'episode')
                 JOIN visible_copies c ON c.work_id = w.id JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
                 JOIN locations l ON l.id = f.location_id
                 WHERE x.id IN (SELECT unhex(value) FROM json_each(?1))
                   AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts q JOIN files g ON g.id = q.file_id
                                                  JOIN locations m ON m.id = g.location_id
                                                  WHERE q.copy_id = c.id
                                                    AND m.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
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
                 GROUP BY x.id, c.id)
               SELECT id AS "work!: Uuid", SUM(missing) AS "missing!: i64", SUM(NOT missing AND away AND NOT skips) AS "offline!: i64"
               FROM unavailable GROUP BY id"#, ids, libraries, rules
        ).fetch_all(self.db.read()).await?;
        Ok(rows.into_iter().map(|r| (r.work, (r.missing, r.offline))).collect())
    }

    /// The duration of each of `works`' newest copy `access` sees that has
    /// one, in milliseconds.
    pub async fn durations(&self, access: &Access, works: &[Uuid]) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", c.duration AS "duration!: i64" FROM visible_copies c
               WHERE c.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND c.duration > 0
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
               ORDER BY c.added, c.id"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|row| (row.work, row.duration)).collect())
    }

    /// The runtime each of `works` is expected to have, from metadata, in
    /// milliseconds.
    pub async fn runtimes(&self, works: &[Uuid]) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT id AS "work!: Uuid", runtime AS "runtime!: i64" FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND runtime > 0"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|row| (row.work, row.runtime)).collect())
    }

    /// The year of each of `works` that has one.
    pub async fn years(&self, works: &[Uuid]) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT id AS "work!: Uuid", year AS "year!: i64" FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND year IS NOT NULL"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|row| (row.work, row.year)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COPY: Uuid = Uuid::from_u128(1);
    const OTHER: Uuid = Uuid::from_u128(2);

    #[test]
    fn a_position_carries_to_a_copy_of_about_the_same_length() {
        let progress = Progress { position: 3_000_000, copy: Some(COPY), duration: Some(6_000_000) };
        assert_eq!(progress.position_in(COPY, Some(5_000_000)), 3_000_000, "the same copy");
        assert_eq!(progress.position_in(OTHER, Some(6_100_000)), 3_000_000, "under 2 % longer");
        assert_eq!(progress.position_in(OTHER, Some(7_200_000)), 3_600_000 - 10_000, "by share, taken back");
        assert_eq!(progress.position_in(OTHER, None), 3_000_000, "no duration to go by");
    }

    #[test]
    fn watched_from_is_the_first_position_past_watched() {
        for (duration, credits) in [(Some(6_000_001), None), (Some(6_000_000), Some(5_000_000)), (None, Some(70))] {
            let from = watched_from(duration, credits).unwrap();
            assert!(past_watched(from, duration, credits), "{duration:?} {credits:?}");
            assert!(!past_watched(from - 1, duration, credits), "{duration:?} {credits:?}");
        }
        assert_eq!(watched_from(None, None), None);
        assert_eq!(watched_from(Some(0), Some(0)), None);
    }

    #[test]
    fn a_share_near_the_start_is_never_before_it() {
        let progress = Progress { position: 5_000, copy: None, duration: Some(100_000) };
        assert_eq!(progress.position_in(OTHER, Some(200_000)), 0);
    }
}
