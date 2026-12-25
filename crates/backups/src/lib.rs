// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/backup.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its backups folder, listing newest first, and
// keeping only the newest, with the daily and weekly rotation, the keys'
// bundle, the uploads and restoring added.
//! Backups and restoring ([ops.md](../../../specs/ops.md#backups)).
//!
//! - **Making one**: daily at the time set (and at start when the last good
//!   one is older than the last time it was due), when asked, before an
//!   upgrade that changes the schema, and before a restore. One file at a
//!   time ([`file`]); the newest daily ones are kept, then one a week. An
//!   asked-for one never replaces or removes the day's scheduled one.
//! - **The passphrase** seals the server's keys into the database
//!   ([`keys`]), so every backup carries them with its copy.
//! - **Restoring** ([`restore`]) puts a checked backup in place for the
//!   next start, which takes it up before anything else.

// No `unsafe` but Windows' security calls, for owner-only backups (Cargo.toml).
#![cfg_attr(not(windows), forbid(unsafe_code))]

pub mod file;
pub mod fs;
pub mod jobs;
pub mod keys;
pub mod names;
pub mod restore;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use context::{Context, Zone};
use db::{Db, DbError};
use tokio::sync::broadcast;
use uuid::Uuid;

pub use file::{Checked, Damage, FileError, Info, Opens, Upload};
pub use keys::{KeyPair, Passphrase, WrongPassphrase};

/// The data folder's own backups folder.
pub const FOLDER: &str = "backups";
/// Runs and failures kept in the database.
const RUNS_KEPT: i64 = 50;
const DAY_MS: i64 = 86_400_000;
/// How long a backup made before moving in, or a catch-up, is kept.
pub const MOVING_IN_KEPT_MS: i64 = 30 * DAY_MS;

/// Why a backup was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The day's, on the schedule.
    Daily,
    /// Asked for: Back up now, or `bosh backup`.
    Manual,
    /// Before an upgrade changed the schema.
    BeforeUpgrade,
    /// Before a restore replaced everything.
    BeforeRestore,
    /// Before moving in from Plex wrote anything (moving-in.md): kept a
    /// month, so the move can be undone.
    BeforeMovingIn,
    /// Before a catch-up with Plex (moving in again): kept a month, so it
    /// can be undone on its own.
    BeforeCatchingUp,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Manual => "manual",
            Self::BeforeUpgrade => "before_upgrade",
            Self::BeforeRestore => "before_restore",
            Self::BeforeMovingIn => "before_moving_in",
            Self::BeforeCatchingUp => "before_catching_up",
        }
    }

    pub fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "daily" => Self::Daily,
            "manual" => Self::Manual,
            "before_upgrade" => Self::BeforeUpgrade,
            "before_restore" => Self::BeforeRestore,
            "before_moving_in" => Self::BeforeMovingIn,
            "before_catching_up" => Self::BeforeCatchingUp,
            _ => return None,
        })
    }
}

/// Why a backup is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptAs {
    /// Among the newest, one a day.
    Daily,
    /// One a week, after the daily ones.
    Weekly,
    /// The last upgrade's, until the next.
    UntilNextUpgrade,
    /// The state before the last restore, until the next: a restore of the
    /// wrong backup can be undone.
    UntilNextRestore,
    /// The newest, asked for (Back up now, or `bosh backup`): kept until the
    /// next backup's rotation, then rotated as the others are. It never
    /// takes the place of the day's scheduled backup.
    UntilNextBackup,
    /// Made before moving in from Plex, or before a catch-up: kept a month
    /// from when it was made (moving-in.md#progress-and-the-report).
    AMonth,
    /// Not one Bosh rotates (a file it can't read): left alone.
    LeftAlone,
}

/// Where a backup is in being made, for its progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Copying the database.
    Copying,
    /// Adding the uploads, and checking the whole.
    Checking,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copying => "copying",
            Self::Checking => "checking",
        }
    }
}

/// Where a restore is, for its progress, in the order it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreStage {
    /// Checking the backup whole.
    Checking,
    /// Opening its keys with the passphrase (seconds: Argon2id).
    Unlocking,
    /// Copying it, with its uploads, beside the data folder's.
    Copying,
    /// Backing up the server as it is first (with a backup's own stages).
    BackingUp,
    /// Ready: the server restarts on it.
    Ready,
    /// Stopped part-way, with nothing changed; the restore's answer says why.
    Failed,
}

impl RestoreStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Unlocking => "unlocking",
            Self::Copying => "copying",
            Self::BackingUp => "backing_up",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }
}

/// Where a restore is, and what it does with the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restoring {
    pub stage: RestoreStage,
    /// Whether it puts the backup's keys in place (`true`) or the server
    /// keeps its own (`false`): known from `Unlocking` or `Copying` on,
    /// `None` before (and with `Failed`).
    pub keys: Option<bool>,
}

/// What happened, for the event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Stage(Stage),
    /// A restore reached a stage.
    Restore(Restoring),
    Made {
        file: String,
    },
    Failed {
        /// Why, in English, for logs and tools.
        error: String,
        /// Why, as a code the client words.
        reason: Reason,
    },
    /// Settings or the passphrase changed.
    Settings,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("another backup or restore is running")]
    Busy,
    #[error(transparent)]
    Invalid(#[from] Invalid),
    #[error("the backups folder {0} isn't there: mount it, or choose another")]
    NoFolder(PathBuf),
    #[error("can't use the backups folder {0}: {1}")]
    Folder(PathBuf, #[source] io::Error),
    #[error("the server's environment sets the backups folder")]
    FolderConfigured,
    #[error("the server's keys can't be read, so a passphrase can't seal them")]
    NoKeys,
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("the uploads to back up can't be listed: {0}")]
    Uploads(#[source] UploadsError),
}

impl BackupError {
    /// Why it failed, as a code the client words in its language, with
    /// what goes in the words: the `folder` or `path`, and `said`, what the
    /// system or the database said, as it said it.
    pub fn reason(&self) -> Reason {
        let reason = |code: &str| Reason::new(code);
        match self {
            Self::Busy => reason("busy"),
            Self::NoFolder(folder) => reason("no_folder").with("folder", folder.display()),
            Self::Folder(folder, err) => reason("folder_unusable").with("folder", folder.display()).with("said", err),
            Self::NoKeys => reason("no_keys"),
            Self::Uploads(err) => reason("uploads").with("said", innermost(err.as_ref())),
            // Copying the database into the backups folder failed on the
            // folder's side (a full disk, a folder it can't write to, a
            // name SQLite can't take): the folder's trouble, not the
            // database's.
            Self::Db(DbError::Copy(path, err)) | Self::File(FileError::Db(DbError::Copy(path, err)))
                if writing_failed(err) =>
            {
                reason("cant_write").with("path", path.display()).with("said", err)
            }
            Self::Db(err) | Self::File(FileError::Db(err)) => reason("database").with("said", innermost(err)),
            // The backup just written failed its check: why, as a
            // damaged backup's `problem` code, with what SQLite said.
            Self::File(FileError::Damaged(damage)) => {
                let checked = reason("check_failed").with("problem", damage.code());
                match damage.said() {
                    Some(said) => checked.with("said", said),
                    None => checked,
                }
            }
            // Another run holds this backup's lock.
            Self::File(FileError::Write(_, err)) if err.kind() == io::ErrorKind::WouldBlock => reason("busy"),
            Self::File(FileError::Write(path, err) | FileError::Finishing(path, _, err)) => {
                reason("cant_write").with("path", path.display()).with("said", err)
            }
            Self::File(FileError::ReadUpload(path, err)) => {
                reason("upload_unreadable").with("path", path.display()).with("said", err)
            }
            Self::File(FileError::Sql(path, err)) => {
                reason("cant_write").with("path", path.display()).with("said", innermost(err))
            }
            // Not met making a backup: said as it is.
            Self::Invalid(_) | Self::FolderConfigured | Self::File(FileError::Newer { .. }) => {
                reason("other").with("said", self)
            }
        }
    }
}

/// Whether SQLite failed writing a copy rather than reading the database:
/// the disk full, a file it can't open, make or write, or a name it can't
/// take. A busy, locked or damaged database is the database's.
fn writing_failed(err: &sqlx::Error) -> bool {
    // SQLite's primary result codes: PERM, READONLY, FULL, CANTOPEN.
    const WRITING: [i64; 4] = [3, 8, 13, 14];
    match err {
        sqlx::Error::Io(_) | sqlx::Error::Configuration(_) => true,
        sqlx::Error::Database(db) => {
            db.code().and_then(|code| code.parse::<i64>().ok()).is_some_and(|code| WRITING.contains(&(code & 0xff)))
        }
        _ => false,
    }
}

use file::innermost;

/// Why a backup failed, as the client words it: a stable code (`no_folder`,
/// `folder_unusable`, `cant_write`, `upload_unreadable`, `check_failed`,
/// `database`, `uploads`, `no_keys`, `busy`, `other`), and what goes in its
/// words by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reason {
    pub code: String,
    pub values: BTreeMap<String, String>,
}

