//! Seek previews and the background work's switches (scanning.md#background-work):
//! which files get previews, the sets made for them by fingerprint (the
//! sheets are files the playback part keeps in `generated/`), the
//! files the transcoder couldn't make them for, and each library's switches,
//! kept in its `settings`.
//!
//! A file gets previews when it's a video (probed, with a video stream and
//! a length) in a movies, shows or videos library with them on, and has a
//! fingerprint (`.strm` copies have none: the transcoder makes previews
//! only from files on disk). Files with the same fingerprint and size share
//! one set.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Catalog, CatalogError, now_ms};

/// The most of the transcoder's words kept for a failure, in bytes.
pub const PREVIEW_ERROR_AT_MOST: usize = 1024;

/// A file to make previews for, as it was when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToPreview {
    pub id: Uuid,
    pub location: Uuid,
    pub connection: Uuid,
    pub root: String,
    pub path: String,
    pub fingerprint: Vec<u8>,
    pub size: i64,
}

impl ToPreview {
    /// The set's key: its fingerprint and size, as the sheets' folder is
    /// named.
    pub fn key(&self) -> PreviewKey {
        PreviewKey { fingerprint: self.fingerprint.clone(), size: self.size }
    }
}

/// What a set of previews is known by: a file's fingerprint and size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreviewKey {
    pub fingerprint: Vec<u8>,
    pub size: i64,
}

impl PreviewKey {
    /// The name of its sheets' folder: the fingerprint in hex and the size.
    pub fn folder(&self) -> String {
        let mut name = String::with_capacity(self.fingerprint.len() * 2 + 21);
        for byte in &self.fingerprint {
            name.push_str(&format!("{byte:02x}"));
        }
        name.push('-');
        name.push_str(&self.size.to_string());
        name
    }
}

/// A set of previews made: what the play answer and Jellyfin's
/// `Trickplay` give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSet {
    pub key: PreviewKey,
    /// When it was made (milliseconds since 1970): its sheets' addresses
    /// change with it.
    pub made: i64,
    /// One thumbnail's pixels.
    pub width: i64,
    pub height: i64,
    pub interval_ms: i64,
    pub columns: i64,
    pub rows: i64,
    /// Thumbnails in all.
    pub count: i64,
    pub sheets: i64,
    /// The sheets' bytes, as written.
    pub bytes: i64,
}

/// What the transcoder made, to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewsMade {
    /// The transcoder's `trickplay_version`.
    pub version: u32,
    pub width: i64,
    pub height: i64,
    pub interval_ms: i64,
    pub columns: i64,
    pub rows: i64,
    pub count: i64,
    pub sheets: i64,
    pub bytes: i64,
}

/// Why previews couldn't be made for a file, for good: kept as a code the
/// client words ([`PreviewFailure::code`]), beside what the transcoder said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFailure {
    /// The transcoder couldn't read its video: damaged, most likely.
    Unreadable,
    /// The transcoder wouldn't make them: it found no video, or no length.
    Refused,
    /// The transcoder's answer wasn't a set of previews.
    AnswerUnreadable,
}

impl PreviewFailure {
    /// The code the API sends: `unreadable`, `refused`, `answer_unreadable`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Refused => "refused",
            Self::AnswerUnreadable => "answer_unreadable",
        }
    }
}

/// A file previews couldn't be made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedPreview {
    pub file: Uuid,
    pub library: Uuid,
    pub library_name: String,
    /// Its path in its location, and the location's root.
    pub root: String,
    pub path: String,
    /// A [`PreviewFailure::code`].
    pub code: String,
    /// The transcoder's own words.
    pub said: String,
    /// When it failed (milliseconds since 1970).
    pub failed: i64,
}

/// How far seek previews have got, over the files they apply to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreviewCounts {
    /// Video files in the libraries that have them on.
    pub files: u64,
    /// Of them, those with previews made (perhaps by an older transcoder,
    /// to be made again).
    pub made: u64,
    /// Those still to make, older transcoders' among them.
    pub to_go: u64,
    /// Those the transcoder couldn't make them for.
    pub failed: u64,
    /// The bytes every set kept takes, the libraries' with them off too.
    pub bytes: i64,
}

