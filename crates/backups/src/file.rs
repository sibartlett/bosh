// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/backup.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its checked copy of the database (`VACUUM INTO` a
// partial file, checked, then renamed), with the uploads, the keys' bundle
// and what the backup is added into the same file.
//! One backup file ([ops.md](../../../specs/ops.md#backups)): a SQLite
//! database itself, so restoring is copying a file. It's the server's
//! database as `VACUUM INTO` copied it while the server ran, with
//!
//! - `bosh_backup`, one row: the file's format, the version that made it,
//!   when and why, whether it holds the keys, and what it holds;
//! - `bosh_backup_files`: the pictures and subtitles people uploaded, by
//!   their place in the data folder, with their bytes;
//! - `backup_keys`, the server's keys sealed with the backup passphrase, as
//!   the database holds them, kept only when they're the keys the server
//!   has now;
//!
//! and without the web client's sessions and apps' tokens: a restored
//! server signs everyone in again. It's checked (`PRAGMA integrity_check`,
//! and a schema this version opens) before it gets its name.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use db::Db;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};

use crate::fs::{make_private, sync_dir};
use crate::keys::{Bundle, KeyPair};
use crate::{Kind, names};

/// The file's format. A newer one is refused.
pub const FORMAT: i64 = 1;
/// The most the uploads in one backup may add up to; past it, the backup
/// says how many were left out (ops.md#limits).
pub const UPLOADS_AT_MOST: u64 = 2 * 1024 * 1024 * 1024;
/// Who's signed in, apps waiting to (Quick Connect), and sessions ended:
/// never in a backup, nor in a restored server (but for
/// [`carry_ended_sessions`]).
const SIGNED_IN: [(&str, &str); 4] = [
    ("sessions", "DELETE FROM sessions"),
    ("jellyfin_tokens", "DELETE FROM jellyfin_tokens"),
    ("quick_connect_requests", "DELETE FROM quick_connect_requests"),
    ("ended_sessions", "DELETE FROM ended_sessions"),
];
/// What's derived from what the server has, made again when next asked
/// for: never in a backup (catalog.md#a-collections-cover). Its pictures
/// aren't uploads, so they're never added. Converted downloads, their files
/// and the devices that collect them are made again on request
/// (playback.md#converted-downloads), their files in `conversions/` never
/// backed up; so are browsers' push subscriptions for those devices, sent
/// again by the web client (notifications.md#downloads-by-web-push). The
/// server's VAPID key is kept, so the browsers' subscriptions still hold.
const DERIVED: [(&str, &str); 5] = [
    ("composed_covers", "DELETE FROM composed_covers"),
    ("downloads", "DELETE FROM downloads"),
    ("download_files", "DELETE FROM download_files"),
    ("push_subscriptions", "DELETE FROM push_subscriptions"),
    ("download_devices", "DELETE FROM download_devices"),
];
/// The ended sessions' table, as its migration makes it: a backup from an
/// older version may not have it yet when they're carried in.
const ENDED_SESSIONS: &str = "CREATE TABLE IF NOT EXISTS ended_sessions (
    token_hash BLOB PRIMARY KEY NOT NULL,
    reason TEXT NOT NULL,
    created INTEGER NOT NULL,
    last_used INTEGER NOT NULL
) WITHOUT ROWID";
/// The backups a database was restored from, as its migration makes it:
/// noted as a backup is put in place, before it's migrated.
const RESTORED_BACKUPS: &str = "CREATE TABLE IF NOT EXISTS restored_backups (
    made INTEGER NOT NULL,
    kind TEXT
)";
/// How long opening a backup waits on a lock: no one else should hold one.
const BUSY_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("this file isn't a Bosh backup, or it's damaged: {0}")]
    Damaged(Damage),
    #[error("this backup is from a newer version of Bosh{}: update this server first", version.as_deref().map(|v| format!(" ({v})")).unwrap_or_default())]
    Newer { version: Option<String> },
    #[error("can't write the backup at {0}: {1}")]
    Write(PathBuf, #[source] io::Error),
    /// A step of putting the checked backup in place: saving, making it
    /// private, naming it.
    #[error("can't write the backup at {0}: {1}: {2}")]
    Finishing(PathBuf, &'static str, #[source] io::Error),
    /// An uploaded file, to put in the backup, that couldn't be read.
    #[error("can't read the upload at {0} to back it up: {1}")]
    ReadUpload(PathBuf, #[source] io::Error),
    #[error(transparent)]
    Db(#[from] db::DbError),
    #[error("the backup at {0} couldn't be read or written: {1}")]
    Sql(PathBuf, #[source] sqlx::Error),
}

/// Why a file isn't a backup this version can read: a stable code
/// (`unreadable`, `inconsistent`, `not_bosh`, `undescribed`) and what
/// SQLite or the system said, as it said it, where it said anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Damage {
    /// SQLite couldn't open or read it: what SQLite, the system or sqlx
    /// said.
    Unreadable(String),
    /// The integrity check found it inconsistent: its first findings.
    Inconsistent(String),
    /// A SQLite database, but not Bosh's.
    NotBosh,
    /// A backup's table that doesn't say what it holds.
    Undescribed,
}

impl Damage {
    /// SQLite's or the system's own words, under what sqlx wrapped them
    /// in; sqlx's own trouble (a value it couldn't decode, which names the
    /// column) as sqlx says it.
    fn from_sql(err: &sqlx::Error) -> Self {
        match err {
            sqlx::Error::Database(db) => Self::Unreadable(db.message().to_owned()),
            sqlx::Error::Io(io) => Self::Unreadable(io.to_string()),
            err => Self::Unreadable(err.to_string()),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreadable(_) => "unreadable",
            Self::Inconsistent(_) => "inconsistent",
            Self::NotBosh => "not_bosh",
            Self::Undescribed => "undescribed",
        }
    }

    /// What SQLite, the system or sqlx said, as it said it.
    pub fn said(&self) -> Option<&str> {
        match self {
            Self::Unreadable(said) | Self::Inconsistent(said) => Some(said),
            Self::NotBosh | Self::Undescribed => None,
        }
    }
}

impl std::fmt::Display for Damage {
    /// In English, for logs and tools.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(said) | Self::Inconsistent(said) => f.write_str(said),
            Self::NotBosh => f.write_str("it isn't a Bosh database"),
            Self::Undescribed => f.write_str("it doesn't say what it is"),
        }
    }
}

/// What the system or the database itself said, under what the server
/// (or sqlx) wrapped it in.
pub(crate) fn innermost(err: &(dyn std::error::Error + 'static)) -> String {
    let mut inner = err;
    while let Some(source) = inner.source() {
        inner = source;
    }
    inner.to_string()
}

impl FileError {
    /// Why a backup can't be read or restored, as a code the client words
    /// (`unreadable`, `inconsistent`, `not_bosh`, `undescribed`, `newer`),
    /// with what goes in the words: `said`, what SQLite or the system said,
    /// or `version`, the newer version that made it.
    pub fn problem(&self) -> crate::Reason {
        let reason = crate::Reason::new;
        match self {
            Self::Damaged(damage) => match damage.said() {
                Some(said) => reason(damage.code()).with("said", said),
                None => reason(damage.code()),
            },
            Self::Newer { version: Some(version) } => reason("newer").with("version", version),
            Self::Newer { version: None } => reason("newer"),
            Self::Write(_, err) | Self::Finishing(_, _, err) | Self::ReadUpload(_, err) => {
                reason("unreadable").with("said", err)
            }
            Self::Db(err) => reason("unreadable").with("said", innermost(err)),
            Self::Sql(_, err) => reason("unreadable").with("said", innermost(err)),
        }
    }
}

/// What a backup holds and says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// The version of Bosh that made it; `None` for a plain copy of a
    /// database.
    pub version: Option<String>,
    /// When it was made, in milliseconds since 1970.
    pub made: i64,
    /// Why; `None` for a plain copy of a database.
    pub kind: Option<Kind>,
    /// Whether it holds the server's keys, sealed with a passphrase.
    pub keys: bool,
    /// The uploads it holds, and those left out past the limit.
    pub uploads: u64,
    pub uploads_left_out: u64,
    /// The server's name then.
    pub server_name: Option<String>,
    pub accounts: i64,
    pub libraries: i64,
}

/// How this version opens a backup's schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    /// As it is.
    Current,
    /// Migrated as it's restored, as an upgrade is.
    Older,
}