impl Reason {
    pub(crate) fn new(code: &str) -> Self {
        Self { code: code.to_owned(), values: BTreeMap::new() }
    }

    pub(crate) fn with(mut self, name: &str, value: impl std::fmt::Display) -> Self {
        self.values.insert(name.to_owned(), value.to_string());
        self
    }
}

/// Why a change to backups can't be made; the API words it for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    #[error("a time is minutes after midnight, 0 to 1439")]
    DailyAt,
    #[error("keep 1 to {} daily backups", KEEP_DAILY_AT_MOST)]
    KeepDaily,
    #[error("keep 0 to {} weekly backups", KEEP_WEEKLY_AT_MOST)]
    KeepWeekly,
    #[error("the folder isn't a full path on the server")]
    FolderNotFull,
    #[error("a passphrase needs at least {} characters", keys::PASSPHRASE_AT_LEAST)]
    PassphraseTooShort,
    #[error("a passphrase is {} bytes at most", keys::PASSPHRASE_AT_MOST)]
    PassphraseTooLong,
    #[error("the passphrase couldn't seal the keys")]
    CantSeal,
}

impl From<sqlx::Error> for BackupError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Lists the uploads to put in a backup: each part that keeps people's
/// uploads says which are its.
pub type UploadsFn = Arc<dyn Fn() -> BoxFuture<'static, Result<Vec<Upload>, UploadsError>> + Send + Sync>;
/// Why the uploads couldn't be listed: what the part that keeps them said.
pub type UploadsError = Box<dyn std::error::Error + Send + Sync>;

/// The settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Minutes after midnight, in the server's time zone, the daily
    /// backup runs at.
    pub daily_at: u32,
    /// The folder backups go to; `None` for `backups/` in the data folder.
    pub folder: Option<PathBuf>,
    pub keep_daily: u32,
    pub keep_weekly: u32,
}

/// What changes; a field left `None` stays. `folder: Some(None)` goes back
/// to the data folder's.
#[derive(Debug, Clone, Default)]
pub struct SettingsChange {
    pub daily_at: Option<u32>,
    pub folder: Option<Option<PathBuf>>,
    pub keep_daily: Option<u32>,
    pub keep_weekly: Option<u32>,
}

pub const KEEP_DAILY_AT_MOST: u32 = 60;
pub const KEEP_WEEKLY_AT_MOST: u32 = 52;

/// The passphrase, as far as anyone may know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassphraseState {
    /// When it was set, in milliseconds since 1970.
    pub set_at: i64,
    /// Whether it seals the keys the server has now; when not (the keys
    /// were replaced since), backups leave them out until it's set again.
    pub current: bool,
}

/// One backup in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Its file name, which is its id.
    pub name: String,
    pub size: u64,
    /// What it says of itself; `Err` with why when it can't be read.
    pub info: Result<Info, Problem>,
    pub kept_as: KeptAs,
}

/// Why a backup in the folder can't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// In English, for logs and tools.
    pub error: String,
    /// As a code the client words: see [`FileError::problem`].
    pub reason: Reason,
}

impl From<&FileError> for Problem {
    fn from(err: &FileError) -> Self {
        Self { error: err.to_string(), reason: err.problem() }
    }
}

impl Listed {
    fn made(&self) -> i64 {
        match &self.info {
            Ok(info) => info.made,
            Err(_) => names::made_from_name(&self.name).unwrap_or(0),
        }
    }
}

/// A backup just made, for its rotation.
struct Made {
    folder: PathBuf,
    path: PathBuf,
    file: String,
    /// Its number among those made since start.
    number: u64,
}

/// A backup run: when, why, and how it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub at: i64,
    pub kind: Kind,
    pub ok: bool,
    pub file: Option<String>,
    /// Why it failed, in English, for logs and tools.
    pub error: Option<String>,
    /// Why it failed, as a code the client words; `None` for one that
    /// worked.
    pub reason: Option<Reason>,
}

/// Backups. Cheap to clone.
#[derive(Clone)]
pub struct Backups {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    db: Db,
    data: PathBuf,
    /// The folder the server's environment sets, over the one saved.
    configured_folder: Option<PathBuf>,
    keys: Option<KeyPair>,
    uploads: UploadsFn,
    /// Held while a backup is made, the passphrase changes or a restore is
    /// prepared: none runs with another.
    running: tokio::sync::Mutex<()>,
    stage: Mutex<Option<Stage>>,
    /// Where a restore is, while one is prepared, and once it's ready.
    restoring: Mutex<Option<Restoring>>,
    changes: broadcast::Sender<Change>,
    /// What each file said of itself, by its name, size and time.
    seen: Mutex<HashMap<String, Seen>>,
    /// Backups made since start: a rotation that finds another made since
    /// its own leaves the folder to that one's.
    made: AtomicU64,
    /// The newest backup made, which answers for an older one made
    /// meanwhile that its rotation took.
    newest: Mutex<Option<PathBuf>>,
}

/// A file's size and time when it was read, and what it said.
/// A backup's size and time when it was read, what it said, and whether
/// it was checked (a quick check, and a schema this version opens).
type Seen = (u64, Option<SystemTime>, Result<Info, Problem>, bool);