/// A library's background work switches (scanning.md#background-work).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Background {
    /// Seek previews; on for a new library.
    pub previews: bool,
    /// Text subtitles read out ahead of their first use; on for a new
    /// library. Kept for when that work is built.
    pub subtitles: bool,
    /// Whether `.strm` copies get background work too; off for a new
    /// library, as it reads whole streams.
    pub strm: bool,
}

impl Default for Background {
    fn default() -> Self {
        Self { previews: true, subtitles: true, strm: false }
    }
}

/// A change to a library's switches: those given change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackgroundChange {
    pub previews: Option<bool>,
    pub subtitles: Option<bool>,
    pub strm: Option<bool>,
}

impl BackgroundChange {
    pub fn is_empty(&self) -> bool {
        self.previews.is_none() && self.subtitles.is_none() && self.strm.is_none()
    }
}

/// A library whose kind of work is off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryOff {
    pub id: Uuid,
    pub name: String,
}

fn bit(value: Option<i64>, default: bool) -> bool {
    value.map_or(default, |v| v != 0)
}

impl Catalog {
    /// Reachable locations with files to make previews for by a transcoder
    /// of `version`: none made, or an older transcoder's; failures wait for
    /// the file to change, or Try again.
    pub async fn locations_to_preview(&self, version: u32) -> Result<Vec<Uuid>, CatalogError> {
        let version = i64::from(version);
        Ok(sqlx::query_scalar!(
            r#"SELECT l.id AS "id!: Uuid" FROM locations l JOIN libraries lib ON lib.id = l.library_id
               WHERE l.reachable = 1 AND lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                   AND EXISTS (
                       SELECT 1 FROM files f WHERE f.location_id = l.id AND f.fingerprint IS NOT NULL
                           AND f.missing_since IS NULL AND f.video_codec IS NOT NULL AND f.duration > 0
                           AND NOT EXISTS (SELECT 1 FROM previews p
                               WHERE p.fingerprint = f.fingerprint AND p.size = f.size
                                   AND (p.error_code IS NOT NULL OR p.version >= ?1)))
               ORDER BY lib.position, l.position"#,
            version
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Up to `limit` of a location's files to make previews for by a
    /// transcoder of `version`, the newest first, before `before`; none
    /// while previews are off for its library or it's unreachable.
    pub async fn files_to_preview(
        &self,
        location: Uuid,
        version: u32,
        before: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<ToPreview>, CatalogError> {
        let (version, limit) = (i64::from(version), i64::from(limit));
        let rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", f.location_id AS "location!: Uuid", l.connection_id AS "connection!: Uuid",
                      l.root, f.path, f.fingerprint AS "fingerprint!: Vec<u8>", f.size
               FROM files f JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE f.location_id = ?1 AND (?3 IS NULL OR f.id < ?3) AND l.reachable = 1
                   AND lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                   AND f.fingerprint IS NOT NULL AND f.missing_since IS NULL AND f.video_codec IS NOT NULL
                   AND f.duration > 0
                   AND NOT EXISTS (SELECT 1 FROM previews p
                       WHERE p.fingerprint = f.fingerprint AND p.size = f.size
                           AND (p.error_code IS NOT NULL OR p.version >= ?2))
               ORDER BY f.id DESC LIMIT ?4"#,
            location,
            version,
            before,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ToPreview {
                id: r.id,
                location: r.location,
                connection: r.connection,
                root: r.root,
                path: r.path,
                fingerprint: r.fingerprint,
                size: r.size,
            })
            .collect())
    }

    /// One file to make previews for by a transcoder of `version`, as
    /// [`Catalog::files_to_preview`] reads them; `None` when it needs none
    /// (made, failed, off, or not a video), or can't be read now.
    pub async fn file_to_preview(&self, file: Uuid, version: u32) -> Result<Option<ToPreview>, CatalogError> {
        let version = i64::from(version);
        let row = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", f.location_id AS "location!: Uuid", l.connection_id AS "connection!: Uuid",
                      l.root, f.path, f.fingerprint AS "fingerprint!: Vec<u8>", f.size
               FROM files f JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE f.id = ?1 AND l.reachable = 1
                   AND lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                   AND f.fingerprint IS NOT NULL AND f.missing_since IS NULL AND f.video_codec IS NOT NULL
                   AND f.duration > 0
                   AND NOT EXISTS (SELECT 1 FROM previews p
                       WHERE p.fingerprint = f.fingerprint AND p.size = f.size
                           AND (p.error_code IS NOT NULL OR p.version >= ?2))"#,
            file,
            version
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| ToPreview {
            id: r.id,
            location: r.location,
            connection: r.connection,
            root: r.root,
            path: r.path,
            fingerprint: r.fingerprint,
            size: r.size,
        }))
    }

