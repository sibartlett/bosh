//! What probing writes (scanning.md#reading-a-file): each file's probe,
//! whole, with the prober's version, the summary listings filter and sort
//! on (catalog.md#files), its audio and subtitle tracks, and the duration
//! of the copies it's a part of (catalog.md#copies).
//!
//! The probe is made outside a transaction, by the transcoder, so each
//! write checks that the file is as it was when it was read for probing
//! (overview.md#work-and-the-scheduler): a file that changed meanwhile
//! keeps no probe of what it was, and is probed again.

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{Catalog, CatalogError, next_seq};

/// The most of a probe kept, as JSON: the transcoder's own limit
/// (scanning.md#limits).
pub const PROBE_AT_MOST: usize = 64 * 1024;
/// The most of a failed probe's reason kept, in bytes.
pub const PROBE_ERROR_AT_MOST: usize = 1024;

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
    /// location is offline, and none of the files that are missing.
    pub async fn files_to_probe(
        &self,
        location: Uuid,
        version: u32,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<ToProbe>, CatalogError> {
        let version = i64::from(version);
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", l.id AS "location!: Uuid", l.connection_id AS "connection!: Uuid", l.root,
                      f.path, f.size, f.version
               FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.location_id = ?1 AND l.reachable = 1 AND f.missing_since IS NULL
                 AND (f.probe_version IS NULL OR f.probe_version < ?2)
                 AND (?3 IS NULL OR f.id > ?3)
               ORDER BY f.id LIMIT ?4"#,
            location,
            version,
            after,
            limit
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

    /// Keeps a file's probe, its summary and tracks, and its copies'
    /// durations. `false`, writing nothing, when the file changed or went
    /// since it was read for probing, or already has a probe at least as
    /// new.
    pub async fn probed(&self, file: &ToProbe, probed: &Probed) -> Result<bool, CatalogError> {
        if probed.probe.len() > PROBE_AT_MOST {
            return Err(CatalogError::Invalid { field: "probe", why: "it's too long" });
        }
        let version = i64::from(probed.version);
        let media = &probed.media;
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!(
            "UPDATE files SET probe = ?4, probe_version = ?5, probe_error = NULL, duration = ?6, container = ?7,
                 video_codec = ?8, width = ?9, height = ?10, dynamic_range = ?11, dovi_profile = ?12,
                 bitrate = ?13, change_seq = ?14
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

    /// The transcoder couldn't read a file, for good: what an earlier probe
    /// said of it goes, and it isn't probed again by a prober of `version`
    /// until it changes, or a scan someone asks for tries it again
    /// ([`Catalog::retry_failed_probes`]). `false`, writing nothing, when the
    /// file changed or went since it was read for probing.
    pub async fn probe_failed(&self, file: &ToProbe, version: u32, error: &str) -> Result<bool, CatalogError> {
        let error = truncated(error, PROBE_ERROR_AT_MOST);
        let version = i64::from(version);
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let changed = sqlx::query!(
            "UPDATE files SET probe = NULL, probe_version = ?4, probe_error = ?5, duration = NULL, container = NULL,
                 video_codec = NULL, width = NULL, height = NULL, dynamic_range = NULL, dovi_profile = NULL,
                 bitrate = NULL, change_seq = ?6
             WHERE id = ?1 AND size = ?2 AND version IS ?3 AND missing_since IS NULL
                 AND (probe_version IS NULL OR probe_version < ?4)",
            file.id,
            file.size,
            file.version,
            version,
            error,
            seq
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

    /// Files of `locations` the transcoder couldn't read are tried again:
    /// a scan someone asked for (scanning.md#errors), as what failed may
    /// have been the disk or the file's permissions, not the file.
    pub async fn retry_failed_probes(&self, locations: &[Uuid]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        for location in locations {
            sqlx::query!(
                "UPDATE files SET probe_version = NULL WHERE location_id = ?1 AND probe_error IS NOT NULL",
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

    /// Brings every copy's duration up to date with its parts' files.
    /// Probing keeps it so, but other changes to a copy (a file moved to a
    /// copy of its own, a part added or removed, a file changed) don't yet.
    /// Returns how many changed.
    pub async fn recount_copy_durations(&self) -> Result<u64, CatalogError> {
        // Read first: most of the time nothing is off, and nothing needs
        // the writer.
        let off = sqlx::query_scalar!(
            r#"SELECT c.id AS "id!: Uuid" FROM copies c WHERE c.duration IS NOT (
                   SELECT CASE WHEN COUNT(*) = COUNT(COALESCE(p."end", f.duration))
                               THEN SUM(MAX(0, COALESCE(p."end", f.duration) - COALESCE(p.start, 0))) END
                   FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = c.id)"#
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

/// Each copy `file` is a part of takes its duration from its parts: the
/// sum of each from its start to its end (the file's when not set);
/// unknown while any part's is.
async fn copy_durations_of(tx: &mut Transaction<'static, Sqlite>, file: Uuid, seq: i64) -> Result<(), CatalogError> {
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
    fn reasons_are_cut_at_a_characters_edge() {
        assert_eq!(truncated("short", 10), "short");
        assert_eq!(truncated("abcdef", 3), "abc");
        assert_eq!(truncated("aé", 2), "a");
    }
}