/// A backup, checked: whole, from this version or an older one.
#[derive(Debug, Clone)]
pub struct Checked {
    pub info: Info,
    pub opens: Opens,
    /// The keys, sealed, when it holds them.
    pub bundle: Option<Bundle>,
}

/// An uploaded file to put in a backup: where it is in the data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    /// Relative to the data folder, with `/`: `blobs/ab/<sha256>`.
    pub path: String,
}

impl Upload {
    pub fn blob(hash: &str) -> Option<Self> {
        is_hash(hash).then(|| Self { path: format!("blobs/{}/{hash}", &hash[..2]) })
    }
}

fn sql(path: &Path) -> impl Fn(sqlx::Error) -> FileError + '_ {
    move |err| FileError::Sql(path.to_owned(), err)
}

/// Opens a backup file to read it: never made, never changed, no journal
/// or WAL files beside it.
async fn open_read(path: &Path) -> Result<SqliteConnection, FileError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(true)
        .busy_timeout(BUSY_WAIT)
        .disable_statement_logging();
    options.connect().await.map_err(|err| FileError::Damaged(Damage::from_sql(&err)))
}

/// Opens a database file to change it, with its rollback journal in
/// `journal`: on disk beside it for a file that must survive a crash, in
/// memory for a partial backup, which a crash leaves to be removed anyway
/// (and whose journal would otherwise take the folder's permissions, not
/// the partial's own, on Windows).
async fn open_write(path: &Path, journal: SqliteJournalMode) -> Result<SqliteConnection, FileError> {
    SqliteConnectOptions::new()
        .filename(path)
        .journal_mode(journal)
        .busy_timeout(BUSY_WAIT)
        .foreign_keys(false)
        .disable_statement_logging()
        .connect()
        .await
        .map_err(sql(path))
}