    /// A work's files that need previews from a transcoder of `version`,
    /// with their locations: those of its copies of one file, as a copy of
    /// several gets none yet (playback.md#progress-and-markers).
    pub async fn work_files_to_preview(&self, work: Uuid, version: u32) -> Result<Vec<(Uuid, Uuid)>, CatalogError> {
        let version = i64::from(version);
        let rows = sqlx::query!(
            r#"SELECT f.location_id AS "location!: Uuid", f.id AS "file!: Uuid"
               FROM copies c JOIN copy_parts cp ON cp.copy_id = c.id JOIN files f ON f.id = cp.file_id
                   JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE c.work_id = ?1 AND (SELECT COUNT(*) FROM copy_parts o WHERE o.copy_id = c.id) = 1
                   AND l.reachable = 1 AND lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                   AND f.fingerprint IS NOT NULL AND f.missing_since IS NULL AND f.video_codec IS NOT NULL
                   AND f.duration > 0
                   AND NOT EXISTS (SELECT 1 FROM previews p
                       WHERE p.fingerprint = f.fingerprint AND p.size = f.size
                           AND (p.error_code IS NOT NULL OR p.version >= ?2))
               ORDER BY f.id"#,
            work,
            version
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.location, r.file)).collect())
    }

    /// Keeps a set made for `key`, in place of what was kept: what the
    /// sheets were made of. Returns the files with that fingerprint, which
    /// have them now.
    pub async fn previews_made(&self, key: &PreviewKey, made: &PreviewsMade) -> Result<Vec<Uuid>, CatalogError> {
        let now = now_ms(&self.context);
        let version = i64::from(made.version);
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO previews (fingerprint, size, version, made, width, height, interval_ms, columns, rows, count,
                                   sheets, bytes, error_code, error, failed_file)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL, NULL)
             ON CONFLICT (fingerprint, size) DO UPDATE SET
                 version = excluded.version, made = excluded.made, width = excluded.width,
                 height = excluded.height, interval_ms = excluded.interval_ms, columns = excluded.columns,
                 rows = excluded.rows, count = excluded.count, sheets = excluded.sheets, bytes = excluded.bytes,
                 error_code = NULL, error = NULL, failed_file = NULL",
            key.fingerprint,
            key.size,
            version,
            now,
            made.width,
            made.height,
            made.interval_ms,
            made.columns,
            made.rows,
            made.count,
            made.sheets,
            made.bytes,
        )
        .execute(&mut *tx)
        .await?;
        let files = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM files WHERE fingerprint = ?1 AND size = ?2 ORDER BY id"#,
            key.fingerprint,
            key.size
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(files)
    }

    /// Marks `key` as failed for `file`, for good until the file changes
    /// or an administrator says Try again: `why`, and the transcoder's own
    /// words. What was made before (an older transcoder's) is let go: the
    /// caller removes its sheets.
    pub async fn previews_failed(
        &self,
        key: &PreviewKey,
        file: Uuid,
        version: u32,
        why: PreviewFailure,
        said: &str,
    ) -> Result<(), CatalogError> {
        let now = now_ms(&self.context);
        let version = i64::from(version);
        let code = why.code();
        let said = cut(said, PREVIEW_ERROR_AT_MOST);
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO previews (fingerprint, size, version, made, bytes, error_code, error, failed_file)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7)
             ON CONFLICT (fingerprint, size) DO UPDATE SET
                 version = excluded.version, made = excluded.made, width = NULL, height = NULL,
                 interval_ms = NULL, columns = NULL, rows = NULL, count = NULL, sheets = NULL, bytes = 0,
                 error_code = excluded.error_code, error = excluded.error, failed_file = excluded.failed_file",
            key.fingerprint,
            key.size,
            version,
            now,
            code,
            said,
            file,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The previews made for `file`, if any.
    pub async fn previews_of_file(&self, file: Uuid) -> Result<Option<PreviewSet>, CatalogError> {
        Ok(self.previews_of_files(&[file]).await?.remove(&file))
    }

    /// The previews made for each of `files` that has them.
    pub async fn previews_of_files(&self, files: &[Uuid]) -> Result<HashMap<Uuid, PreviewSet>, CatalogError> {
        if files.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = crate::played::as_json(files);
        let rows = sqlx::query!(
            r#"SELECT f.id AS "file!: Uuid", p.fingerprint AS "fingerprint!: Vec<u8>", p.size, p.made,
                      p.width AS "width!: i64", p.height AS "height!: i64", p.interval_ms AS "interval_ms!: i64",
                      p.columns AS "columns!: i64", p.rows AS "rows!: i64", p.count AS "count!: i64",
                      p.sheets AS "sheets!: i64", p.bytes
               FROM files f JOIN previews p ON p.fingerprint = f.fingerprint AND p.size = f.size
               WHERE f.id IN (SELECT unhex(value) FROM json_each(?1)) AND p.error_code IS NULL
                   AND p.sheets > 0"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let set = PreviewSet {
                    key: PreviewKey { fingerprint: r.fingerprint, size: r.size },
                    made: r.made,
                    width: r.width,
                    height: r.height,
                    interval_ms: r.interval_ms,
                    columns: r.columns,
                    rows: r.rows,
                    count: r.count,
                    sheets: r.sheets,
                    bytes: r.bytes,
                };
                (r.file, set)
            })
            .collect())
    }

    /// How far seek previews have got for a transcoder of `version`
    /// ([`PreviewCounts`]).
    pub async fn preview_counts(&self, version: u32) -> Result<PreviewCounts, CatalogError> {
        let version = i64::from(version);
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "files!: i64",
                      COALESCE(SUM(p.error_code IS NULL AND p.sheets > 0), 0) AS "made!: i64",
                      COALESCE(SUM(p.fingerprint IS NULL OR (p.error_code IS NULL AND p.version < ?1)), 0)
                          AS "to_go!: i64",
                      COALESCE(SUM(p.error_code IS NOT NULL), 0) AS "failed!: i64"
               FROM files f JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
                   LEFT JOIN previews p ON p.fingerprint = f.fingerprint AND p.size = f.size
               WHERE lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
                   AND f.fingerprint IS NOT NULL AND f.missing_since IS NULL AND f.video_codec IS NOT NULL
                   AND f.duration > 0"#,
            version
        )
        .fetch_one(self.db.read())
        .await?;
        let bytes = sqlx::query_scalar!(r#"SELECT COALESCE(SUM(bytes), 0) AS "bytes!: i64" FROM previews"#)
            .fetch_one(self.db.read())
            .await?;
        let count = |n: i64| u64::try_from(n).unwrap_or(0);
        Ok(PreviewCounts {
            files: count(row.files),
            made: count(row.made),
            to_go: count(row.to_go),
            failed: count(row.failed),
            bytes,
        })
    }

    /// Sets made since `since` (milliseconds since 1970), for the pace.
    pub async fn previews_made_since(&self, since: i64) -> Result<u64, CatalogError> {
        let n = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM previews WHERE error_code IS NULL AND made >= ?1"#,
            since
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The files previews couldn't be made for, in the libraries that have
    /// them on, the latest first, at most `limit`, and how many in all.
    pub async fn failed_previews(&self, limit: u32) -> Result<(Vec<FailedPreview>, u64), CatalogError> {
        let limit = i64::from(limit);
        // One file for each failed set: the one it failed for, if it's
        // still there in a library with previews on, else the first such
        // with its fingerprint.
        let rows = sqlx::query!(
            r#"SELECT f.id AS "file!: Uuid", lib.id AS "library!: Uuid", lib.name AS "library_name!",
                      l.root AS "root!", f.path AS "path!", p.error_code AS "code!", p.error AS "said!",
                      p.made AS "failed!"
               FROM previews p JOIN files f ON f.id = COALESCE(
                       (SELECT o.id FROM files o JOIN locations ol ON ol.id = o.location_id
                            JOIN libraries ob ON ob.id = ol.library_id
                        WHERE o.id = p.failed_file AND o.fingerprint = p.fingerprint
                            AND o.size = p.size AND o.missing_since IS NULL
                            AND ob.kind IN ('movies', 'shows', 'videos')
                            AND coalesce(json_extract(ob.settings, '$.background.previews'), 1) != 0),
                       (SELECT o.id FROM files o JOIN locations ol ON ol.id = o.location_id
                            JOIN libraries ob ON ob.id = ol.library_id
                        WHERE o.fingerprint = p.fingerprint AND o.size = p.size
                            AND o.missing_since IS NULL
                            AND ob.kind IN ('movies', 'shows', 'videos')
                            AND coalesce(json_extract(ob.settings, '$.background.previews'), 1) != 0
                        ORDER BY o.id LIMIT 1))
                   JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE p.error_code IS NOT NULL AND lib.kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0
               ORDER BY p.made DESC, f.id"#
        )
        .fetch_all(self.db.read())
        .await?;
        let total = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let failed = rows
            .into_iter()
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .map(|r| FailedPreview {
                file: r.file,
                library: r.library,
                library_name: r.library_name,
                root: r.root,
                path: r.path,
                code: r.code,
                said: r.said,
                failed: r.failed,
            })
            .collect();
        Ok((failed, total))
    }

    /// Forgets that previews couldn't be made for `file`'s fingerprint, so
    /// they're made again (Try again). Whether it had failed.
    pub async fn forget_preview_failure(&self, file: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let done = sqlx::query!(
            "DELETE FROM previews WHERE error_code IS NOT NULL AND (fingerprint, size) IN
                 (SELECT fingerprint, size FROM files WHERE id = ?1 AND fingerprint IS NOT NULL)",
            file
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }

    /// The sets no file has any more (gone with the last file that had
    /// their fingerprint), let go: their keys, for the caller to remove
    /// their sheets.
    pub async fn forget_unused_previews(&self) -> Result<Vec<PreviewKey>, CatalogError> {
        let mut tx = self.db.write().await?;
        let rows = sqlx::query!(
            r#"DELETE FROM previews WHERE NOT EXISTS
                   (SELECT 1 FROM files f WHERE f.fingerprint = previews.fingerprint AND f.size = previews.size)
               RETURNING fingerprint AS "fingerprint!: Vec<u8>", size AS "size!: i64""#
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows.into_iter().map(|r| PreviewKey { fingerprint: r.fingerprint, size: r.size }).collect())
    }

    /// The keys of every set made.
    pub async fn made_preview_keys(&self) -> Result<Vec<PreviewKey>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT fingerprint AS "fingerprint!: Vec<u8>", size AS "size!" FROM previews WHERE error_code IS NULL"#
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| PreviewKey { fingerprint: r.fingerprint, size: r.size }).collect())
    }

    /// Lets go of `keys`' sets, so they're made again.
    pub async fn forget_previews(&self, keys: &[PreviewKey]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        for key in keys {
            sqlx::query!("DELETE FROM previews WHERE fingerprint = ?1 AND size = ?2", key.fingerprint, key.size)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Lets go of the previews made for `library`'s files, but those
    /// another library with previews on still uses: their keys, for the
    /// caller to remove their sheets, and the bytes freed.
    pub async fn forget_library_previews(&self, library: Uuid) -> Result<(Vec<PreviewKey>, i64), CatalogError> {
        let mut tx = self.db.write().await?;
        let rows = sqlx::query!(
            r#"DELETE FROM previews WHERE (fingerprint, size) IN (
                   SELECT f.fingerprint, f.size FROM files f JOIN locations l ON l.id = f.location_id
                   WHERE l.library_id = ?1 AND f.fingerprint IS NOT NULL)
                 AND NOT EXISTS (
                   SELECT 1 FROM files f JOIN locations l ON l.id = f.location_id
                       JOIN libraries lib ON lib.id = l.library_id
                   WHERE f.fingerprint = previews.fingerprint AND f.size = previews.size AND lib.id != ?1
                       AND lib.kind IN ('movies', 'shows', 'videos')
                       AND coalesce(json_extract(lib.settings, '$.background.previews'), 1) != 0)
               RETURNING fingerprint AS "fingerprint!: Vec<u8>", size AS "size!: i64", bytes AS "bytes!: i64""#,
            library
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let bytes = rows.iter().map(|r| r.bytes).sum();
        Ok((rows.into_iter().map(|r| PreviewKey { fingerprint: r.fingerprint, size: r.size }).collect(), bytes))
    }

    /// The bytes the previews made for `library`'s files take: each set
    /// once, however many of its files share it.
    pub async fn library_previews_bytes(&self, library: Uuid) -> Result<i64, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT COALESCE(SUM(p.bytes), 0) AS "bytes!: i64" FROM previews p
               WHERE (p.fingerprint, p.size) IN (
                   SELECT f.fingerprint, f.size FROM files f JOIN locations l ON l.id = f.location_id
                   WHERE l.library_id = ?1 AND f.fingerprint IS NOT NULL)"#,
            library
        )
        .fetch_one(self.db.read())
        .await?)
    }

    /// The libraries previews are off for, of those that can have them, in
    /// the shared order.
    pub async fn libraries_without_previews(&self) -> Result<Vec<LibraryOff>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name FROM libraries
               WHERE kind IN ('movies', 'shows', 'videos')
                   AND coalesce(json_extract(settings, '$.background.previews'), 1) = 0
               ORDER BY position"#
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| LibraryOff { id: r.id, name: r.name }).collect())
    }

    /// How many libraries can have previews (movies, shows, videos).
    pub async fn libraries_for_previews(&self) -> Result<u64, CatalogError> {
        let n = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM libraries WHERE kind IN ('movies', 'shows', 'videos')"#
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// What a file is of, to say what's being made: its work's title and
    /// year, and its show's for an episode.
    pub async fn title_of_file(&self, file: Uuid) -> Result<Option<String>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT w.title AS "title!", w.year, s.title AS "show?: String"
               FROM copy_parts cp JOIN copies c ON c.id = cp.copy_id JOIN works w ON w.id = c.work_id
                   LEFT JOIN works s ON s.id = w.root_id AND w.root_id != w.id
               WHERE cp.file_id = ?1 ORDER BY c.added LIMIT 1"#,
            file
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| match (r.show, r.year) {
            (Some(show), _) => format!("{show}: {}", r.title),
            (None, Some(year)) => format!("{} ({year})", r.title),
            (None, None) => r.title,
        }))
    }

    /// A library's background work switches; `None` when there's no such
    /// library.
    pub async fn library_background(&self, library: Uuid) -> Result<Option<Background>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT json_extract(settings, '$.background.previews') AS "previews?: i64",
                      json_extract(settings, '$.background.subtitles') AS "subtitles?: i64",
                      json_extract(settings, '$.background.strm') AS "strm?: i64"
               FROM libraries WHERE id = ?1"#,
            library
        )
        .fetch_optional(self.db.read())
        .await?;
        let defaults = Background::default();
        Ok(row.map(|r| Background {
            previews: bit(r.previews, defaults.previews),
            subtitles: bit(r.subtitles, defaults.subtitles),
            strm: bit(r.strm, defaults.strm),
        }))
    }

    /// Changes a library's background work switches: those `change` gives.
    /// The switches as they are after; `None` when there's no such library.
    pub async fn set_library_background(
        &self,
        library: Uuid,
        change: BackgroundChange,
    ) -> Result<Option<Background>, CatalogError> {
        let Some(before) = self.library_background(library).await? else { return Ok(None) };
        let after = Background {
            previews: change.previews.unwrap_or(before.previews),
            subtitles: change.subtitles.unwrap_or(before.subtitles),
            strm: change.strm.unwrap_or(before.strm),
        };
        if after == before {
            return Ok(Some(after));
        }
        let mut tx = self.db.write().await?;
        let seq = crate::next_seq(&mut tx).await?;
        let done = sqlx::query!(
            "UPDATE libraries SET settings = json_set(settings, '$.background.previews', json(?2),
                     '$.background.subtitles', json(?3), '$.background.strm', json(?4)), seq = ?5
             WHERE id = ?1",
            library,
            if after.previews { "true" } else { "false" },
            if after.subtitles { "true" } else { "false" },
            if after.strm { "true" } else { "false" },
            seq
        )
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Ok(None);
        }
        tx.commit().await?;
        Ok(Some(after))
    }
}

/// `text`, at most `most` bytes, cut at a character's end.
fn cut(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_names_its_folder_by_fingerprint_and_size() {
        let key = PreviewKey { fingerprint: vec![0x0a, 0xff, 0x01], size: 1234 };
        assert_eq!(key.folder(), "0aff01-1234");
    }

    #[test]
    fn what_the_transcoder_said_is_cut_at_a_character() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("hello", 10), "hello");
    }
}