impl Backups {
    /// Backups of the database `db` in the data folder `data`, sealing
    /// `keys` (the server's, `None` if they can't be read) with the
    /// passphrase, and holding the uploads `uploads` lists. The folder the
    /// server's environment sets, `configured_folder`, is used in place of
    /// the one saved, and can't be changed.
    pub fn new(
        context: Context,
        db: Db,
        data: impl Into<PathBuf>,
        configured_folder: Option<PathBuf>,
        keys: Option<KeyPair>,
        uploads: UploadsFn,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                data: data.into(),
                configured_folder,
                keys,
                uploads,
                running: tokio::sync::Mutex::new(()),
                stage: Mutex::new(None),
                restoring: Mutex::new(None),
                changes: broadcast::channel(64).0,
                seen: Mutex::new(HashMap::new()),
                made: AtomicU64::new(0),
                newest: Mutex::new(None),
            }),
        }
    }

    /// Whether the server's environment sets the folder.
    pub fn folder_configured(&self) -> bool {
        self.inner.configured_folder.is_some()
    }

    /// No uploads: for what has none to list.
    pub fn no_uploads() -> UploadsFn {
        Arc::new(|| Box::pin(std::future::ready(Ok(Vec::new()))))
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
    }

    fn stage_lock(&self) -> MutexGuard<'_, Option<Stage>> {
        self.inner.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_stage(&self, stage: Option<Stage>) {
        *self.stage_lock() = stage;
        if let Some(stage) = stage {
            let _ = self.inner.changes.send(Change::Stage(stage));
        }
    }

    /// Where a backup is in being made, while one is.
    pub fn stage(&self) -> Option<Stage> {
        *self.stage_lock()
    }

    /// Where a restore is, and what it does with the keys: while one is
    /// prepared, and once it's ready, until the restart. `None` when none
    /// is, or the last stopped part-way.
    pub fn restoring(&self) -> Option<Restoring> {
        *self.inner.restoring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_restoring(&self, restoring: Restoring) {
        let kept = (restoring.stage != RestoreStage::Failed).then_some(restoring);
        *self.inner.restoring.lock().unwrap_or_else(PoisonError::into_inner) = kept;
        let _ = self.inner.changes.send(Change::Restore(restoring));
    }

    /// What happens, as it happens.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.inner.changes.subscribe()
    }

    pub fn data(&self) -> &Path {
        &self.inner.data
    }

    pub fn context(&self) -> &Context {
        &self.inner.context
    }

    pub(crate) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.running.lock().await
    }

    pub(crate) fn try_lock(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, BackupError> {
        self.inner.running.try_lock().map_err(|_| BackupError::Busy)
    }

    /// The settings in use.
    pub async fn settings(&self) -> Result<Settings, BackupError> {
        Ok(self.in_use(Self::saved_settings(self.inner.db.read()).await?))
    }

    /// `saved`, with the folder the environment sets.
    fn in_use(&self, mut saved: Settings) -> Settings {
        if let Some(folder) = &self.inner.configured_folder {
            saved.folder = Some(folder.clone());
        }
        saved
    }

    async fn saved_settings(from: impl sqlx::SqliteExecutor<'_>) -> Result<Settings, BackupError> {
        let row = sqlx::query!(
            r#"SELECT daily_at AS "daily_at!: i64", folder, keep_daily AS "keep_daily!: i64",
                      keep_weekly AS "keep_weekly!: i64"
               FROM backup_settings WHERE id = 1"#
        )
        .fetch_optional(from)
        .await?;
        let Some(row) = row else {
            return Ok(Settings { daily_at: 180, folder: None, keep_daily: 7, keep_weekly: 4 });
        };
        let number = |n: i64| u32::try_from(n).unwrap_or(0);
        Ok(Settings {
            daily_at: number(row.daily_at).min(1439),
            folder: row.folder.map(PathBuf::from),
            keep_daily: number(row.keep_daily).clamp(1, KEEP_DAILY_AT_MOST),
            keep_weekly: number(row.keep_weekly).min(KEEP_WEEKLY_AT_MOST),
        })
    }

    /// The folder backups go to now.
    pub async fn folder(&self) -> Result<PathBuf, BackupError> {
        Ok(self.settings().await?.folder.unwrap_or_else(|| self.inner.data.join(FOLDER)))
    }

    /// Why backups can't go to the folder the environment sets: it isn't
    /// there, or takes no files. One saved was checked as it was, and the
    /// data folder's own is made as it's needed. `None` while a backup or a
    /// restore runs, which say for themselves and are asked after again and
    /// again.
    pub async fn folder_problem(&self) -> Option<BackupError> {
        let folder = self.inner.configured_folder.as_deref()?;
        if self.stage().is_some() || self.restoring().is_some() {
            return None;
        }
        // A link to nowhere is there: nothing can be made in its place.
        let found = tokio::fs::symlink_metadata(folder).await;
        if folder == self.inner.data.join(FOLDER) && found.is_err_and(|err| err.kind() == io::ErrorKind::NotFound) {
            return None;
        }
        check_folder(folder, self.inner.context.new_id()).await.err()
    }

    /// Changes the settings, all of them or none. A folder must be a full
    /// path to a folder that's there and takes files; backups already made
    /// stay where they are. One the environment sets can't be changed.
    pub async fn change_settings(&self, change: SettingsChange) -> Result<Settings, BackupError> {
        if change.folder.is_some() && self.folder_configured() {
            return Err(BackupError::FolderConfigured);
        }
        if change.daily_at.is_some_and(|m| m >= 24 * 60) {
            return Err(BackupError::Invalid(Invalid::DailyAt));
        }
        if change.keep_daily.is_some_and(|n| n == 0 || n > KEEP_DAILY_AT_MOST) {
            return Err(BackupError::Invalid(Invalid::KeepDaily));
        }
        if change.keep_weekly.is_some_and(|n| n > KEEP_WEEKLY_AT_MOST) {
            return Err(BackupError::Invalid(Invalid::KeepWeekly));
        }
        if let Some(Some(folder)) = &change.folder {
            check_folder(folder, self.inner.context.new_id()).await?;
        }
        // Read holding the writer, so what another administrator saves
        // meanwhile isn't undone.
        let mut tx = self.inner.db.write().await?;
        let mut settings = Self::saved_settings(&mut *tx).await?;
        if let Some(daily_at) = change.daily_at {
            settings.daily_at = daily_at;
        }
        if let Some(folder) = change.folder {
            settings.folder = folder;
        }
        if let Some(n) = change.keep_daily {
            settings.keep_daily = n;
        }
        if let Some(n) = change.keep_weekly {
            settings.keep_weekly = n;
        }
        let folder = settings.folder.as_ref().map(|f| f.to_string_lossy().into_owned());
        let (daily_at, keep_daily, keep_weekly) =
            (i64::from(settings.daily_at), i64::from(settings.keep_daily), i64::from(settings.keep_weekly));
        sqlx::query!(
            "UPDATE backup_settings SET daily_at = ?1, folder = ?2, keep_daily = ?3, keep_weekly = ?4 WHERE id = 1",
            daily_at,
            folder,
            keep_daily,
            keep_weekly
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let _ = self.inner.changes.send(Change::Settings);
        Ok(self.in_use(settings))
    }

    /// The passphrase's state; `None` while there's none.
    pub async fn passphrase(&self) -> Result<Option<PassphraseState>, BackupError> {
        let row = sqlx::query!("SELECT set_at, fingerprint FROM backup_keys WHERE id = 1")
            .fetch_optional(self.inner.db.read())
            .await?;
        Ok(row.map(|row| PassphraseState {
            set_at: row.set_at,
            current: self.inner.keys.as_ref().is_some_and(|keys| keys.fingerprint() == row.fingerprint),
        }))
    }

    /// Seals the server's keys with `passphrase` for the backups from now
    /// on, replacing what an earlier one sealed. Backups made before still
    /// open with the passphrase they were made with. Waits for a backup
    /// running, so a backup never holds half of a change.
    pub async fn set_passphrase(&self, passphrase: Passphrase) -> Result<PassphraseState, BackupError> {
        passphrase.check().map_err(BackupError::Invalid)?;
        let keys = self.inner.keys.clone().ok_or(BackupError::NoKeys)?;
        let _running = self.lock().await;
        let context = self.inner.context.clone();
        let bundle = tokio::task::spawn_blocking(move || keys::seal(&keys, &passphrase, context.random()))
            .await
            .ok()
            .flatten()
            .ok_or(BackupError::Invalid(Invalid::CantSeal))?;
        let now = self.now();
        let (memory, passes, lanes) = (i64::from(bundle.memory_kib), i64::from(bundle.passes), i64::from(bundle.lanes));
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT OR REPLACE INTO backup_keys (id, salt, memory_kib, passes, lanes, nonce, sealed, fingerprint, set_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            bundle.salt,
            memory,
            passes,
            lanes,
            bundle.nonce,
            bundle.sealed,
            bundle.fingerprint,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!("the backup passphrase was set: backups from now on hold the server's keys");
        let _ = self.inner.changes.send(Change::Settings);
        Ok(PassphraseState { set_at: now, current: true })
    }

    /// Makes a backup of `kind` now, waiting for one already running.
    /// Answers the file it made, or, where a newer one's rotation took it
    /// meanwhile, the newer one. The rotation that follows quick-checks the
    /// backups it keeps without the lock (slow after a start, on a big
    /// folder), so a restore isn't refused meanwhile; it takes the lock
    /// again only to remove the ones it doesn't keep.
    pub async fn back_up(&self, kind: Kind) -> Result<PathBuf, BackupError> {
        let running = self.lock().await;
        let made = self.make_locked(kind).await;
        drop(running);
        let made = made?;
        // The checks, unlocked; what's learned is kept for the removal's.
        let _ = self.read_folder(&made.folder, true).await;
        let running = self.lock().await;
        let newest = self.inner.made.load(Ordering::SeqCst) == made.number;
        if !newest {
            // A newer one was made meanwhile: its rotation and its
            // announcement are the last word. Where it took this one, the
            // newer one, made after this was asked for, answers for it.
            if tokio::fs::metadata(&made.path).await.is_ok() {
                return Ok(made.path);
            }
            let newer = self.inner.newest.lock().unwrap_or_else(PoisonError::into_inner).clone();
            return Ok(newer.unwrap_or(made.path));
        }
        let busy = self.rotate_locked(&made).await;
        drop(running);
        if !busy.is_empty() {
            // Rotated again shortly, in the background, rather than wait
            // with the lock held.
            let (this, folder, file, number) = (self.clone(), made.folder.clone(), made.file.clone(), made.number);
            tokio::spawn(async move { this.rotate_again(&folder, &file, number, busy).await });
        }
        Ok(self.announce(made))
    }

    /// Rotates again, with the lock, after the backups another backup's
    /// check had open (Windows) were left: for a few seconds, until they're
    /// gone or a newer backup's rotation takes over. Planned again each
    /// time, so a backup now kept (or being restored) isn't removed.
    async fn rotate_again(&self, folder: &Path, made: &str, number: u64, mut busy: Vec<PathBuf>) {
        let mut wait = Duration::from_millis(200);
        while !busy.is_empty() && wait <= Duration::from_millis(1600) {
            tokio::time::sleep(wait).await;
            wait *= 2;
            // Checked without the lock (what's learned is kept), so the
            // lock is held only to plan from that and remove.
            let _ = self.read_folder(folder, true).await;
            let _running = self.lock().await;
            if self.inner.made.load(Ordering::SeqCst) != number {
                // A newer backup's rotation takes over (in its own folder).
                left_open(&busy);
                return;
            }
            busy = match self.rotate(folder, made).await {
                Ok(busy) => busy,
                Err(err) => {
                    tracing::warn!("older backups couldn't be removed: {err}");
                    return;
                }
            };
        }
        left_open(&busy);
    }

    /// Makes a backup of `kind` into `dir` rather than the backups folder,
    /// and leaves the folder's others alone (`bosh backup --to`).
    pub async fn back_up_to(&self, kind: Kind, dir: &Path) -> Result<PathBuf, BackupError> {
        let _running = self.lock().await;
        self.write_into(kind, dir).await
    }

    /// With the lock held, rotating with it held too: for the backup before
    /// a restore, whose restore holds the lock throughout.
    pub(crate) async fn back_up_locked(&self, kind: Kind) -> Result<PathBuf, BackupError> {
        let made = self.make_locked(kind).await?;
        // Any another's check had open are left to the next rotation: the
        // restore holds the lock throughout.
        left_open(&self.rotate_locked(&made).await);
        Ok(self.announce(made))
    }

    /// Makes a backup, with the lock held, and records how it went.
    async fn make_locked(&self, kind: Kind) -> Result<Made, BackupError> {
        let folder = self.folder().await?;
        let result = self.write_into(kind, &folder).await;
        self.set_stage(None);
        let at = self.now();
        match result {
            Ok(path) => {
                let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                tracing::info!(backup = %path.display(), kb = size / 1024, "Backed up and checked");
                self.record(Run { at, kind, ok: true, file: Some(file.clone()), error: None, reason: None }).await;
                let number = self.inner.made.fetch_add(1, Ordering::SeqCst) + 1;
                *self.inner.newest.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
                Ok(Made { folder, path, file, number })
            }
            Err(err) => {
                tracing::error!(kind = kind.as_str(), "a backup failed: {err}");
                let (error, reason) = (err.to_string(), err.reason());
                let run =
                    Run { at, kind, ok: false, file: None, error: Some(error.clone()), reason: Some(reason.clone()) };
                self.record(run).await;
                let _ = self.inner.changes.send(Change::Failed { error, reason });
                Err(err)
            }
        }
    }

    /// Rotates, answering the backups another's check had open (Windows).
    async fn rotate_locked(&self, made: &Made) -> Vec<PathBuf> {
        match self.rotate(&made.folder, &made.file).await {
            Ok(busy) => busy,
            Err(err) => {
                tracing::warn!("older backups couldn't be removed: {err}");
                Vec::new()
            }
        }
    }

    /// Says a backup was made, once its rotation is done.
    fn announce(&self, made: Made) -> PathBuf {
        let _ = self.inner.changes.send(Change::Made { file: made.file });
        made.path
    }

    async fn write_into(&self, kind: Kind, folder: &Path) -> Result<PathBuf, BackupError> {
        self.set_stage(Some(Stage::Copying));
        let default = self.inner.data.join(FOLDER);
        let made = if folder == default { fs::create_private_dir(folder) } else { Ok(()) };
        made.map_err(|err| BackupError::Folder(folder.to_owned(), err))?;
        // A chosen folder must be there: one missing may be a share that
        // isn't mounted, and writing there would fill the computer's own disk.
        if !folder.is_dir() {
            return Err(BackupError::NoFolder(folder.to_owned()));
        }
        let now = self.inner.context.clock().now();
        file::remove_stale_partials(folder, now);
        let uploads = (self.inner.uploads)().await.map_err(BackupError::Uploads)?;
        let name = names::name(now, kind);
        let source = file::Source {
            db: &self.inner.db,
            data: &self.inner.data,
            kind,
            made: context::unix_ms(now),
            keys: self.inner.keys.as_ref(),
            uploads: &uploads,
            run: self.inner.context.new_id(),
        };
        let stage = self.clone();
        let (path, _) =
            file::write_staged(source, folder, &name, move || stage.set_stage(Some(Stage::Checking))).await?;
        Ok(path)
    }

    async fn record(&self, run: Run) {
        let id = self.inner.context.new_id();
        let kind = run.kind.as_str();
        let code = run.reason.as_ref().map(|r| r.code.clone());
        let values = run.reason.as_ref().map(|r| serde_json::to_string(&r.values).unwrap_or_default());
        let result: Result<(), BackupError> = async {
            let mut tx = self.inner.db.write().await?;
            sqlx::query!(
                "INSERT INTO backup_runs (id, at, kind, ok, file, error, error_code, error_values)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                id,
                run.at,
                kind,
                run.ok,
                run.file,
                run.error,
                code,
                values
            )
            .execute(&mut *tx)
            .await?;
            // The last good daily run stays, whatever came since: it says
            // when the daily backup is next due.
            sqlx::query!(
                "DELETE FROM backup_runs
                 WHERE id NOT IN (SELECT id FROM backup_runs ORDER BY at DESC LIMIT ?1)
                   AND id NOT IN (SELECT id FROM backup_runs WHERE ok = 1 AND kind = 'daily' ORDER BY at DESC LIMIT 1)",
                RUNS_KEPT
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(err) = result {
            tracing::warn!("how a backup went couldn't be saved: {err}");
        }
    }

    /// The runs, newest first.
    pub async fn runs(&self, limit: u32) -> Result<Vec<Run>, BackupError> {
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT at, kind, ok AS "ok: bool", file, error, error_code, error_values
               FROM backup_runs ORDER BY at DESC LIMIT ?1"#,
            limit
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let reason = r.error_code.map(|code| Reason {
                    code,
                    values: r.error_values.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default(),
                });
                Some(Run { at: r.at, kind: Kind::parse(&r.kind)?, ok: r.ok, file: r.file, error: r.error, reason })
            })
            .collect())
    }

    /// Whether this database was restored from a backup made at `since`
    /// or after (milliseconds since 1970): one that holds what the server
    /// was doing then, brought back.
    pub async fn restored_from_since(&self, since: i64) -> Result<bool, BackupError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM restored_backups WHERE made >= ?1) AS "found!: bool""#,
            since
        )
        .fetch_one(self.inner.db.read())
        .await?)
    }

    /// When the last good backup was made, of any kind.
    pub async fn last_good(&self) -> Result<Option<i64>, BackupError> {
        Ok(sqlx::query_scalar!(r#"SELECT MAX(at) AS "at: i64" FROM backup_runs WHERE ok = 1"#)
            .fetch_one(self.inner.db.read())
            .await?)
    }

    /// Whether the daily backup is due at `now`: the last time it was due
    /// has passed since the last good daily one (or there's never been one).
    /// An asked-for backup never stands in for it.
    pub async fn daily_due(&self) -> Result<bool, BackupError> {
        let settings = self.settings().await?;
        let last =
            sqlx::query_scalar!(r#"SELECT MAX(at) AS "at: i64" FROM backup_runs WHERE ok = 1 AND kind = 'daily'"#)
                .fetch_one(self.inner.db.read())
                .await?;
        Ok(daily_due(self.now(), settings.daily_at, last, &self.inner.context.zone()))
    }

    /// When the daily backup is next due after `now`, at the time set.
    pub async fn next_daily_at(&self, now: i64) -> Result<i64, BackupError> {
        let settings = self.settings().await?;
        Ok(next_daily(now, settings.daily_at, &self.inner.context.zone()))
    }

    /// The backups in the folder, newest first, each with why it's kept.
    pub async fn list(&self) -> Result<Vec<Listed>, BackupError> {
        let folder = self.folder().await?;
        let settings = self.settings().await?;
        let mut listed = self.read_folder(&folder, false).await;
        plan_rotation(&mut listed, settings.keep_daily, settings.keep_weekly, None, &self.inner.context.zone());
        Ok(listed)
    }

    /// The backups in `folder`, each with what it says of itself, and when
    /// `checked`, a backup that fails a quick check (or a schema this
    /// version opens) as unreadable: the rotation keeps no damaged backup
    /// in place of a good one. What's learned is kept until the file
    /// changes.
    async fn read_folder(&self, folder: &Path, checked: bool) -> Vec<Listed> {
        let Ok(mut entries) = tokio::fs::read_dir(folder).await else { return Vec::new() };
        let mut listed = Vec::new();
        let mut names_seen = HashSet::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !names::is_backup_name(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata().await else { continue };
            if !meta.is_file() {
                continue;
            }
            names_seen.insert(name.clone());
            let (size, modified) = (meta.len(), meta.modified().ok());
            let known = {
                let seen = self.inner.seen.lock().unwrap_or_else(PoisonError::into_inner);
                seen.get(&name)
                    .filter(|(s, m, info, was_checked)| {
                        *s == size && *m == modified && (*was_checked || !checked || info.is_err())
                    })
                    .map(|(_, _, info, _)| info.clone())
            };
            let info = match known {
                Some(info) => info,
                None => {
                    let info = if checked {
                        file::check(&entry.path(), false).await.map(|c| c.info)
                    } else {
                        file::read(&entry.path()).await
                    }
                    .map_err(|err| Problem::from(&err));
                    let mut seen = self.inner.seen.lock().unwrap_or_else(PoisonError::into_inner);
                    seen.insert(name.clone(), (size, modified, info.clone(), checked));
                    info
                }
            };
            listed.push(Listed { name, size, info, kept_as: KeptAs::LeftAlone });
        }
        self.inner.seen.lock().unwrap_or_else(PoisonError::into_inner).retain(|name, _| names_seen.contains(name));
        listed.sort_by(|a, b| b.made().cmp(&a.made()).then_with(|| b.name.cmp(&a.name)));
        listed
    }

    /// Removes the backups the rotation doesn't keep, `made` (the one just
    /// made) never among them. Answers those another backup's check has
    /// open, which Windows won't remove yet.
    async fn rotate(&self, folder: &Path, made: &str) -> Result<Vec<PathBuf>, BackupError> {
        let settings = self.settings().await?;
        let mut listed = self.read_folder(folder, true).await;
        let zone = self.inner.context.zone();
        let gone = plan_rotation(&mut listed, settings.keep_daily, settings.keep_weekly, Some(made), &zone);
        let mut busy = Vec::new();
        for name in gone {
            let path = folder.join(&name);
            match tokio::fs::remove_file(&path).await {
                Ok(()) => tracing::info!(backup = %path.display(), "an older backup was removed"),
                Err(err) if open_elsewhere(&err) => busy.push(path),
                Err(err) => tracing::warn!("can't remove the older backup {}: {err}", path.display()),
            }
        }
        Ok(busy)
    }

    /// The backup named `name` in the folder, if there's one.
    pub async fn path_of(&self, name: &str) -> Result<Option<PathBuf>, BackupError> {
        if !names::is_backup_name(name) {
            return Ok(None);
        }
        let path = self.folder().await?.join(name);
        Ok(tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()).then_some(path))
    }
}