async fn has_table(conn: &mut SqliteConnection, table: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)")
        .bind(table)
        .fetch_one(conn)
        .await
}

/// What to write a backup from.
pub struct Source<'a> {
    pub db: &'a Db,
    /// The data folder, which uploads are relative to.
    pub data: &'a Path,
    pub kind: Kind,
    pub made: i64,
    /// The keys the server has now, to tell whether the database's bundle
    /// holds them; `None` when they can't be read (no bundle goes in).
    pub keys: Option<&'a KeyPair>,
    pub uploads: &'a [Upload],
    /// This run, which names its partial file.
    pub run: uuid::Uuid,
}

/// Writes a backup to `dir/name` (or `name` with `-2`… when it's taken) and
/// answers where it went and what it holds. Written to a partial file
/// first, renamed once checked, so a backup under its name is whole.
pub async fn write(source: Source<'_>, dir: &Path, name: &str) -> Result<(PathBuf, Info), FileError> {
    write_staged(source, dir, name, || {}).await
}

/// [`write`], calling `checking` once the database is copied.
///
/// The partial file is this run's alone (`name.<run>.partial`), so a
/// `bosh backup` beside the server never touches the server's, and it's
/// made private before anything is copied into it. Beside it, this run
/// holds a lock on `….partial.lock` while it works: a partial whose lock
/// no one holds was left by a run that stopped, and the next backup
/// removes it. It's removed when the backup fails or is dropped part-way;
/// the final name is taken without replacing a backup already there.
pub async fn write_staged(
    source: Source<'_>,
    dir: &Path,
    name: &str,
    checking: impl FnOnce() + Send,
) -> Result<(PathBuf, Info), FileError> {
    let partial = dir.join(format!("{name}.{}{}", source.run.simple(), names::PARTIAL));
    let failed = |err| FileError::Write(partial.clone(), err);
    let lock = lock_path(&partial);
    let lock_failed = |err| FileError::Write(lock.clone(), err);
    let held = crate::fs::lock_file(&lock).map_err(lock_failed)?;
    // Locked before the guard is made: a lock someone else holds is theirs,
    // and so is their partial.
    match held.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(lock_failed(io::Error::new(io::ErrorKind::WouldBlock, "another run holds this backup's lock")));
        }
        // A share without locks: the backup goes on, and a partial it
        // leaves in a crash stays (nothing can tell it from a live one).
        Err(std::fs::TryLockError::Error(err)) => {
            tracing::warn!("the backups folder can't lock files ({err}): going on without");
        }
    }
    let mut guard = PartialGuard { partial: Some(partial.clone()), lock: lock.clone(), held: Some(held) };
    // Empty and private: `VACUUM INTO` takes an empty file, and the copy
    // is never readable by others, even in a shared folder (on Windows too).
    crate::fs::backup_file(&partial).map_err(failed)?;
    let info = write_partial(&source, &partial, checking).await?;
    let (from, dir, name) = (partial.clone(), dir.to_owned(), name.to_owned());
    let to = tokio::task::spawn_blocking(move || -> Result<PathBuf, (&'static str, io::Error)> {
        let step = |what: &'static str| move |err: io::Error| (what, err);
        // Opened to write: Windows flushes only a handle that can write.
        std::fs::OpenOptions::new().write(true).open(&from).and_then(|f| f.sync_all()).map_err(step("saving it"))?;
        make_private(&from).map_err(step("making it private"))?;
        let to = take_name(&from, &dir, &name).map_err(step("naming it"))?;
        // The backup is whole under its name: the folder not saved yet
        // only puts that at risk in a power cut.
        if let Err(err) = sync_dir(&to) {
            tracing::warn!("the backups folder couldn't be saved after a backup: {err}");
        }
        Ok(to)
    })
    .await
    .map_err(|err| failed(io::Error::other(err)))?
    .map_err(|(step, err)| FileError::Finishing(partial.clone(), step, err))?;
    guard.partial = None;
    Ok((to, info))
}

/// How old a lock with no partial beside it must be before it's removed.
const ORPHAN_LOCK_AGE: Duration = Duration::from_secs(60 * 60);

/// Whether a run holds the lock at `lock`, or might: only a lock that's
/// missing, or that this process can take, isn't held.
fn held(lock: &Path) -> bool {
    match std::fs::File::open(lock) {
        Ok(file) => !matches!(file.try_lock(), Ok(())),
        Err(err) => err.kind() != io::ErrorKind::NotFound,
    }
}

/// The lock a run holds beside its partial file.
fn lock_path(partial: &Path) -> PathBuf {
    let mut lock = partial.as_os_str().to_owned();
    lock.push(".lock");
    PathBuf::from(lock)
}

/// Removes the partial file unless the backup got its name, and the lock
/// beside it.
struct PartialGuard {
    partial: Option<PathBuf>,
    lock: PathBuf,
    held: Option<std::fs::File>,
}

