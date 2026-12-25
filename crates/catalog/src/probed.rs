//! What probing writes (scanning.md#reading-a-file): each file's probe,
//! whole, with the prober's version, the summary listings filter and sort
//! on (catalog.md#files), its audio and subtitle tracks, and the duration
//! of the copies it's a part of (catalog.md#copies).
//!
//! The probe is made outside a transaction, by the transcoder, so each
//! write checks that the file is as it was when it was read for probing
//! (overview.md#work-and-the-scheduler): a file that changed meanwhile
//! keeps no probe of what it was, and is probed again.

use std::collections::HashSet;

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{Catalog, CatalogError, RankCursor, next_seq};

/// The most of a probe kept, as JSON: the transcoder's own limit
/// (scanning.md#limits).
pub const PROBE_AT_MOST: usize = 64 * 1024;
/// The most of a failed probe's reason kept, in bytes.
pub const PROBE_ERROR_AT_MOST: usize = 1024;
/// How long a file that couldn't be probed now waits before it's tried
/// again; each time after, twice as long, up to [`PROBE_AGAIN_AT_MOST`].
pub const PROBE_AGAIN_FIRST: std::time::Duration = std::time::Duration::from_secs(60);
pub const PROBE_AGAIN_AT_MOST: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// A file to probe, as it was when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToProbe {
    pub id: Uuid,
    pub location: Uuid,
    pub connection: Uuid,
    pub root: String,
    pub path: String,
    pub size: i64,
    pub version: Option<String>,
}

/// Why the transcoder couldn't read a file, for good: kept as a code the
/// client words ([`ProbeFailure::code`]), beside what was said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFailure {
    /// FFprobe rejected it: not media, or damaged. What it said is kept and
    /// shown as it said it.
    Rejected,
    /// Its probe is longer than the catalog keeps ([`PROBE_AT_MOST`]).
    TooLong,
    /// The transcoder's answer wasn't a probe.
    AnswerUnreadable,
    /// The transcoder refused to read it (its own `bad_request`): what it
    /// said is kept for logs.
    TranscoderRefused,
}

impl ProbeFailure {
    /// The code the API sends: `ffprobe`, `probe_too_long`,
    /// `answer_unreadable`, `transcoder_refused`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Rejected => "ffprobe",
            Self::TooLong => "probe_too_long",
            Self::AnswerUnreadable => "answer_unreadable",
            Self::TranscoderRefused => "transcoder_refused",
        }
    }
}

/// A probe, and what the catalog keeps from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    /// The transcoder's answer, whole, as JSON: at most [`PROBE_AT_MOST`].
    pub probe: String,
    /// The prober's version (the transcoder's `probe_version`).
    pub version: u32,
    pub media: MediaSummary,
}