/// Whether a file couldn't be removed because something has it open:
/// Windows' sharing violation (a backup another backup's quick check, which
/// runs without the lock, has open).
fn open_elsewhere(err: &io::Error) -> bool {
    /// Windows' `ERROR_SHARING_VIOLATION`.
    const SHARING_VIOLATION: i32 = 32;
    cfg!(windows) && err.raw_os_error() == Some(SHARING_VIOLATION)
}

/// Says which backups the rotation doesn't keep were left, open elsewhere.
fn left_open(busy: &[PathBuf]) {
    for path in busy {
        tracing::warn!("can't remove the older backup {} while it's open; the next rotation does", path.display());
    }
}

/// Checks a folder for backups: a full path to a folder that's there and
/// takes a file.
async fn check_folder(folder: &Path, probe: Uuid) -> Result<(), BackupError> {
    if !folder.is_absolute() {
        return Err(BackupError::Invalid(Invalid::FolderNotFull));
    }
    if !tokio::fs::metadata(folder).await.is_ok_and(|m| m.is_dir()) {
        return Err(BackupError::NoFolder(folder.to_owned()));
    }
    let probe = folder.join(format!(".bosh-write-check-{probe}"));
    // Both in one, so a request dropped between them leaves no file.
    let written = tokio::task::spawn_blocking(move || {
        let written = std::fs::write(&probe, b"");
        let _ = std::fs::remove_file(&probe);
        written
    });
    written.await.map_err(io::Error::other).flatten().map_err(|err| BackupError::Folder(folder.to_owned(), err))
}