impl Drop for PartialGuard {
    fn drop(&mut self) {
        if let Some(partial) = self.partial.take() {
            let _ = std::fs::remove_file(partial);
        }
        // Closed, and so unlocked, first: the lock file is gone from the
        // folder as soon as it's removed.
        drop(self.held.take());
        let _ = std::fs::remove_file(&self.lock);
    }
}

/// Gives `from` the name `dir/name`, or `name-2`… when that's taken, never
/// replacing a file already there: by a hard link, which fails rather than
/// replace and is atomic; where the file system has none, the name is
/// claimed with an empty file made only if there's none, then the backup is
/// renamed over its own claim.
fn take_name(from: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    for _ in 0..100 {
        let to = names::unique(dir, name);
        match std::fs::hard_link(from, &to) {
            Ok(()) => {
                // The backup has its name; the partial guard removes what
                // this leaves.
                if let Err(err) = std::fs::remove_file(from) {
                    tracing::warn!("a backup's partial file couldn't be removed: {err}");
                }
                return Ok(to);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {}
        }
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(claim) => {
                drop(claim);
                if let Err(err) = std::fs::rename(from, &to) {
                    let _ = std::fs::remove_file(&to);
                    return Err(err);
                }
                return Ok(to);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free name for the backup"))
}

/// Removes partial backups in `dir` left by a run that stopped part-way (a
/// crash, or a stop that couldn't wait): those whose lock no one holds. A
/// `bosh backup` running beside the server holds its own.
pub fn remove_stale_partials(dir: &Path, now: std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("bosh-") || !entry.path().is_file() {
            continue;
        }
        // A lock with no partial beside it, which a crash left: once it's
        // an hour old, since a run makes its lock just before its partial.
        if let Some(partial) = name.strip_suffix(".lock").filter(|p| p.ends_with(names::PARTIAL)) {
            let old = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age >= ORPHAN_LOCK_AGE);
            if old && !dir.join(partial).exists() && !held(&entry.path()) {
                let _ = std::fs::remove_file(entry.path());
            }
            continue;
        }
        if !name.ends_with(names::PARTIAL) {
            continue;
        }
        let partial = entry.path();
        let lock = lock_path(&partial);
        if held(&lock) {
            continue;
        }
        match std::fs::remove_file(&partial) {
            Ok(()) => tracing::info!(partial = %partial.display(), "a backup left unfinished was removed"),
            Err(err) => tracing::warn!("can't remove the unfinished backup {}: {err}", partial.display()),
        }
        let _ = std::fs::remove_file(&lock);
    }
}

async fn write_partial(source: &Source<'_>, partial: &Path, checking: impl FnOnce()) -> Result<Info, FileError> {
    source.db.snapshot_to(partial).await?;
    checking();
    let mut conn = open_write(partial, SqliteJournalMode::Memory).await?;
    let info = fill(&mut conn, source, partial).await;
    let checked = match info {
        Ok(info) => check_conn(&mut conn, partial, true).await.map(|_| info),
        Err(err) => Err(err),
    };
    // Closed before the rename: Windows can't rename a file still open.
    conn.close().await.map_err(sql(partial))?;
    checked
}

/// Adds what the backup is to the copy, and takes out what it mustn't hold.
async fn fill(conn: &mut SqliteConnection, source: &Source<'_>, path: &Path) -> Result<Info, FileError> {
    let fail = sql(path);
    // What's taken out is overwritten in the file, not only unlinked.
    sqlx::query("PRAGMA secure_delete = ON").execute(&mut *conn).await.map_err(&fail)?;
    let mut tx = conn.begin().await.map_err(&fail)?;
    for (table, delete) in SIGNED_IN.into_iter().chain(DERIVED) {
        if has_table(&mut tx, table).await.map_err(&fail)? {
            sqlx::query(delete).execute(&mut *tx).await.map_err(&fail)?;
        }
    }
    let mut keys = false;
    if has_table(&mut tx, "backup_keys").await.map_err(&fail)? {
        let fingerprint: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT fingerprint FROM backup_keys").fetch_optional(&mut *tx).await.map_err(&fail)?;
        let current = source.keys.map(KeyPair::fingerprint);
        keys = fingerprint.is_some() && fingerprint == current;
        if fingerprint.is_some() && !keys {
            // Sealed from keys the server no longer has: restoring them
            // would bring back the wrong ones.
            tracing::warn!(
                "the backup passphrase's bundle holds keys this server no longer has, so the backup leaves the keys \
                 out: set the passphrase again"
            );
            sqlx::query("DELETE FROM backup_keys").execute(&mut *tx).await.map_err(&fail)?;
        }
    }
    sqlx::query(
        "CREATE TABLE bosh_backup (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             format INTEGER NOT NULL,
             version TEXT NOT NULL,
             made INTEGER NOT NULL,
             kind TEXT NOT NULL,
             keys INTEGER NOT NULL,
             uploads INTEGER NOT NULL,
             uploads_left_out INTEGER NOT NULL
         )",
    )
    .execute(&mut *tx)
    .await
    .map_err(&fail)?;
    sqlx::query(
        "CREATE TABLE bosh_backup_files (path TEXT PRIMARY KEY NOT NULL, sha256 TEXT NOT NULL, data BLOB NOT NULL)",
    )
    .execute(&mut *tx)
    .await
    .map_err(&fail)?;
    let (mut uploads, mut left_out, mut total) = (0_u64, 0_u64, 0_u64);
    for upload in source.uploads {
        let Some(relative) = safe_relative(&upload.path) else { continue };
        let file = source.data.join(&relative);
        let bytes = match tokio::fs::read(&file).await {
            Ok(bytes) => bytes,
            // Gone since it was listed, or never fetched: nothing to keep.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(FileError::ReadUpload(file, err)),
        };
        let hash = hex(&Sha256::digest(&bytes));
        // A blob whose bytes aren't its name is damaged: it isn't kept.
        if upload.path.starts_with("blobs/") && !upload.path.ends_with(&hash) {
            continue;
        }
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if total.saturating_add(size) > UPLOADS_AT_MOST {
            left_out += 1;
            continue;
        }
        total += size;
        uploads += 1;
        sqlx::query("INSERT OR IGNORE INTO bosh_backup_files (path, sha256, data) VALUES (?1, ?2, ?3)")
            .bind(&upload.path)
            .bind(&hash)
            .bind(bytes)
            .execute(&mut *tx)
            .await
            .map_err(&fail)?;
    }
    if left_out > 0 {
        tracing::warn!(left_out, "the uploads are over 2 GB in all, so the backup leaves some out");
    }
    let version = env!("CARGO_PKG_VERSION");
    sqlx::query(
        "INSERT INTO bosh_backup (id, format, version, made, kind, keys, uploads, uploads_left_out)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(FORMAT)
    .bind(version)
    .bind(source.made)
    .bind(source.kind.as_str())
    .bind(keys)
    .bind(i64::try_from(uploads).unwrap_or(i64::MAX))
    .bind(i64::try_from(left_out).unwrap_or(i64::MAX))
    .execute(&mut *tx)
    .await
    .map_err(&fail)?;
    tx.commit().await.map_err(&fail)?;
    let mut info = read_info(conn, path).await?;
    info.keys = keys;
    Ok(info)
}

/// Checks a backup file: whole (a full `integrity_check`, or a quick one),
/// a format and a schema this version opens. Answers what it holds.
pub async fn check(path: &Path, thorough: bool) -> Result<Checked, FileError> {
    let mut conn = open_read(path).await?;
    let checked = check_conn(&mut conn, path, thorough).await;
    let _ = conn.close().await;
    checked
}

async fn check_conn(conn: &mut SqliteConnection, path: &Path, thorough: bool) -> Result<Checked, FileError> {
    let damaged = |err: sqlx::Error| FileError::Damaged(Damage::from_sql(&err));
    let pragma = if thorough { "PRAGMA integrity_check" } else { "PRAGMA quick_check" };
    let check: Vec<String> = sqlx::query_scalar(pragma).fetch_all(&mut *conn).await.map_err(damaged)?;
    if check != ["ok"] {
        return Err(FileError::Damaged(Damage::Inconsistent(check.into_iter().take(5).collect::<Vec<_>>().join("; "))));
    }
    if !has_table(conn, "_sqlx_migrations").await.map_err(damaged)? {
        return Err(FileError::Damaged(Damage::NotBosh));
    }
    let backup = has_table(conn, "bosh_backup").await.map_err(damaged)?;
    let (format, version): (i64, Option<String>) = if backup {
        let row = sqlx::query("SELECT format, version FROM bosh_backup WHERE id = 1")
            .fetch_optional(&mut *conn)
            .await
            .map_err(damaged)?
            .ok_or_else(|| FileError::Damaged(Damage::Undescribed))?;
        (row.try_get(0).map_err(damaged)?, row.try_get(1).map_err(damaged)?)
    } else {
        (FORMAT, None)
    };
    if format > FORMAT {
        return Err(FileError::Newer { version });
    }
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
        .fetch_all(&mut *conn)
        .await
        .map_err(damaged)?;
    let known = db::known_migrations();
    if applied.iter().any(|version| !known.contains(version)) {
        return Err(FileError::Newer { version });
    }
    let opens = if known.iter().all(|k| applied.contains(k)) { Opens::Current } else { Opens::Older };
    let mut info = read_info(conn, path).await?;
    let bundle = if info.keys { read_bundle(conn).await.map_err(damaged)? } else { None };
    info.keys = bundle.is_some();
    Ok(Checked { info, opens, bundle })
}

/// What a backup says of itself, without checking it: for the list,
/// which mustn't read every page of every backup. A newer format is
/// refused; anything else is left to [`check`] before a restore.
pub async fn read(path: &Path) -> Result<Info, FileError> {
    let mut conn = open_read(path).await?;
    let result = async {
        let damaged = |err: sqlx::Error| FileError::Damaged(Damage::from_sql(&err));
        if !has_table(&mut conn, "_sqlx_migrations").await.map_err(damaged)? {
            return Err(FileError::Damaged(Damage::NotBosh));
        }
        if has_table(&mut conn, "bosh_backup").await.map_err(damaged)? {
            let row = sqlx::query("SELECT format, version FROM bosh_backup WHERE id = 1")
                .fetch_optional(&mut conn)
                .await
                .map_err(damaged)?
                .ok_or_else(|| FileError::Damaged(Damage::Undescribed))?;
            let format: i64 = row.try_get(0).map_err(damaged)?;
            if format > FORMAT {
                return Err(FileError::Newer { version: row.try_get(1).map_err(damaged)? });
            }
        }
        read_info(&mut conn, path).await
    }
    .await;
    let _ = conn.close().await;
    result
}

/// What a backup says of itself, and what it holds.
async fn read_info(conn: &mut SqliteConnection, path: &Path) -> Result<Info, FileError> {
    let damaged = |err: sqlx::Error| FileError::Damaged(Damage::from_sql(&err));
    let mut info = Info {
        version: None,
        made: 0,
        kind: None,
        keys: false,
        uploads: 0,
        uploads_left_out: 0,
        server_name: None,
        accounts: 0,
        libraries: 0,
    };
    if has_table(conn, "bosh_backup").await.map_err(damaged)? {
        let row =
            sqlx::query("SELECT version, made, kind, keys, uploads, uploads_left_out FROM bosh_backup WHERE id = 1")
                .fetch_optional(&mut *conn)
                .await
                .map_err(damaged)?
                .ok_or_else(|| FileError::Damaged(Damage::Undescribed))?;
        info.version = Some(row.try_get(0).map_err(damaged)?);
        info.made = row.try_get(1).map_err(damaged)?;
        info.kind = Kind::parse(row.try_get::<&str, _>(2).map_err(damaged)?);
        info.keys = row.try_get(3).map_err(damaged)?;
        info.uploads = u64::try_from(row.try_get::<i64, _>(4).map_err(damaged)?).unwrap_or(0);
        info.uploads_left_out = u64::try_from(row.try_get::<i64, _>(5).map_err(damaged)?).unwrap_or(0);
    } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        info.made = names::made_from_name(name).unwrap_or_else(|| {
            tracing::warn!(name, "a backup's name doesn't say a time that is one: it's left undated");
            0
        });
        if names::is_before_upgrade(name) {
            info.kind = Some(Kind::BeforeUpgrade);
        }
    }
    if has_table(conn, "server_name").await.map_err(damaged)? {
        info.server_name = sqlx::query_scalar("SELECT name FROM server_name WHERE id = 1")
            .fetch_optional(&mut *conn)
            .await
            .map_err(damaged)?
            .flatten();
    }
    for (table, query, count) in [
        ("accounts", "SELECT COUNT(*) FROM accounts", &mut info.accounts),
        ("libraries", "SELECT COUNT(*) FROM libraries", &mut info.libraries),
    ] {
        if has_table(conn, table).await.map_err(damaged)? {
            *count = sqlx::query_scalar(query).fetch_one(&mut *conn).await.map_err(damaged)?;
        }
    }
    Ok(info)
}