/// What listings filter and sort on, from a probe (catalog.md#files).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaSummary {
    /// Milliseconds.
    pub duration: Option<i64>,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg`, `dolby_vision`.
    pub dynamic_range: Option<String>,
    pub dovi_profile: Option<i64>,
    /// Bits a second.
    pub bitrate: Option<i64>,
    pub tracks: Vec<Track>,
}

/// An audio or subtitle track of a file, for listings' language filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// The probe's stream index.
    pub stream: i64,
    pub kind: TrackKind,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub channels: Option<i64>,
    pub forced: bool,
    pub hearing_impaired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Audio,
    Subtitle,
}

impl TrackKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Subtitle => "subtitle",
        }
    }
}

impl Catalog {
    /// Locations in reachable places with files to probe by a prober of
    /// `version`: files with no probe, or an older prober's.
    pub async fn locations_to_probe(&self, version: u32) -> Result<Vec<Uuid>, CatalogError> {
        let version = i64::from(version);
        Ok(sqlx::query_scalar!(
            r#"SELECT l.id AS "id!: Uuid" FROM locations l
               WHERE l.reachable = 1 AND EXISTS (
                   SELECT 1 FROM files f WHERE f.location_id = l.id AND f.missing_since IS NULL
                       AND (f.probe_version IS NULL OR f.probe_version < ?1))
               ORDER BY l.library_id, l.position"#,
            version
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Up to `limit` of a location's files to probe by a prober of
    /// `version`, in the order of their ids, after `after`. None while the
    /// location is offline, none of the files that are missing, and none
    /// waiting to be tried again ([`Catalog::probe_later`]); a wait longer
    /// than a day from now (the clock went back) is over.
    pub async fn files_to_probe(
        &self,
        location: Uuid,
        version: u32,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<ToProbe>, CatalogError> {
        let version = i64::from(version);
        let limit = i64::from(limit);
        let now = self.context.now_ms();
        let rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", l.id AS "location!: Uuid", l.connection_id AS "connection!: Uuid", l.root,
                      f.path, f.size, f.version
               FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.location_id = ?1 AND l.reachable = 1 AND f.missing_since IS NULL
                 AND (f.probe_version IS NULL OR f.probe_version < ?2)
                 AND (?3 IS NULL OR f.id > ?3)
                 AND (f.probe_retry_at IS NULL OR f.probe_retry_at <= ?5 OR f.probe_retry_seq IS NOT f.change_seq
                      OR f.probe_retry_at > ?5 + 86400000)
               ORDER BY f.id LIMIT ?4"#,
            location,
            version,
            after,
            limit,
            now
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ToProbe {
                id: r.id,
                location: r.location,
                connection: r.connection,
                root: r.root,
                path: r.path,
                size: r.size,
                version: r.version,
            })
            .collect())
    }

    /// [`Catalog::files_to_probe`] in the order (scanning.md#the-order),
    /// past `after`, each with where the next page starts after it: what
    /// Home shows first is probed first.
    pub async fn files_to_probe_by_rank(
        &self,
        location: Uuid,
        version: u32,
        after: Option<&RankCursor>,
        limit: u32,
    ) -> Result<Vec<(ToProbe, RankCursor)>, CatalogError> {
        let version = i64::from(version);
        let limit = i64::from(limit);
        let after = after.map_or("", RankCursor::key);
        let now = self.context.now_ms();
        let rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", l.id AS "location!: Uuid", l.connection_id AS "connection!: Uuid", l.root,
                      f.path, f.size, f.version, r.key
               FROM file_ranks r JOIN files f ON f.id = r.file_id JOIN locations l ON l.id = f.location_id
               WHERE r.location_id = ?1 AND r.key > ?3 AND f.location_id = ?1 AND l.reachable = 1
                 AND f.missing_since IS NULL AND (f.probe_version IS NULL OR f.probe_version < ?2)
                 AND (f.probe_retry_at IS NULL OR f.probe_retry_at <= ?5 OR f.probe_retry_seq IS NOT f.change_seq
                      OR f.probe_retry_at > ?5 + 86400000)
               ORDER BY r.key LIMIT ?4"#,
            location,
            version,
            after,
            limit,
            now
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let file = ToProbe {
                    id: r.id,
                    location: r.location,
                    connection: r.connection,
                    root: r.root,
                    path: r.path,
                    size: r.size,
                    version: r.version,
                };
                (file, RankCursor::past(r.key))
            })
            .collect())
    }

    /// One file to probe by a prober of `version`, as
    /// [`Catalog::files_to_probe`] takes them, but whether or not it waits
    /// to be tried again: someone opened its title.
    pub async fn file_to_probe(&self, file: Uuid, version: u32) -> Result<Option<ToProbe>, CatalogError> {
        let version = i64::from(version);
        let row = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", l.id AS "location!: Uuid", l.connection_id AS "connection!: Uuid", l.root,
                      f.path, f.size, f.version
               FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.id = ?1 AND l.reachable = 1 AND f.missing_since IS NULL
                 AND (f.probe_version IS NULL OR f.probe_version < ?2)"#,
            file,
            version
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| ToProbe {
            id: r.id,
            location: r.location,
            connection: r.connection,
            root: r.root,
            path: r.path,
            size: r.size,
            version: r.version,
        }))
    }

    /// A work's own files with no probe yet, with their locations: those
    /// of its copies, for its title opened (scanning.md#the-order).
    pub async fn work_files_to_probe(&self, work: Uuid) -> Result<Vec<(Uuid, Uuid)>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT DISTINCT f.location_id AS "location!: Uuid", f.id AS "file!: Uuid"
               FROM copies c JOIN copy_parts cp ON cp.copy_id = c.id JOIN files f ON f.id = cp.file_id
                   JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1 AND l.reachable = 1 AND f.missing_since IS NULL AND f.probe_version IS NULL
               ORDER BY f.id"#,
            work
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.location, r.file)).collect())
    }

    /// Whether probing is behind in `library`: a reachable location's first
    /// scan isn't done, or `at_least` of its files there have never been
    /// probed. Matching waits less for the probe then
    /// (scanning.md#identifying).
    pub async fn probing_behind(&self, library: Uuid, at_least: u32) -> Result<bool, CatalogError> {
        let at_least = i64::from(at_least);
        let behind = sqlx::query_scalar!(
            r#"SELECT (EXISTS (SELECT 1 FROM locations WHERE library_id = ?1 AND reachable = 1 AND scanned_at IS NULL)
                   OR (SELECT COUNT(*) FROM (SELECT 1 FROM files f JOIN locations l ON l.id = f.location_id
                       WHERE l.library_id = ?1 AND l.reachable = 1 AND f.probe_version IS NULL
                           AND f.missing_since IS NULL LIMIT ?2)) >= ?2) AS "behind!: bool""#,
            library,
            at_least
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(behind)
    }

    /// Puts `now` in place of `file`'s probe, which a transcoder's job read
    /// more of since (catalog.md#files), only where it's still
    /// `was`: a newer probe stands. Its summary and tracks don't change.
    /// Whether it was put.
    pub async fn probe_learned(&self, file: Uuid, was: &str, now: &str) -> Result<bool, CatalogError> {
        if now.len() > PROBE_AT_MOST {
            return Err(CatalogError::Invalid { field: "probe", why: "catalog.invalid.tooLong" });
        }
        let mut tx = self.db.write().await?;
        let changed = sqlx::query!("UPDATE files SET probe = ?3 WHERE id = ?1 AND probe = ?2", file, was, now)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// Keeps a file's probe, its summary and tracks, and its copies'
    /// durations. `false`, writing nothing, when the file changed or went
    /// since it was read for probing, or already has a probe at least as
    /// new.
    pub async fn probed(&self, file: &ToProbe, probed: &Probed) -> Result<bool, CatalogError> {
        if probed.probe.len() > PROBE_AT_MOST {
            return Err(CatalogError::Invalid { field: "probe", why: "catalog.invalid.tooLong" });
        }
        let version = i64::from(probed.version);
        let media = &probed.media;
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!(
            "UPDATE files SET probe = ?4, probe_version = ?5, probe_error = NULL, probe_error_code = NULL,
                 duration = ?6, container = ?7,
                 video_codec = ?8, width = ?9, height = ?10, dynamic_range = ?11, dovi_profile = ?12,
                 bitrate = ?13, change_seq = ?14, probe_tries = 0, probe_retry_at = NULL, probe_retry_seq = NULL
             WHERE id = ?1 AND size = ?2 AND version IS ?3 AND missing_since IS NULL
                 AND (probe_version IS NULL OR probe_version < ?5)",
            file.id,
            file.size,
            file.version,
            probed.probe,
            version,
            media.duration,
            media.container,
            media.video_codec,
            media.width,
            media.height,
            media.dynamic_range,
            media.dovi_profile,
            media.bitrate,
            seq
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Ok(false);
        }
        sqlx::query!("DELETE FROM file_tracks WHERE file_id = ?1", file.id).execute(&mut *tx).await?;
        for track in &media.tracks {
            let kind = track.kind.as_str();
            sqlx::query!(
                "INSERT INTO file_tracks (file_id, stream, kind, codec, language, channels, forced, hearing_impaired)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (file_id, stream) DO NOTHING",
                file.id,
                track.stream,
                kind,
                track.codec,
                track.language,
                track.channels,
                track.forced,
                track.hearing_impaired
            )
            .execute(&mut *tx)
            .await?;
        }
        copy_durations_of(&mut tx, file.id, seq).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// The transcoder couldn't read a file, for good (`why`, with `error`,
    /// what was said: FFprobe's own words, or the server's in English for
    /// logs): what an earlier probe said of it goes, and it isn't probed
    /// again by a prober of `version` until it changes, or a scan someone
    /// asks for tries it again ([`Catalog::retry_failed_probes`]). `false`,
    /// writing nothing, when the file changed or went since it was read for
    /// probing.
    pub async fn probe_failed(
        &self,
        file: &ToProbe,
        version: u32,
        why: ProbeFailure,
        error: &str,
    ) -> Result<bool, CatalogError> {
        let error = truncated(error, PROBE_ERROR_AT_MOST);
        let code = why.code();
        let version = i64::from(version);
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!(
            "UPDATE files SET probe = NULL, probe_version = ?4, probe_error = ?5, probe_error_code = ?7,
                 duration = NULL, container = NULL,
                 video_codec = NULL, width = NULL, height = NULL, dynamic_range = NULL, dovi_profile = NULL,
                 bitrate = NULL, change_seq = ?6, probe_tries = 0, probe_retry_at = NULL, probe_retry_seq = NULL
             WHERE id = ?1 AND size = ?2 AND version IS ?3 AND missing_since IS NULL
                 AND (probe_version IS NULL OR probe_version < ?4)",
            file.id,
            file.size,
            file.version,
            version,
            error,
            seq,
            code
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Ok(false);
        }
        sqlx::query!("DELETE FROM file_tracks WHERE file_id = ?1", file.id).execute(&mut *tx).await?;
        copy_durations_of(&mut tx, file.id, seq).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Whether the folder of `file`, which couldn't be probed, can be read
    /// now; `None` when it isn't a file that failed (probed since, or gone).
    pub async fn unprobed_reachable(&self, file: Uuid) -> Result<Option<bool>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT l.reachable AS "reachable!: bool" FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.id = ?1 AND f.probe_error_code IS NOT NULL AND f.missing_since IS NULL"#,
            file
        )
        .fetch_optional(self.db.read())
        .await?)
    }

    /// Forgets that `file` couldn't be probed, so the next pass of its
    /// location probes it again: Tasks' Try again. Its location; `None`
    /// when it isn't a file that failed (probed since, or gone).
    pub async fn forget_probe_failure(&self, file: Uuid) -> Result<Option<Uuid>, CatalogError> {
        let mut tx = self.db.write().await?;
        let location = sqlx::query_scalar!(
            r#"UPDATE files SET probe_version = NULL, probe_error = NULL, probe_error_code = NULL
               WHERE id = ?1 AND probe_error_code IS NOT NULL AND missing_since IS NULL
               RETURNING location_id AS "location!: Uuid""#,
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(location)
    }

    /// Of `files`, those [`Catalog::forget_probe_failure`] would have probed
    /// again.
    pub async fn still_unprobed(&self, files: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let files = crate::ids_json(files);
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM files
               WHERE id IN (SELECT unhex(value) FROM json_each(?1))
                   AND probe_error_code IS NOT NULL AND missing_since IS NULL"#,
            files
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect())
    }

    /// A file couldn't be probed now (gone, a share asleep, the transcoder
    /// upset): it isn't tried again for a minute, then twice as long each
    /// time up to a day, unless it changes first. Returns how many times
    /// in a row it couldn't be; 0, writing nothing, when the file changed
    /// or went since it was read for probing.
    pub async fn probe_later(&self, file: &ToProbe) -> Result<u32, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(tries) = sqlx::query_scalar!(
            // Counted afresh once the file has changed since it last failed.
            r#"SELECT CASE WHEN probe_retry_seq IS change_seq THEN probe_tries ELSE 0 END AS "tries!: i64"
               FROM files WHERE id = ?1 AND size = ?2 AND version IS ?3"#,
            file.id,
            file.size,
            file.version
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(0);
        };
        let tries = u32::try_from(tries).unwrap_or(u32::MAX).saturating_add(1);
        let wait = probe_again_after(tries);
        let at = now.saturating_add(context::ms(wait));
        let stored = i64::from(tries);
        sqlx::query!(
            "UPDATE files SET probe_tries = ?2, probe_retry_at = ?3, probe_retry_seq = change_seq WHERE id = ?1",
            file.id,
            stored,
            at
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(tries)
    }

    /// Files of `locations` the transcoder couldn't read, for good or for
    /// now, are tried again at once: a scan someone asked for
    /// (scanning.md#errors), as what failed may have been the disk or the
    /// file's permissions, not the file.
    pub async fn retry_failed_probes(&self, locations: &[Uuid]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        for location in locations {
            sqlx::query!(
                "UPDATE files SET probe_version = CASE WHEN probe_error IS NULL THEN probe_version END,
                     probe_tries = 0, probe_retry_at = NULL, probe_retry_seq = NULL
                 WHERE location_id = ?1 AND (probe_error IS NOT NULL OR probe_retry_at IS NOT NULL)",
                location
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The catalog's change counter (catalog.md#changes): it moves on with
    /// every change, so a caller can tell whether anything changed since.
    pub async fn changes_seen(&self) -> Result<i64, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT value AS "value!: i64" FROM catalog_seq WHERE id = 1"#)
            .fetch_one(self.db.read())
            .await?)
    }

    /// The libraries that show a title with a file probed, or found not to
    /// be readable, since `seen` (a value of [`Catalog::changes_seen`], or
    /// what this answered last), and what to ask with next.
    pub async fn libraries_probed_since(&self, seen: i64) -> Result<(Vec<Uuid>, i64), CatalogError> {
        // Read before: a probe written meanwhile is found next time too.
        let now = self.changes_seen().await?;
        let probed = sqlx::query_scalar!(
            r#"SELECT DISTINCT l.library_id AS "id!: Uuid" FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.change_seq > ?1 AND f.probe_version IS NOT NULL"#,
            seen
        )
        .fetch_all(self.db.read())
        .await?;
        let mut libraries = Vec::new();
        for library in probed {
            libraries.extend(self.libraries_sharing(library).await);
        }
        libraries.sort_unstable();
        libraries.dedup();
        Ok((libraries, now))
    }

    /// Brings copies' durations up to date with their parts' files: every
    /// copy's, or with `since` (a value of [`Catalog::changes_seen`]) those
    /// of copies, and copies of files, changed after it. Probing keeps them
    /// so, but other changes to a copy (a file moved to a copy of its own,
    /// a part added, a file changed) don't yet. Returns how many changed.
    pub async fn recount_copy_durations(&self, since: Option<i64>) -> Result<u64, CatalogError> {
        // Read first: most of the time nothing is off, and nothing needs
        // the writer.
        let off = sqlx::query_scalar!(
            r#"SELECT c.id AS "id!: Uuid" FROM copies c
               WHERE (?1 IS NULL OR c.seq > ?1 OR c.id IN (
                         SELECT p.copy_id FROM files f JOIN copy_parts p ON p.file_id = f.id WHERE f.change_seq > ?1))
                 AND c.duration IS NOT (
                   SELECT CASE WHEN COUNT(*) = COUNT(COALESCE(p."end", f.duration))
                               THEN SUM(MAX(0, COALESCE(p."end", f.duration) - COALESCE(p.start, 0))) END
                   FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = c.id)"#,
            since
        )
        .fetch_all(self.db.read())
        .await?;
        if off.is_empty() {
            return Ok(0);
        }
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let mut changed = 0;
        for copy in off {
            changed += sqlx::query!(
                "UPDATE copies SET seq = ?2, duration = (
                     SELECT CASE WHEN COUNT(*) = COUNT(COALESCE(p.\"end\", f.duration))
                                 THEN SUM(MAX(0, COALESCE(p.\"end\", f.duration) - COALESCE(p.start, 0))) END
                     FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = copies.id)
                 WHERE id = ?1",
                copy,
                seq
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        tx.commit().await?;
        Ok(changed)
    }
}

/// How long a file waits after its `tries`th try that couldn't probe it.
pub fn probe_again_after(tries: u32) -> std::time::Duration {
    let doublings = tries.saturating_sub(1).min(20);
    PROBE_AGAIN_FIRST.saturating_mul(1 << doublings).min(PROBE_AGAIN_AT_MOST)
}

/// Each copy `file` is a part of takes its duration from its parts: the
/// sum of each from its start to its end (the file's when not set);
/// unknown while any part's is.
pub(crate) async fn copy_durations_of(
    tx: &mut Transaction<'static, Sqlite>,
    file: Uuid,
    seq: i64,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "UPDATE copies SET seq = ?2, duration = (
             SELECT CASE WHEN COUNT(*) = COUNT(COALESCE(p.\"end\", f.duration))
                         THEN SUM(MAX(0, COALESCE(p.\"end\", f.duration) - COALESCE(p.start, 0))) END
             FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = copies.id)
         WHERE id IN (SELECT copy_id FROM copy_parts WHERE file_id = ?1)",
        file,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// `text` cut to at most `most` bytes, at a character's edge.
fn truncated(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_wait_longer_each_time_up_to_a_day() {
        assert_eq!(probe_again_after(1), PROBE_AGAIN_FIRST);
        assert_eq!(probe_again_after(2), PROBE_AGAIN_FIRST * 2);
        assert_eq!(probe_again_after(3), PROBE_AGAIN_FIRST * 4);
        assert_eq!(probe_again_after(100), PROBE_AGAIN_AT_MOST);
    }

    #[test]
    fn reasons_are_cut_at_a_characters_edge() {
        assert_eq!(truncated("short", 10), "short");
        assert_eq!(truncated("abcdef", 3), "abc");
        assert_eq!(truncated("aé", 2), "a");
    }
}