/// Whether the daily backup at `daily_at` (minutes after midnight in the
/// server's time zone, `zone`) is due at `now`, the last good one made at
/// `last`.
pub fn daily_due(now: i64, daily_at: u32, last: Option<i64>, zone: &Zone) -> bool {
    let today = zone.date_at(now);
    let slot = match zone.at(today, daily_at) {
        today_at if today_at > now => today.yesterday().map_or(today_at - DAY_MS, |day| zone.at(day, daily_at)),
        today_at => today_at,
    };
    last.is_none_or(|last| last < slot)
}

/// The next time after `now` the daily backup at `daily_at` (minutes after
/// midnight in `zone`) runs.
pub fn next_daily(now: i64, daily_at: u32, zone: &Zone) -> i64 {
    let today = zone.date_at(now);
    match zone.at(today, daily_at) {
        today_at if today_at > now => today_at,
        today_at => today.tomorrow().map_or(today_at + DAY_MS, |day| zone.at(day, daily_at)),
    }
}

/// Marks each backup with why it's kept, and answers those that aren't.
///
/// - One backup a day for the newest `keep_daily` days that have one, then
///   the newest of each week for `keep_weekly` weeks. A day's backup is
///   its scheduled daily one when it has one, so Back up now never
///   replaces or removes it; otherwise the newest asked-for (or older
///   before-restore) one.
/// - The newest backup, when it was asked for, in a place of its own until
///   the next backup's rotation, when it's rotated as the others are.
/// - The newest before-upgrade one, and the newest before-restore one, each
///   in a place of its own (an older before-restore one is an ordinary
///   backup of its day).
/// - Files that can't be read, or don't say what they are, are left alone.
///
/// `newest`, the backup just made, counts as the newest whatever the
/// others' times say, so it's always kept; without it (the list), the
/// newest by its time that says what it is counts.
///
/// Days and weeks (from Monday) are the server's time zone's, `zone`'s.
pub fn plan_rotation(
    listed: &mut [Listed],
    keep_daily: u32,
    keep_weekly: u32,
    newest: Option<&str>,
    zone: &Zone,
) -> Vec<String> {
    let is_newest = |l: &Listed| newest == Some(l.name.as_str());
    listed.sort_by(|a, b| {
        is_newest(b).cmp(&is_newest(a)).then_with(|| b.made().cmp(&a.made())).then_with(|| b.name.cmp(&a.name))
    });
    // The newest backup's time: a month before-moving-in backups are kept
    // is counted back from it.
    let newest_made = listed.iter().filter(|l| l.info.is_ok()).map(Listed::made).max().unwrap_or(i64::MIN);
    let mut gone = Vec::new();
    let mut upgrade = false;
    let mut restore = false;
    // The backups that take a day's or a week's place, by index.
    let mut ordinary = Vec::new();
    // The newest that says what it is: a file that can't be read doesn't
    // take its place.
    let mut first = true;
    for (index, entry) in listed.iter_mut().enumerate() {
        let kind = match &entry.info {
            Ok(info) => info.kind,
            Err(_) => None,
        };
        let newest = first && kind.is_some();
        first &= kind.is_none();
        entry.kept_as = match kind {
            Some(Kind::Manual) if newest => KeptAs::UntilNextBackup,
            Some(Kind::BeforeUpgrade) if !upgrade => {
                upgrade = true;
                KeptAs::UntilNextUpgrade
            }
            Some(Kind::BeforeUpgrade) => {
                gone.push(entry.name.clone());
                continue;
            }
            Some(Kind::BeforeRestore) if !restore => {
                restore = true;
                KeptAs::UntilNextRestore
            }
            // A month from when it was made, by the newest backup's time:
            // the rotation has no clock of its own.
            Some(Kind::BeforeMovingIn | Kind::BeforeCatchingUp) if newest_made - entry.made() < MOVING_IN_KEPT_MS => {
                KeptAs::AMonth
            }
            Some(Kind::BeforeMovingIn | Kind::BeforeCatchingUp) => {
                gone.push(entry.name.clone());
                continue;
            }
            // Unreadable, or a copy that doesn't say what it is.
            None => KeptAs::LeftAlone,
            Some(Kind::Daily | Kind::Manual | Kind::BeforeRestore) => {
                ordinary.push(index);
                continue;
            }
        };
    }
    // Each day's backup: its newest daily one, or else its newest, by the
    // server's days.
    let day_of = |l: &Listed| zone.day_at(l.made());
    let mut chosen: HashMap<i64, usize> = HashMap::new();
    for &index in &ordinary {
        let entry = &listed[index];
        let daily = entry.info.as_ref().is_ok_and(|info| info.kind == Some(Kind::Daily));
        match chosen.entry(day_of(entry)) {
            std::collections::hash_map::Entry::Vacant(place) => {
                place.insert(index);
            }
            std::collections::hash_map::Entry::Occupied(mut place) => {
                let held = &listed[*place.get()];
                if daily && !held.info.as_ref().is_ok_and(|info| info.kind == Some(Kind::Daily)) {
                    place.insert(index);
                }
            }
        }
    }
    let mut days = Vec::new();
    let mut weeks = Vec::new();
    for index in ordinary {
        let day = day_of(&listed[index]);
        // Weeks from Monday: 1970-01-01 was a Thursday.
        let week = (day + 3).div_euclid(7);
        let entry = &mut listed[index];
        if chosen.get(&day) != Some(&index) {
            gone.push(entry.name.clone());
        } else if days.len() < keep_daily as usize {
            days.push(day);
            entry.kept_as = KeptAs::Daily;
        } else if weeks.contains(&week) || weeks.len() >= keep_weekly as usize {
            gone.push(entry.name.clone());
        } else {
            weeks.push(week);
            entry.kept_as = KeptAs::Weekly;
        }
    }
    gone
}