async fn read_bundle(conn: &mut SqliteConnection) -> Result<Option<Bundle>, sqlx::Error> {
    if !has_table(conn, "backup_keys").await? {
        return Ok(None);
    }
    let row =
        sqlx::query("SELECT salt, memory_kib, passes, lanes, nonce, sealed, fingerprint FROM backup_keys WHERE id = 1")
            .fetch_optional(&mut *conn)
            .await?;
    let Some(row) = row else { return Ok(None) };
    let number = |i: usize| -> Result<u32, sqlx::Error> {
        u32::try_from(row.try_get::<i64, _>(i)?).map_err(|err| sqlx::Error::Decode(Box::new(err)))
    };
    Ok(Some(Bundle {
        salt: row.try_get(0)?,
        memory_kib: number(1)?,
        passes: number(2)?,
        lanes: number(3)?,
        nonce: row.try_get(4)?,
        sealed: row.try_get(5)?,
        fingerprint: row.try_get(6)?,
    }))
}

/// What a backup's database holds once it's in place: the backup's own
/// tables taken out, and the sessions and tokens with them (a backup made
/// before this version may hold them); and, noted in it, that it was
/// restored from this backup (`restored_backups`).
pub(crate) async fn strip(path: &Path) -> Result<(), FileError> {
    let mut conn = open_write(path, SqliteJournalMode::Delete).await?;
    let fail = sql(path);
    let result: Result<(), sqlx::Error> = async {
        sqlx::query("PRAGMA secure_delete = ON").execute(&mut conn).await?;
        let mut tx = conn.begin().await?;
        for (table, delete) in SIGNED_IN {
            if has_table(&mut tx, table).await? {
                sqlx::query(delete).execute(&mut *tx).await?;
            }
        }
        if has_table(&mut tx, "bosh_backup").await? {
            sqlx::query(RESTORED_BACKUPS).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO restored_backups (made, kind) SELECT made, kind FROM bosh_backup WHERE id = 1")
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DROP TABLE IF EXISTS bosh_backup_files").execute(&mut *tx).await?;
        sqlx::query("DROP TABLE IF EXISTS bosh_backup").execute(&mut *tx).await?;
        tx.commit().await?;
        // The uploads' space goes back.
        sqlx::query("VACUUM").execute(&mut conn).await?;
        Ok(())
    }
    .await;
    let closed = conn.close().await;
    result.map_err(&fail)?;
    closed.map_err(&fail)
}

/// An ended session as it's carried: its token's hash, why, and when it
/// began and was last used.
type EndedRow = (Vec<u8>, String, i64, i64);

/// Carries the sessions of the server's database at `running` into the
/// restored one at `path` as ended by the restore, so their sign-in pages
/// can say the server was restored (accounts.md#sessions): only their
/// tokens' hashes, and when each began and was last used, for the server
/// to forget them once they'd have ended anyway. Those an earlier restore
/// ended go too, as they were. Answers how many went. A server with no
/// database yet has none.
pub(crate) async fn carry_ended_sessions(running: &Path, path: &Path) -> Result<u64, FileError> {
    if !running.exists() {
        return Ok(0);
    }
    // Not `immutable`: the running server's latest writes may be in its
    // write-ahead log still.
    let mut from = SqliteConnectOptions::new()
        .filename(running)
        .read_only(true)
        .busy_timeout(BUSY_WAIT)
        .disable_statement_logging()
        .connect()
        .await
        .map_err(sql(running))?;
    let rows: Result<Vec<EndedRow>, sqlx::Error> = async {
        let mut rows = Vec::new();
        if has_table(&mut from, "ended_sessions").await? {
            rows = sqlx::query_as("SELECT token_hash, reason, created, last_used FROM ended_sessions")
                .fetch_all(&mut from)
                .await?;
        }
        if has_table(&mut from, "sessions").await? {
            let sessions: Vec<EndedRow> =
                sqlx::query_as("SELECT token_hash, 'server_restored', created, last_used FROM sessions")
                    .fetch_all(&mut from)
                    .await?;
            rows.extend(sessions);
        }
        Ok(rows)
    }
    .await;
    let _ = from.close().await;
    let rows = rows.map_err(sql(running))?;
    if rows.is_empty() {
        return Ok(0);
    }
    let mut conn = open_write(path, SqliteJournalMode::Delete).await?;
    let result: Result<(), sqlx::Error> = async {
        let mut tx = conn.begin().await?;
        sqlx::query(ENDED_SESSIONS).execute(&mut *tx).await?;
        for (hash, reason, created, last_used) in &rows {
            sqlx::query(
                "INSERT OR REPLACE INTO ended_sessions (token_hash, reason, created, last_used)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(hash)
            .bind(reason)
            .bind(created)
            .bind(last_used)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
    .await;
    let closed = conn.close().await;
    result.map_err(sql(path))?;
    closed.map_err(sql(path))?;
    Ok(u64::try_from(rows.len()).unwrap_or(u64::MAX))
}

/// Whether the database at `path` is a backup put in place (by hand, or by
/// a restore): it still has the backup's own table.
pub(crate) async fn is_backup(path: &Path) -> Result<bool, FileError> {
    let mut conn = open_read(path).await?;
    let found = has_table(&mut conn, "bosh_backup").await.map_err(sql(path));
    let _ = conn.close().await;
    found
}

/// Puts a backup's uploads in the data folder: each blob checked against
/// its name, each path checked to stay inside its folder. Answers how many
/// were written.
pub(crate) async fn extract(path: &Path, data: &Path) -> Result<u64, FileError> {
    let mut conn = open_read(path).await?;
    let result = extract_conn(&mut conn, path, data).await;
    let _ = conn.close().await;
    result
}

async fn extract_conn(conn: &mut SqliteConnection, path: &Path, data: &Path) -> Result<u64, FileError> {
    if !has_table(conn, "bosh_backup_files").await.map_err(sql(path))? {
        return Ok(0);
    }
    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM bosh_backup_files ORDER BY path")
        .fetch_all(&mut *conn)
        .await
        .map_err(sql(path))?;
    let mut written = 0;
    for relative in paths {
        let Some(safe) = safe_relative(&relative) else {
            tracing::warn!("a backup's upload with a path that isn't one ({relative:?}) is left out");
            continue;
        };
        let row = sqlx::query("SELECT sha256, data FROM bosh_backup_files WHERE path = ?1")
            .bind(&relative)
            .fetch_one(&mut *conn)
            .await
            .map_err(sql(path))?;
        let bytes: Vec<u8> = row.try_get(1).map_err(sql(path))?;
        let hash = hex(&Sha256::digest(&bytes));
        let said: String = row.try_get(0).map_err(sql(path))?;
        if hash != said || (relative.starts_with("blobs/") && !relative.ends_with(&hash)) {
            tracing::warn!("a backup's upload ({relative}) isn't whole, and is left out");
            continue;
        }
        let to = data.join(&safe);
        tokio::task::spawn_blocking(move || write_whole(&to, &bytes))
            .await
            .map_err(io::Error::other)
            .and_then(|r| r)
            .map_err(|err| FileError::Write(data.join(&safe), err))?;
        written += 1;
    }
    Ok(written)
}

/// `path`, relative to the data folder, when it's one a backup may hold:
/// `blobs/ab/<sha256>` (the hash beginning with `ab`), or
/// `subtitles/<file id>/<name>` with a plain name. Nothing else, so a
/// backup can't write outside those folders.
pub fn safe_relative(path: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["blobs", folder, hash] if is_hash(hash) && hash.get(..2) == Some(*folder) => {
            Some(Path::new("blobs").join(folder).join(hash))
        }
        ["subtitles", file, name] if is_uuid(file) && is_plain_name(name) => {
            Some(Path::new("subtitles").join(file).join(name))
        }
        _ => None,
    }
}

fn is_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
}

/// A file name of letters, digits, `.`, `_` and `-`, not starting with a
/// dot, 1 to 128 characters.
fn is_plain_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Written to a new file beside it, then renamed, so it's never half there.
fn write_whole(to: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let folder = to.parent().ok_or_else(|| io::Error::other("a path with no folder"))?;
    crate::fs::create_private_dir(folder)?;
    let mut partial = to.as_os_str().to_owned();
    partial.push(names::PARTIAL);
    let partial = PathBuf::from(partial);
    let mut file = crate::fs::private_file(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_taken_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bosh-a.backup"), "there first").unwrap();
        let partial = dir.path().join("bosh-a.backup.1.partial");
        std::fs::write(&partial, "new").unwrap();
        let to = take_name(&partial, dir.path(), "bosh-a.backup").unwrap();
        assert_eq!(to, dir.path().join("bosh-a-2.backup"), "never over the one there");
        assert_eq!(std::fs::read_to_string(dir.path().join("bosh-a.backup")).unwrap(), "there first");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "new");
        assert!(!partial.exists());
    }

    #[test]
    fn only_uploads_paths_are_written() {
        let hash = "ab".to_owned() + &"0".repeat(62);
        assert_eq!(safe_relative(&format!("blobs/ab/{hash}")), Some(Path::new("blobs").join("ab").join(&hash)));
        let id = "0193b2d4-7c1e-7a51-9f0e-3c2a1b4d5e6f";
        assert!(safe_relative(&format!("subtitles/{id}/film.en.srt")).is_some());
        for bad in [
            format!("blobs/cd/{hash}"),
            format!("blobs/ab/../{hash}"),
            format!("blobs/ab/{hash}/x"),
            format!("/blobs/ab/{hash}"),
            format!("subtitles/{id}/../../bosh.db"),
            format!("subtitles/{id}/.hidden"),
            format!("subtitles/{id}/a\\b"),
            "subtitles/not-an-id/film.srt".into(),
            "identity.key".into(),
            "../identity.key".into(),
            "blobs/../../etc/passwd".into(),
        ] {
            assert_eq!(safe_relative(&bad), None, "{bad}");
        }
    }

    /// The table as SQLite keeps it in `path`'s schema: its comments out,
    /// its spacing one space.
    async fn schema_of(path: &Path, table: &str) -> String {
        let mut conn = SqliteConnectOptions::new().filename(path).read_only(true).connect().await.unwrap();
        let sql: String = sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(table)
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let uncommented: Vec<&str> = sql.lines().map(|line| line.split("--").next().unwrap_or_default()).collect();
        let spaced = uncommented.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        spaced.replace("( ", "(").replace(" )", ")")
    }

    #[tokio::test]
    async fn the_ended_sessions_table_is_made_as_its_migration_makes_it() {
        let dir = tempfile::tempdir().unwrap();
        let migrated = dir.path().join("migrated.db");
        let db = Db::open(&migrated).await.unwrap();
        db.migrate().await.unwrap();
        db.close().await;
        let carried = dir.path().join("carried.db");
        let mut conn = SqliteConnectOptions::new().filename(&carried).create_if_missing(true).connect().await.unwrap();
        sqlx::query(ENDED_SESSIONS).execute(&mut conn).await.unwrap();
        conn.close().await.unwrap();
        assert_eq!(
            schema_of(&carried, "ended_sessions").await,
            schema_of(&migrated, "ended_sessions").await,
            "`ENDED_SESSIONS` and the migration that makes `ended_sessions` differ: change both"
        );
    }

    #[tokio::test]
    async fn the_restored_backups_table_is_made_as_its_migration_makes_it() {
        let dir = tempfile::tempdir().unwrap();
        let migrated = dir.path().join("migrated.db");
        let db = Db::open(&migrated).await.unwrap();
        db.migrate().await.unwrap();
        db.close().await;
        let noted = dir.path().join("noted.db");
        let mut conn = SqliteConnectOptions::new().filename(&noted).create_if_missing(true).connect().await.unwrap();
        sqlx::query(RESTORED_BACKUPS).execute(&mut conn).await.unwrap();
        conn.close().await.unwrap();
        assert_eq!(
            schema_of(&noted, "restored_backups").await,
            schema_of(&migrated, "restored_backups").await,
            "`RESTORED_BACKUPS` and the migration that makes `restored_backups` differ: change both"
        );
    }
}