/// When nothing waits to be done: how long the daily check waits between.
pub const DAILY_CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    #[test]
    fn a_failure_is_kept_as_a_code_with_what_goes_in_its_words() {
        let folder = PathBuf::from("/mnt/b");
        let missing = BackupError::NoFolder(folder.clone()).reason();
        assert_eq!(
            (missing.code.as_str(), missing.values.get("folder").map(String::as_str)),
            ("no_folder", Some(folder.display().to_string().as_str()))
        );
        // The database copied into a full folder is the folder's trouble,
        // not the database's.
        let full = io::Error::new(io::ErrorKind::StorageFull, "No space left on device");
        let copy = DbError::Copy(folder.join("x.partial"), sqlx::Error::Io(full));
        let full = BackupError::File(FileError::Db(copy)).reason();
        assert_eq!(full.code, "cant_write");
        let partial = folder.join("x.partial").display().to_string();
        assert_eq!(full.values.get("path"), Some(&partial));
        assert!(full.values.contains_key("said"));
        // One that never reached the folder (the database busy) is the
        // database's.
        let busy = BackupError::Db(DbError::Copy(folder.join("x.partial"), sqlx::Error::PoolTimedOut)).reason();
        assert_eq!(busy.code, "database");
        assert!(!busy.values["said"].contains("x.partial"), "the database's own words, not the server's");
        let locked = io::Error::new(io::ErrorKind::WouldBlock, "another run holds this backup's lock");
        assert_eq!(BackupError::File(FileError::Write(folder.clone(), locked)).reason(), Reason::new("busy"));
        assert_eq!(BackupError::Busy.reason(), Reason::new("busy"));
    }

    #[test]
    fn what_was_said_is_the_systems_words_alone() {
        let partial = PathBuf::from("/mnt/b/x.partial");
        // A step of putting the backup in place: the step isn't in `said`.
        let full = io::Error::new(io::ErrorKind::StorageFull, "No space left on device");
        let saving = BackupError::File(FileError::Finishing(partial.clone(), "saving it", full));
        assert!(saving.to_string().contains("saving it: No space"), "the English keeps the step: {saving}");
        let reason = saving.reason();
        assert_eq!((reason.code.as_str(), reason.values["said"].as_str()), ("cant_write", "No space left on device"));

        // An upload that can't be read is said as one, at its path.
        let upload = PathBuf::from("/data/blobs/ab/abc");
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "Permission denied");
        let reason = BackupError::File(FileError::ReadUpload(upload.clone(), denied)).reason();
        assert_eq!(reason.code, "upload_unreadable");
        assert_eq!(reason.values["path"], upload.display().to_string());
        assert_eq!(reason.values["said"], "Permission denied");

        // The check failing: why as a damaged backup's code, and what SQLite
        // said only where it said something.
        let reason = BackupError::File(FileError::Damaged(Damage::NotBosh)).reason();
        assert_eq!(reason, Reason::new("check_failed").with("problem", "not_bosh"));
        let reason = BackupError::File(FileError::Damaged(Damage::Inconsistent("row 3 missing".into()))).reason();
        assert_eq!(reason, Reason::new("check_failed").with("problem", "inconsistent").with("said", "row 3 missing"));

        // The uploads' list: what the catalog said at its root, not the
        // server's wrapping around it.
        let wrapped = DbError::Sql(sqlx::Error::Io(io::Error::other("disk I/O error")));
        let reason = BackupError::Uploads(Box::new(wrapped)).reason();
        assert_eq!((reason.code.as_str(), reason.values["said"].as_str()), ("uploads", "disk I/O error"));
    }

    fn info(kind: Kind, made: i64) -> Info {
        Info {
            version: Some("0.0.0".into()),
            made,
            kind: Some(kind),
            keys: false,
            uploads: 0,
            uploads_left_out: 0,
            server_name: None,
            accounts: 0,
            libraries: 0,
        }
    }

    fn listed(name: &str, kind: Kind, made: i64) -> Listed {
        Listed { name: name.into(), size: 1, info: Ok(info(kind, made)), kept_as: KeptAs::LeftAlone }
    }

    #[test]
    fn the_daily_backup_is_due_once_its_time_passes() {
        let day = 20_000 * DAY_MS;
        let utc = Zone::utc();
        // 03:00 UTC.
        assert!(daily_due(day + 4 * HOUR, 180, None, &utc), "never made: due");
        assert!(daily_due(day + 4 * HOUR, 180, Some(day + 2 * HOUR), &utc), "made before today's time");
        assert!(!daily_due(day + 4 * HOUR, 180, Some(day + 3 * HOUR + 1), &utc), "made after it");
        assert!(
            !daily_due(day + 2 * HOUR, 180, Some(day - 20 * HOUR), &utc),
            "before today's time, made after yesterday's"
        );
        assert!(daily_due(day + 2 * HOUR, 180, Some(day - 22 * HOUR), &utc), "yesterday's missed");
        assert_eq!(next_daily(day + HOUR, 180, &utc), day + 3 * HOUR);
        assert_eq!(next_daily(day + 4 * HOUR, 180, &utc), day + DAY_MS + 3 * HOUR);
    }

    #[test]
    fn the_daily_time_is_the_servers_time_zone() {
        // 2024-10-04 (day 20,000), in Tokyo (UTC+9): 03:00 there is 18:00 UTC
        // the day before.
        let (day, tokyo) = (20_000 * DAY_MS, Zone::named("Asia/Tokyo").unwrap());
        assert_eq!(next_daily(day, 180, &tokyo), day + 18 * HOUR);
        assert!(!daily_due(day + 17 * HOUR, 180, Some(day - 5 * HOUR), &tokyo), "made after the last 03:00 there");
        assert!(daily_due(day + 19 * HOUR, 180, Some(day - 5 * HOUR), &tokyo), "03:00 there has passed again");
        // New York's clocks went back on 2024-11-03: 03:00 there is 07:00
        // UTC before, 08:00 after.
        let (sunday, new_york) = (20_030 * DAY_MS, Zone::named("America/New_York").unwrap());
        assert_eq!(next_daily(sunday - DAY_MS, 180, &new_york), sunday - DAY_MS + 7 * HOUR);
        assert_eq!(next_daily(sunday, 180, &new_york), sunday + 8 * HOUR);
    }

    #[test]
    fn many_backups_in_a_day_keep_the_days_before() {
        let start = 20_000 * DAY_MS + 20 * HOUR;
        let mut all: Vec<Listed> =
            (0..7).map(|n| listed(&format!("bosh-m{n}.backup"), Kind::Manual, start - n * HOUR)).collect();
        all.extend((1..8).map(|n| listed(&format!("bosh-d{n}.backup"), Kind::Daily, start - n * DAY_MS)));
        let gone = plan_rotation(&mut all, 7, 0, None, &Zone::utc());
        all.retain(|l| !gone.contains(&l.name));
        let kept: Vec<(&str, KeptAs)> = all.iter().map(|l| (l.name.as_str(), l.kept_as)).collect();
        assert_eq!(
            kept,
            [
                ("bosh-m0.backup", KeptAs::UntilNextBackup),
                ("bosh-m1.backup", KeptAs::Daily),
                ("bosh-d1.backup", KeptAs::Daily),
                ("bosh-d2.backup", KeptAs::Daily),
                ("bosh-d3.backup", KeptAs::Daily),
                ("bosh-d4.backup", KeptAs::Daily),
                ("bosh-d5.backup", KeptAs::Daily),
                ("bosh-d6.backup", KeptAs::Daily),
            ],
            "the newest apart, then the newest of today, then one a day"
        );
    }

    #[test]
    fn backups_before_moving_in_are_kept_a_month() {
        let today = 20_000 * DAY_MS + 3 * HOUR;
        let daily = |n: i64| listed(&format!("bosh-d{n}.backup"), Kind::Daily, today - n * DAY_MS);
        let mut all: Vec<Listed> = (0..7).map(daily).collect();
        all.push(listed("bosh-moving.backup", Kind::BeforeMovingIn, today - 29 * DAY_MS));
        all.push(listed("bosh-catching.backup", Kind::BeforeCatchingUp, today - 3 * DAY_MS - HOUR));
        all.push(listed("bosh-old.backup", Kind::BeforeMovingIn, today - 31 * DAY_MS));
        let gone = plan_rotation(&mut all, 7, 0, None, &Zone::utc());
        assert_eq!(gone, ["bosh-old.backup"], "a month after it was made, it goes");
        let kept_as = |name: &str| all.iter().find(|l| l.name == name).unwrap().kept_as;
        assert_eq!(kept_as("bosh-moving.backup"), KeptAs::AMonth);
        assert_eq!(kept_as("bosh-catching.backup"), KeptAs::AMonth, "never a day's place");
        assert_eq!(kept_as("bosh-d3.backup"), KeptAs::Daily, "the day's daily one stays");
    }

    #[test]
    fn back_up_now_never_replaces_or_removes_the_daily_backup() {
        let today = 20_000 * DAY_MS;
        let daily = |n: i64| listed(&format!("bosh-d{n}.backup"), Kind::Daily, today + 3 * HOUR - n * DAY_MS);
        // Seven days of daily backups, and Back up now later today.
        let mut all: Vec<Listed> = (0..7).map(daily).collect();
        all.push(listed("bosh-m1.backup", Kind::Manual, today + 10 * HOUR));
        let gone = plan_rotation(&mut all, 7, 0, Some("bosh-m1.backup"), &Zone::utc());
        assert!(gone.is_empty(), "the oldest daily one stays: {gone:?}");
        let kept_as = |all: &[Listed], name: &str| all.iter().find(|l| l.name == name).unwrap().kept_as;
        assert_eq!(kept_as(&all, "bosh-m1.backup"), KeptAs::UntilNextBackup);
        assert_eq!(kept_as(&all, "bosh-d0.backup"), KeptAs::Daily, "today's is still the daily one");

        // Back up now again: the one before is rotated, and today's daily
        // one keeps its place.
        all.push(listed("bosh-m2.backup", Kind::Manual, today + 11 * HOUR));
        let gone = plan_rotation(&mut all, 7, 0, Some("bosh-m2.backup"), &Zone::utc());
        assert_eq!(gone, ["bosh-m1.backup"]);
        all.retain(|l| !gone.contains(&l.name));

        // Tomorrow's daily backup: the asked-for one goes.
        all.push(listed("bosh-d-1.backup", Kind::Daily, today + 27 * HOUR));
        let gone = plan_rotation(&mut all, 7, 0, Some("bosh-d-1.backup"), &Zone::utc());
        assert_eq!(gone, ["bosh-m2.backup", "bosh-d6.backup"]);

        // Back up now before the day's daily backup: that daily one, when
        // it's made, takes the day.
        let mut all = vec![daily(1), listed("bosh-early.backup", Kind::Manual, today + HOUR)];
        assert!(plan_rotation(&mut all, 7, 0, Some("bosh-early.backup"), &Zone::utc()).is_empty());
        all.push(daily(0));
        assert_eq!(plan_rotation(&mut all, 7, 0, Some("bosh-d0.backup"), &Zone::utc()), ["bosh-early.backup"]);

        // The list: a damaged file newer than Back up now's doesn't take
        // its place apart.
        let mut all = vec![daily(0), listed("bosh-now.backup", Kind::Manual, today + 10 * HOUR)];
        // Named for a time after it: the list goes by the name's time.
        all.push(Listed {
            name: "bosh-2099-01-01-0000.backup".into(),
            size: 1,
            info: Err(Problem::from(&FileError::Damaged(Damage::NotBosh))),
            kept_as: KeptAs::LeftAlone,
        });
        let gone = plan_rotation(&mut all, 7, 0, None, &Zone::utc());
        assert!(gone.is_empty(), "{gone:?}");
        assert_eq!(all[0].name, "bosh-2099-01-01-0000.backup", "newest by time");
        assert_eq!(kept_as(&all, "bosh-now.backup"), KeptAs::UntilNextBackup);

        // On a day with no daily one, the asked-for one is the day's.
        let mut all = vec![daily(2), listed("bosh-only.backup", Kind::Manual, today - DAY_MS)];
        all.push(daily(0));
        assert!(plan_rotation(&mut all, 7, 0, Some("bosh-d0.backup"), &Zone::utc()).is_empty());
        assert_eq!(kept_as(&all, "bosh-only.backup"), KeptAs::Daily);
    }

    #[test]
    fn the_backup_just_made_is_kept_whatever_its_time() {
        let at = 20_000 * DAY_MS;
        let mut all = vec![
            listed("bosh-x.backup", Kind::Daily, at),
            listed("bosh-x-before-restore.backup", Kind::BeforeRestore, at),
        ];
        let gone = plan_rotation(&mut all, 1, 0, Some("bosh-x.backup"), &Zone::utc());
        assert!(gone.is_empty(), "the before-restore one has a place of its own");
        all.push(listed("bosh-y.backup", Kind::Daily, at));
        let gone = plan_rotation(&mut all, 1, 0, Some("bosh-x.backup"), &Zone::utc());
        assert_eq!(gone, ["bosh-y.backup"], "the one just made is the day's, whatever the names say");
    }

    #[test]
    fn the_state_before_a_restore_outlasts_that_days_backups() {
        let at = 20_000 * DAY_MS + 10 * HOUR;
        let mut all = vec![
            listed("bosh-daily.backup", Kind::Daily, at + HOUR),
            listed("bosh-restore2.backup", Kind::BeforeRestore, at),
            listed("bosh-restore1.backup", Kind::BeforeRestore, at - DAY_MS),
        ];
        let gone = plan_rotation(&mut all, 1, 0, Some("bosh-daily.backup"), &Zone::utc());
        assert_eq!(gone, ["bosh-restore1.backup"], "an older one is an ordinary backup of its day");
        assert_eq!(all.iter().find(|l| l.name == "bosh-restore2.backup").unwrap().kept_as, KeptAs::UntilNextRestore);
    }

    #[test]
    fn seven_daily_then_four_weekly_and_the_last_upgrades() {
        let start = 20_000 * DAY_MS;
        let mut all: Vec<Listed> =
            (0..40).map(|n| listed(&format!("bosh-d{n:02}.backup"), Kind::Daily, start - n * DAY_MS)).collect();
        all.push(listed("bosh-u1.backup", Kind::BeforeUpgrade, start - 3 * DAY_MS));
        all.push(listed("bosh-u2.backup", Kind::BeforeUpgrade, start - 30 * DAY_MS));
        all.push(Listed {
            name: "bosh-bad.backup".into(),
            size: 1,
            info: Err(Problem::from(&FileError::Damaged(Damage::NotBosh))),
            kept_as: KeptAs::Daily,
        });
        let gone = plan_rotation(&mut all, 7, 4, None, &Zone::utc());
        all.retain(|l| !gone.contains(&l.name));
        let kept = |kept_as| all.iter().filter(|l| l.kept_as == kept_as).map(|l| l.name.clone()).collect::<Vec<_>>();
        assert_eq!(kept(KeptAs::Daily), (0..7).map(|n| format!("bosh-d{n:02}.backup")).collect::<Vec<_>>());
        let weekly = kept(KeptAs::Weekly);
        assert_eq!(weekly.len(), 4);
        assert_eq!(kept(KeptAs::UntilNextUpgrade), ["bosh-u1.backup"]);
        assert_eq!(kept(KeptAs::LeftAlone), ["bosh-bad.backup"]);
        assert!(gone.contains(&"bosh-u2.backup".to_owned()));
        assert_eq!(gone.len(), 42 - 7 - 4 - 1);
        assert!(!gone.contains(&"bosh-bad.backup".to_owned()));
        // The weekly ones are a week apart, one each.
        let weeks: HashSet<i64> = all
            .iter()
            .filter(|l| l.kept_as == KeptAs::Weekly)
            .map(|l| (l.made().div_euclid(DAY_MS) + 3).div_euclid(7))
            .collect();
        assert_eq!(weeks.len(), 4);
    }

    #[test]
    fn days_and_weeks_are_the_servers_not_utcs() {
        let tokyo = Zone::named("Asia/Tokyo").unwrap();
        // 20_031 days after 1970 is a Monday. Sunday 23:30 UTC and Monday
        // 00:30 UTC are two days in UTC, and Monday 08:30 and 09:30, one
        // day, in Tokyo.
        let monday = 20_031 * DAY_MS;
        let late = monday - 30 * 60 * 1000;
        let mut all = vec![
            listed("bosh-a.backup", Kind::Daily, monday + 30 * 60 * 1000),
            listed("bosh-b.backup", Kind::Daily, late),
        ];
        let gone = plan_rotation(&mut all, 7, 0, None, &Zone::utc());
        assert!(gone.is_empty(), "two days in UTC: {gone:?}");
        let gone = plan_rotation(&mut all, 7, 0, None, &tokyo);
        assert_eq!(gone, ["bosh-b.backup"], "one day in Tokyo: the newer is the day's");

        // Weeks from Monday: Sunday 23:30 UTC is in Saturday's week in UTC,
        // and in the next one, Monday's, in Tokyo.
        let mut all = vec![
            listed("bosh-today.backup", Kind::Daily, monday + 2 * DAY_MS),
            listed("bosh-late.backup", Kind::Daily, late),
            listed("bosh-saturday.backup", Kind::Daily, monday - 36 * HOUR),
        ];
        let gone = plan_rotation(&mut all, 1, 4, None, &Zone::utc());
        assert_eq!(gone, ["bosh-saturday.backup"], "Saturday and Sunday night are one week in UTC");
        let gone = plan_rotation(&mut all, 1, 4, None, &tokyo);
        assert!(gone.is_empty(), "Sunday night UTC is Monday's week in Tokyo: {gone:?}");
    }
}
