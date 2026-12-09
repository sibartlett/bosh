//! Converted downloads and the download queue
//! (playback.md#converted-downloads): a download is a profile's request
//! for a copy converted to an MP4 of H.264 and stereo AAC at a size from
//! the ladder, for one of the account's devices, which collects it when it
//! next checks in.
//!
//! - **The queue**: each download is a row, its state one of [`State`]'s.
//!   A device that says it keeps downloads ([`Downloads::set_device`]) is
//!   a target; "any of my devices" is collected by the first to check in.
//! - **Sharing**: downloads of the same copy at the same size with the
//!   same audio track and picture subtitle burned in share one file
//!   (`download_files`), converted once, and kept while a download that
//!   uses it isn't yet on its device or ended. Text subtitles are WebVTT
//!   files beside it, so they make no second conversion.
//! - **Converting** ([`convert`]): a [`DOWNLOADS`] job per file, holding the
//!   one slot for download conversions. The first of what a person asks at
//!   once is Waiting; the rest are Upkeep, queued one per person at a time
//!   so people take turns, oldest asked first. Playback comes first: a
//!   conversion gives way when streams need the transcoder.
//! - **Collecting**: a device's check-in ([`Downloads::check_in`]) says
//!   what to collect, keep or remove, each file with its size and a hash of
//!   each 8 MiB chunk, at a keyed address that lasts 24 hours and is
//!   renewed by the next check-in. Access is checked at each check-in and
//!   each fetch: a profile that may no longer see the work, or download,
//!   is refused, and its device told to remove the copy.
//! - **Progress made offline** comes back with when it was watched, and is
//!   kept only where it's newer than what the profile has
//!   ([`Downloads::played_offline`]).
//! - **Clearing up** ([`clear`]): a file nobody collected goes after a
//!   grace period, `conversions/` keeps to a budget, conversions wait while
//!   the disk is low, and ended downloads are removed after 30 days.
//! - **Activity** lists the queue for administrators ([`Downloads::queue`]).

mod clear;
mod convert;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use catalog::{Access, CatalogError, CopyToPlay, PlayedTo, WorkToPlay};
use db::DbError;
use jobs::{Class, Jobs};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;
use transcoder_api::{MediaInfo, StreamKind};
use uuid::Uuid;

use crate::history::PlayRow;
use crate::language;
use crate::sessions::Playback;

pub use clear::Cleared;

/// The job that converts a file; its subject is the file's id.
pub const DOWNLOADS: &str = "playback.downloads";
/// The resource download conversions hold: the transcoder makes one file
/// at a time.
pub const TRANSCODER_SLOT: &str = "transcoder.downloads";
/// Download conversions at once.
pub const AT_ONCE: u32 = 1;
/// Downloads a profile may have waiting or kept on the server at once:
/// those on a device hold nothing there, and don't count.
pub const PER_PROFILE: usize = 20;
/// Works in one request: a season, or a playlist's first hundred.
pub const ASK_AT_MOST: usize = 100;
/// The chunks a file is fetched and checked in.
pub const CHUNK_BYTES: u64 = 8 * 1024 * 1024;
/// How long a file's keyed address lasts, renewed by each check-in.
pub const KEY_LASTS_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a download stays playable on its device without a check-in.
pub const KEPT_ON_DEVICE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Devices an account may name at most.
pub const DEVICES_AT_MOST: i64 = 64;
/// A device's name, in characters, at most.
pub const NAME_AT_MOST: usize = 80;
/// Text subtitle tracks made beside a file, at most.
pub const SUBTITLES_AT_MOST: usize = 32;
/// Reports of what was watched offline in one request, at most.
pub const PLAYED_AT_MOST: usize = 500;
/// A profile's downloads listed, at most: the newest.
const LISTED_AT_MOST: i64 = 1000;
/// Downloads in Activity's queue, at most: the oldest asked.
const ACTIVITY_AT_MOST: i64 = 2000;
/// Keys a download's file stays open at, given at its last check-ins,
/// besides the newest: more than a device checks in while it fetches.
const KEYS_KEPT: i64 = 31;
/// A key's length: 32 random bytes in hex, as [`Playback`]'s keys.
const KEY_LENGTH: usize = 64;
/// Changes told before a slow listener misses some.
const CHANGES_KEPT: usize = 256;

/// A size from the ladder (playback.md#several-sizes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    P1080,
    P720,
    P540,
    P360,
}

impl Size {
    /// Largest first.
    pub const LADDER: [Size; 4] = [Size::P1080, Size::P720, Size::P540, Size::P360];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P540 => "540p",
            Self::P360 => "360p",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::LADDER.into_iter().find(|s| s.as_str() == name)
    }

    /// Its lines, as a 16:9 picture's.
    pub fn lines(self) -> u32 {
        match self {
            Self::P1080 => 1080,
            Self::P720 => 720,
            Self::P540 => 540,
            Self::P360 => 360,
        }
    }

    pub fn width(self) -> u32 {
        u32::try_from(crate::quality::box_width(i64::from(self.lines()))).unwrap_or(u32::MAX)
    }

    /// The video's bitrate, in kbit/s: the ladder's for its size.
    pub fn kbps(self) -> u32 {
        transcoder_api::default_video_kbps(i64::from(self.width()), i64::from(self.lines()))
    }

    /// This size, or the largest smaller one that isn't bigger than a
    /// video `width`×`height` (its lines counted as a 16:9 picture's): a
    /// download is never bigger than its copy. The smallest when none
    /// fits.
    pub fn within(self, width: Option<i64>, height: Option<i64>) -> Self {
        let (Some(width), Some(height)) = (width, height) else { return self };
        let lines = height.max(width * 9 / 16);
        Self::LADDER
            .into_iter()
            .filter(|s| s.lines() <= self.lines())
            .find(|s| i64::from(s.lines()) <= lines)
            .unwrap_or(Self::P360)
    }
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// Its conversion hasn't started.
    Queued,
    Converting,
    /// The file is in `conversions/`, for its device to collect.
    Ready,
    /// A device is fetching it: from its first chunk until it reports the
    /// file whole.
    Collecting,
    /// Its device has the whole file, checked.
    OnDevice,
    /// Its device let it go, or its time there ran out.
    Expired,
    /// Its file went before its device collected it: made again when the
    /// device next checks in.
    Waiting,
    /// See [`Download::error`].
    Failed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Converting => "converting",
            Self::Ready => "ready",
            Self::Collecting => "collecting",
            Self::OnDevice => "on_device",
            Self::Expired => "expired",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        [
            Self::Queued,
            Self::Converting,
            Self::Ready,
            Self::Collecting,
            Self::OnDevice,
            Self::Expired,
            Self::Waiting,
            Self::Failed,
        ]
        .into_iter()
        .find(|s| s.as_str() == name)
    }

    /// Whether it holds something on the server: counted against
    /// [`PER_PROFILE`], and keeping its file.
    pub fn holds(self) -> bool {
        matches!(self, Self::Queued | Self::Converting | Self::Ready | Self::Collecting | Self::Waiting)
    }
}

/// Why a download failed.
pub mod why {
    /// The conversion failed.
    pub const CONVERSION: &str = "conversion";
    /// The copy went.
    pub const COPY_GONE: &str = "copy_gone";
    /// The profile may no longer see the work, or download.
    pub const NOT_ALLOWED: &str = "not_allowed";
    /// Its device couldn't collect it.
    pub const DEVICE: &str = "device";
}

/// The device a download is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Device(Uuid),
    /// Any of the account's devices: the first to check in collects it.
    Any,
}

/// A request for downloads.
#[derive(Debug, Clone)]
pub struct Ask {
    /// A work, or a season's or a playlist's, one download each.
    pub works: Vec<Uuid>,
    /// The copy, for one work; left out, the newest the server offers.
    pub copy: Option<Uuid>,
    pub size: Size,
    /// The audio track's language; left out, the copy's default track.
    pub audio: Option<String>,
    /// Subtitles' languages: a text track beside the file as WebVTT, a
    /// picture one burned in (the first asked for).
    pub subtitles: Vec<String>,
    pub device: Target,
}

/// Who asks, and what they may reach.
#[derive(Debug, Clone)]
pub struct Asker {
    pub account: Uuid,
    pub profile: Uuid,
    pub access: Access,
    /// The profile's limits allow downloads and conversion.
    pub allowed: bool,
}

/// A download, as the profile's list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub id: Uuid,
    pub work: Uuid,
    pub title: String,
    pub copy: Uuid,
    /// The device it's for; `None` for any of the account's.
    pub device: Option<Uuid>,
    /// For any: the device that took it.
    pub collector: Option<Uuid>,
    pub size: Size,
    pub state: State,
    /// Of its conversion, 0 to 1, while converting.
    pub progress: Option<f64>,
    /// The file's size, once ready.
    pub bytes: Option<u64>,
    /// Why it failed ([`why`]).
    pub error: Option<String>,
    /// Its device is to remove it at its next check-in.
    pub removing: bool,
    pub asked: i64,
    pub ready: Option<i64>,
    pub collected: Option<i64>,
}

/// A download in the queue, as Activity lists it for administrators.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    pub id: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub title: String,
    /// For an episode, its show's title.
    pub show: Option<String>,
    /// The device it's for, or that took it, with its name; `None` for any
    /// of the account's, not yet taken.
    pub device: Option<(Uuid, String)>,
    pub size: Size,
    pub state: State,
    /// Of its conversion, 0 to 1, while converting.
    pub progress: Option<f64>,
    /// The file's size, once ready.
    pub bytes: Option<u64>,
    /// How far its device has fetched, while collecting.
    pub fetched: Option<u64>,
    pub asked: i64,
    pub ready: Option<i64>,
}

/// A device of the account's that keeps downloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: Uuid,
    pub name: String,
    pub seen: i64,
}

/// What a device does with a download, as its check-in says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Fetch the file ([`Collect`]).
    Collect,
    /// Not ready yet.
    Wait,
    /// Keep it: renewed until [`CheckIn::keep_until`].
    Keep,
    /// Remove it from the device, and report it removed.
    Remove,
    /// Nothing: it failed or ended, and is listed only.
    None,
}

/// A file to collect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collect {
    /// The keyed address's key: give it to [`Downloads::by_key`].
    pub key: String,
    pub key_expires: i64,
    pub bytes: u64,
    pub chunk_bytes: u64,
    /// Each chunk's SHA-256, in hex.
    pub chunks: Vec<String>,
    /// The text subtitles beside it asked for, by track, with their
    /// languages.
    pub subtitles: Vec<(i64, Option<String>)>,
}

/// One download at a check-in.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedIn {
    pub download: Download,
    pub action: Action,
    pub collect: Option<Collect>,
}

/// A device's check-in.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckIn {
    pub downloads: Vec<CheckedIn>,
    /// What's on the device stays playable until this, unless a later
    /// check-in renews it.
    pub keep_until: i64,
}

/// What a device says of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reported {
    /// It has the whole file, checked.
    OnDevice,
    /// It removed it, as asked or as the person did.
    Removed,
    /// Its time on the device ran out, or the browser cleared it.
    Expired,
    /// It couldn't collect it.
    Failed,
}

/// A download reached by its key, for its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    pub id: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub title: String,
    pub size: Size,
    /// The MP4.
    pub path: PathBuf,
    pub bytes: u64,
    /// The text subtitles beside it asked for, by track.
    pub subtitles: Vec<i64>,
    file: Uuid,
    /// Its device has fetched from it before.
    collecting: bool,
}

impl Keyed {
    /// A text subtitle track's WebVTT, when it's one the download asked for.
    pub fn subtitle_path(&self, downloads: &Downloads, track: i64) -> Option<PathBuf> {
        self.subtitles.contains(&track).then(|| downloads.subtitle_path(self.file, track))
    }
}

/// What a device played offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayedOffline {
    pub work: Uuid,
    pub copy: Uuid,
    /// Where it got to, in milliseconds.
    pub position: i64,
    /// How long it played, in milliseconds.
    pub played: i64,
    /// When, in milliseconds since 1970.
    pub at: i64,
}

/// What one device has waiting for it of one profile's downloads
/// ([`Downloads::waiting_on_devices`]). Times are milliseconds since 1970.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub account: Uuid,
    pub profile: Uuid,
    pub device: Uuid,
    /// As the person sees it: "iPhone, Safari".
    pub name: String,
    /// Its last check-in.
    pub seen: i64,
    /// When each ready download became ready.
    pub ready: Vec<i64>,
    /// Their files' sizes together.
    pub ready_bytes: u64,
    /// How many are queued or converting.
    pub converting: usize,
    /// When each download being collected last had a chunk fetched.
    pub collecting: Vec<i64>,
    /// When each failed on the server, and why (`conversion`, `copy_gone`).
    pub failed: Vec<(i64, String)>,
}

/// A change to a profile's downloads, for the event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub profile: Uuid,
    pub downloads: Vec<Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// No such download, work or device, or not the profile's to reach.
    #[error("not found")]
    NotFound,
    /// No works, or more than [`ASK_AT_MOST`].
    #[error("between one and {ASK_AT_MOST} works")]
    Works,
    /// A copy was named for several works.
    #[error("a copy is of one work")]
    CopyOfOne,
    /// A device's name is empty or too long.
    #[error("a device's name is 1 to {NAME_AT_MOST} characters")]
    DeviceName,
    /// The work has no copy that's converted for download: why.
    #[error("no copy is offered for download: {0}")]
    NotOffered(&'static str),
    /// The profile has [`PER_PROFILE`] waiting or kept on the server.
    #[error("the profile has as many downloads as it may")]
    LimitReached,
    /// The account has [`DEVICES_AT_MOST`] devices.
    #[error("the account has as many devices as it may")]
    TooManyDevices,
    /// A report out of turn: the download isn't where it would be.
    #[error("not now")]
    NotNow,
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
}

impl From<sqlx::Error> for DownloadError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// Converted downloads and their queue. Cheap to clone.
#[derive(Clone)]
pub struct Downloads {
    inner: Arc<Inner>,
}

struct Inner {
    playback: Playback,
    /// `conversions/` in the data folder.
    folder: PathBuf,
    jobs: OnceLock<Jobs>,
    changes: broadcast::Sender<Changed>,
}

/// A file's row, as finding one for a download needs it.
struct FilePlan {
    copy: Uuid,
    size: Size,
    audio: i64,
    burned: i64,
    subtitles: Vec<i64>,
}

impl Downloads {
    /// Downloads made with `playback`'s database, catalog and transcoder,
    /// their files kept in `folder` (`conversions/`).
    pub fn new(playback: Playback, folder: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                playback,
                folder,
                jobs: OnceLock::new(),
                changes: broadcast::channel(CHANGES_KEPT).0,
            }),
        }
    }

    /// The queue conversions run in. Until it's set, downloads are kept
    /// but none is converted.
    pub fn set_jobs(&self, jobs: Jobs) {
        let _ = self.inner.jobs.set(jobs);
    }

    /// The handler of [`DOWNLOADS`] jobs.
    pub fn handler(&self) -> Arc<dyn jobs::Handler> {
        Arc::new(convert::Converter(self.clone()))
    }

    /// Each change to a profile's downloads, from now on.
    pub fn changes(&self) -> broadcast::Receiver<Changed> {
        self.inner.changes.subscribe()
    }

    fn changed(&self, profile: Uuid, downloads: Vec<Uuid>) {
        if !downloads.is_empty() {
            let _ = self.inner.changes.send(Changed { profile, downloads });
        }
    }

    fn db(&self) -> &db::Db {
        self.inner.playback.db()
    }

    fn now(&self) -> i64 {
        self.inner.playback.wall_ms()
    }

    fn file_path(&self, file: Uuid) -> PathBuf {
        self.inner.folder.join(format!("{}.mp4", file.simple()))
    }

    fn subtitle_path(&self, file: Uuid, track: i64) -> PathBuf {
        self.inner.folder.join(format!("{}.{track}.vtt", file.simple()))
    }

    /// Queues what a stop left: each profile's next turn, and the files
    /// converting when it stopped (their jobs are kept, and this only
    /// makes sure).
    pub async fn resume(&self) -> Result<(), DbError> {
        // A file being taken when the server stopped is taken again.
        if let Ok(mut entries) = tokio::fs::read_dir(&self.inner.folder).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry.file_name().to_string_lossy().ends_with(".part")
                    && let Err(err) = tokio::fs::remove_file(entry.path()).await
                {
                    tracing::warn!("a converted download cut short can't be removed: {err}");
                }
            }
        }
        let profiles: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT DISTINCT profile_id AS "id!: Uuid" FROM downloads WHERE state = 'queued'"#)
                .fetch_all(self.db().read())
                .await?;
        for profile in profiles {
            self.queue_next(profile).await?;
        }
        if let Some(jobs) = self.inner.jobs.get() {
            // Those under way, and those holding a person's turn: their jobs
            // may have ended without them.
            let converting: Vec<Uuid> = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM download_files
                   WHERE state = 'converting' OR (state = 'queued' AND turn_of IS NOT NULL)"#
            )
            .fetch_all(self.db().read())
            .await?;
            for file in converting {
                jobs.queue(DOWNLOADS, &file.to_string(), Class::Upkeep, false).await?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Devices
    // ---------------------------------------------------------------------

    /// Says what a device of `account` is called, and whether it keeps
    /// downloads (playback.md#converted-downloads): a target only while it
    /// does.
    pub async fn set_device(&self, account: Uuid, device: Uuid, name: &str, keeps: bool) -> Result<(), DownloadError> {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(NAME_AT_MOST).collect();
        if name.is_empty() {
            return Err(DownloadError::DeviceName);
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        // A device unseen past what it keeps, with nothing asked for it, is
        // forgotten: browsers come and go (site data cleared, a private
        // window), and each is a new device.
        let forgotten = now.saturating_sub(KEPT_ON_DEVICE_MS);
        sqlx::query!(
            "DELETE FROM download_devices WHERE account_id = ?1 AND id <> ?2 AND seen < ?3
                 AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = ?1
                     AND (d.device_id = download_devices.id OR d.collector = download_devices.id)
                     AND d.state IN ('queued', 'converting', 'ready', 'collecting', 'waiting', 'on_device'))",
            account,
            device,
            forgotten
        )
        .execute(&mut *tx)
        .await?;
        let known = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM download_devices WHERE account_id = ?1 AND id <> ?2"#,
            account,
            device
        )
        .fetch_one(&mut *tx)
        .await?;
        if known >= DEVICES_AT_MOST {
            return Err(DownloadError::TooManyDevices);
        }
        sqlx::query!(
            "INSERT INTO download_devices (account_id, id, name, keeps, seen) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, keeps = excluded.keeps,
                 seen = excluded.seen",
            account,
            device,
            name,
            keeps,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The account's devices that keep downloads, the last seen first.
    pub async fn devices(&self, account: Uuid) -> Result<Vec<Device>, DbError> {
        Ok(sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name, seen FROM download_devices
               WHERE account_id = ?1 AND keeps = 1 ORDER BY seen DESC, id"#,
            account
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .map(|r| Device { id: r.id, name: r.name, seen: r.seen })
        .collect())
    }

    async fn device_keeps(&self, account: Uuid, device: Uuid) -> Result<Option<bool>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT keeps AS "keeps!: bool" FROM download_devices WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
    }

    // ---------------------------------------------------------------------
    // Asking, listing, cancelling
    // ---------------------------------------------------------------------

    /// Asks for downloads, one per work, all or none: the profile's
    /// limits, its access to each work, and [`PER_PROFILE`] are checked
    /// first. Each takes the file made for the same already, or waits on
    /// its conversion; the first's conversion is Waiting.
    pub async fn ask(&self, asker: &Asker, ask: Ask) -> Result<Vec<Download>, DownloadError> {
        if !asker.allowed {
            return Err(DownloadError::NotFound);
        }
        let mut seen = HashSet::new();
        let works: Vec<Uuid> = ask.works.iter().copied().filter(|w| seen.insert(*w)).collect();
        if works.is_empty() || works.len() > ASK_AT_MOST {
            return Err(DownloadError::Works);
        }
        if ask.copy.is_some() && works.len() != 1 {
            return Err(DownloadError::CopyOfOne);
        }
        let device = match ask.device {
            Target::Device(device) => match self.device_keeps(asker.account, device).await? {
                Some(true) => Some(device),
                _ => return Err(DownloadError::NotFound),
            },
            Target::Any => None,
        };
        // Checked again below, where it counts: here, before the work.
        if self.held(asker.profile).await?.saturating_add(works.len()) > PER_PROFILE {
            return Err(DownloadError::LimitReached);
        }
        let catalog = self.inner.playback.catalog();
        let mut plans = Vec::with_capacity(works.len());
        for work in &works {
            let found = catalog.work_to_play(&asker.access, *work).await?.ok_or(DownloadError::NotFound)?;
            let addressed = self.at_an_address(&found).await?;
            plans.push((found.id, plan(&found, ask.copy, &ask, &addressed)?));
        }
        let now = self.now();
        let mut made = Vec::with_capacity(plans.len());
        let mut first_file = None;
        let mut tx = self.db().write().await?;
        // Two asks at once each counted before the other's were made.
        if held_in(&mut tx, asker.profile).await?.saturating_add(works.len()) > PER_PROFILE {
            return Err(DownloadError::LimitReached);
        }
        for (n, (work, plan)) in plans.iter().enumerate() {
            let (file, state) = find_or_make_file(&mut tx, self.inner.playback.context(), plan, now).await?;
            let id = self.inner.playback.context().new_id();
            let (size, state_name, subtitles) = (plan.size.as_str(), state.as_str(), json(&plan.subtitles));
            let ready = (state == State::Ready).then_some(now);
            sqlx::query!(
                "INSERT INTO downloads (id, account_id, profile_id, device_id, work_id, copy_id, size, audio, burned,
                     subtitles, file_id, state, asked, ready)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                id,
                asker.account,
                asker.profile,
                device,
                work,
                plan.copy,
                size,
                plan.audio,
                plan.burned,
                subtitles,
                file,
                state_name,
                now,
                ready
            )
            .execute(&mut *tx)
            .await?;
            if n == 0 && state != State::Ready {
                first_file = Some(file);
            }
            made.push(id);
        }
        tx.commit().await?;
        if let (Some(file), Some(jobs)) = (first_file, self.inner.jobs.get()) {
            jobs.queue(DOWNLOADS, &file.to_string(), Class::Waiting, true).await?;
        }
        self.queue_next(asker.profile).await?;
        self.changed(asker.profile, made.clone());
        let listed = self.list(asker.profile).await?;
        Ok(listed.into_iter().filter(|d| made.contains(&d.id)).collect())
    }

    /// A work's copies at an address (a `.strm` file's): not offered.
    async fn at_an_address(&self, work: &WorkToPlay) -> Result<HashSet<Uuid>, DbError> {
        let mut addressed = HashSet::new();
        for copy in &work.copies {
            let at = sqlx::query_scalar!(
                r#"SELECT 1 AS "x!: i64" FROM copy_parts p JOIN files f ON f.id = p.file_id
                   WHERE p.copy_id = ?1 AND f.strm_address IS NOT NULL LIMIT 1"#,
                copy.id
            )
            .fetch_optional(self.db().read())
            .await?;
            if at.is_some() {
                addressed.insert(copy.id);
            }
        }
        Ok(addressed)
    }

    /// How many of `profile`'s downloads hold something on the server.
    async fn held(&self, profile: Uuid) -> Result<usize, DbError> {
        let mut read = self.db().read().acquire().await?;
        held_in(&mut read, profile).await
    }

    /// `profile`'s downloads, the latest asked first.
    pub async fn list(&self, profile: Uuid) -> Result<Vec<Download>, DbError> {
        self.listed(profile, LISTED_AT_MOST).await
    }

    /// `profile`'s latest `most` downloads, the latest asked first.
    async fn listed(&self, profile: Uuid, most: i64) -> Result<Vec<Download>, DbError> {
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.work_id AS "work!: Uuid", IFNULL(w.title, '') AS "title!: String",
                      d.copy_id AS "copy!: Uuid", d.device_id AS "device?: Uuid", d.collector AS "collector?: Uuid",
                      d.size, d.state, d.error, d.remove AS "remove!: bool", d.asked, d.ready, d.collected,
                      f.progress AS "progress?: f64", IFNULL(f.bytes, d.bytes) AS "bytes?: i64"
               FROM downloads d
               LEFT JOIN works w ON w.id = d.work_id
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.profile_id = ?1
               ORDER BY d.asked DESC, d.id DESC
               LIMIT ?2"#,
            profile,
            most
        )
        .fetch_all(self.db().read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let state = State::of(&r.state)?;
                Some(Download {
                    id: r.id,
                    work: r.work,
                    title: r.title,
                    copy: r.copy,
                    device: r.device,
                    collector: r.collector,
                    size: Size::of(&r.size)?,
                    state,
                    progress: (state == State::Converting).then_some(r.progress).flatten(),
                    bytes: r.bytes.and_then(|b| u64::try_from(b).ok()).filter(|_| state != State::Waiting),
                    error: r.error,
                    removing: r.remove,
                    asked: r.asked,
                    ready: r.ready,
                    collected: r.collected,
                })
            })
            .collect())
    }

    /// The queue, for Activity: every download that holds something on
    /// the server (queued, converting, ready, collecting or waiting), of
    /// `profiles`, the oldest asked first, 2,000 at most.
    pub async fn queue(&self, profiles: &[Uuid]) -> Result<Vec<Queued>, DbError> {
        let profiles = serde_json::Value::Array(
            profiles.iter().map(|id| serde_json::Value::String(id.simple().to_string())).collect(),
        )
        .to_string();
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.profile_id AS "profile!: Uuid", d.work_id AS "work!: Uuid",
                      IFNULL(w.title, '') AS "title!: String", r.title AS "show?: String",
                      d.size, d.state, d.asked, d.ready, d.fetched_to, v.id AS "device?: Uuid", v.name AS "device_name?: String",
                      f.progress AS "progress?: f64", f.bytes AS "bytes?: i64"
               FROM downloads d
               LEFT JOIN works w ON w.id = d.work_id
               LEFT JOIN works r ON r.id = w.root_id AND w.kind = 'episode'
               LEFT JOIN download_files f ON f.id = d.file_id
               LEFT JOIN download_devices v ON v.account_id = d.account_id AND v.id = IFNULL(d.device_id, d.collector)
               WHERE d.state IN ('queued', 'converting', 'ready', 'collecting', 'waiting')
                 AND d.profile_id IN (SELECT unhex(value) FROM json_each(?1))
               ORDER BY d.asked, d.id
               LIMIT ?2"#,
            profiles,
            ACTIVITY_AT_MOST
        )
        .fetch_all(self.db().read())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let state = State::of(&r.state)?;
                Some(Queued {
                    id: r.id,
                    profile: r.profile,
                    work: r.work,
                    title: r.title,
                    show: r.show,
                    device: r.device.zip(r.device_name),
                    size: Size::of(&r.size)?,
                    state,
                    progress: (state == State::Converting).then_some(r.progress).flatten(),
                    // A waiting download has no file.
                    bytes: r.bytes.and_then(|b| u64::try_from(b).ok()),
                    fetched: (state == State::Collecting).then(|| u64::try_from(r.fetched_to).unwrap_or(0)),
                    asked: r.asked,
                    ready: r.ready,
                })
            })
            .collect())
    }

    /// Cancels one of `profile`'s downloads; one on a device, or being
    /// collected, is removed from it at its next check-in.
    pub async fn cancel(&self, profile: Uuid, download: Uuid) -> Result<(), DownloadError> {
        let forgotten = self.now().saturating_sub(KEPT_ON_DEVICE_MS);
        let mut tx = self.db().write().await?;
        let row = sqlx::query!(
            r#"SELECT d.state, d.file_id AS "file?: Uuid", d.remove AS "remove!: bool",
                      -- Its device may yet check in, and be told to remove it.
                      EXISTS (SELECT 1 FROM download_devices v
                          WHERE v.account_id = d.account_id AND v.id = IFNULL(d.device_id, d.collector)
                            AND v.seen >= ?3) AS "live!: bool"
               FROM downloads d WHERE d.id = ?1 AND d.profile_id = ?2"#,
            download,
            profile,
            forgotten
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        match State::of(&row.state) {
            Some(State::OnDevice | State::Collecting) if row.live => {
                sqlx::query!("UPDATE downloads SET remove = 1 WHERE id = ?1", download).execute(&mut *tx).await?;
                forget_keys(&mut tx, download).await?;
            }
            // Its device is still to be told to remove it.
            _ if row.remove && row.live => {}
            _ => {
                sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        if let Some(file) = row.file {
            self.release(file).await?;
        }
        self.changed(profile, vec![download]);
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Turns and files
    // ---------------------------------------------------------------------

    /// Queues `profile`'s next conversion as Upkeep, unless one holds its
    /// turn already: each person has one in line at a time, queued as the
    /// last ended, so people take turns, oldest asked first.
    async fn queue_next(&self, profile: Uuid) -> Result<(), DbError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(()) };
        let mut tx = self.db().write().await?;
        let holding = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM download_files WHERE turn_of = ?1 AND state IN ('queued', 'converting')
               LIMIT 1"#,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?;
        if holding.is_some() {
            return Ok(());
        }
        let next = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM downloads d JOIN download_files f ON f.id = d.file_id
               WHERE d.profile_id = ?1 AND d.state = 'queued' AND f.state = 'queued' AND f.turn_of IS NULL
               ORDER BY d.asked, d.id LIMIT 1"#,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(file) = next else { return Ok(()) };
        sqlx::query!("UPDATE download_files SET turn_of = ?1 WHERE id = ?2", profile, file).execute(&mut *tx).await?;
        tx.commit().await?;
        jobs.queue(DOWNLOADS, &file.to_string(), Class::Upkeep, false).await
    }

    /// Whether a download still needs `file`: one that isn't yet on its
    /// device or ended.
    async fn needed(&self, file: Uuid) -> Result<bool, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM downloads
               WHERE file_id = ?1 AND state IN ('queued', 'converting', 'ready', 'collecting', 'waiting') LIMIT 1"#,
            file
        )
        .fetch_optional(self.db().read())
        .await?
        .is_some())
    }

    /// Lets `file` go once no download needs it: its row, and what's in
    /// `conversions/`. A conversion under way sees it gone, and stops.
    /// Whether it went.
    async fn release(&self, file: Uuid) -> Result<bool, DbError> {
        let mut tx = self.db().write().await?;
        let gone = sqlx::query!(
            r#"DELETE FROM download_files WHERE id = ?1 AND NOT EXISTS (
                   SELECT 1 FROM downloads WHERE file_id = ?1
                       AND state IN ('queued', 'converting', 'ready', 'collecting', 'waiting'))
               RETURNING subtitles, turn_of AS "turn_of?: Uuid""#,
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let Some(gone) = gone else { return Ok(false) };
        self.remove_files(file, &parse_tracks(&gone.subtitles)).await;
        // It held its person's turn: their next is queued.
        if let Some(profile) = gone.turn_of {
            self.queue_next(profile).await?;
        }
        Ok(true)
    }

    async fn remove_files(&self, file: Uuid, subtitles: &[i64]) {
        let mut paths = vec![self.file_path(file)];
        paths.extend(subtitles.iter().map(|t| self.subtitle_path(file, *t)));
        for path in paths {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::warn!(%file, "a converted download's file can't be removed: {err}"),
            }
        }
    }

    // ---------------------------------------------------------------------
    // Collecting
    // ---------------------------------------------------------------------

    /// A device's check-in for `profile`'s downloads: what to collect,
    /// wait for, keep or remove. Downloads the profile may no longer reach
    /// (`allowed` false: its limits allow no downloads; or a work it
    /// doesn't see) fail, and any on the device are to be removed.
    pub async fn check_in(
        &self,
        account: Uuid,
        profile: Uuid,
        device: Uuid,
        access: &Access,
        allowed: bool,
    ) -> Result<CheckIn, DownloadError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let keeps = sqlx::query_scalar!(
            r#"UPDATE download_devices SET seen = ?3 WHERE account_id = ?1 AND id = ?2
               RETURNING keeps AS "keeps!: bool""#,
            account,
            device,
            now
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        tx.commit().await?;
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.work_id AS "work!: Uuid", d.state, d.remove AS "remove!: bool",
                      d.collector AS "collector?: Uuid", d.device_id AS "device?: Uuid", d.file_id AS "file?: Uuid",
                      d.subtitles AS "asked_subtitles!: String", d.collected, d.copy_id AS "copy!: Uuid",
                      f.state AS "file_state?: String", f.bytes AS "bytes?: i64", f.chunks AS "chunks?: String",
                      f.subtitles AS "file_subtitles?: String", f.copy_id AS "file_copy?: Uuid"
               FROM downloads d LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.profile_id = ?1 AND d.account_id = ?2 AND d.state <> 'expired'
                 AND (d.device_id = ?3
                      -- For any device: only one that keeps downloads takes it.
                      OR (d.device_id IS NULL AND (d.collector = ?3 OR (d.collector IS NULL AND ?4))))
               ORDER BY d.asked, d.id"#,
            profile,
            account,
            device,
            keeps
        )
        .fetch_all(self.db().read())
        .await?;
        let works: Vec<Uuid> = rows.iter().map(|r| r.work).collect();
        let copies: Vec<Uuid> = rows.iter().map(|r| r.copy).collect();
        let catalog = self.inner.playback.catalog();
        let sees = catalog.sees_all(access, &works).await?;
        let out_of_reach = catalog.copies_out_of_reach(access, &copies, false).await?;
        let order: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
        let mut actions: HashMap<Uuid, (Action, Option<Collect>)> = HashMap::new();
        let mut released = Vec::new();
        let mut changed = Vec::new();
        let mut requeue = false;
        let mut kept = Vec::new();
        let mut languages: HashMap<Uuid, HashMap<i64, Option<String>>> = HashMap::new();
        for row in rows {
            let Some(state) = State::of(&row.state) else { continue };
            let lost = !allowed || !sees.contains(&row.work) || out_of_reach.contains(&row.copy);
            let action = if lost && state != State::Failed {
                // On the device, or on its way there: it's to go.
                let remove = matches!(state, State::OnDevice | State::Collecting);
                self.fail(row.id, why::NOT_ALLOWED, remove).await?;
                released.extend(row.file);
                changed.push(row.id);
                if remove { Action::Remove } else { Action::None }
            } else if row.remove {
                Action::Remove
            } else {
                match state {
                    State::Queued | State::Converting => Action::Wait,
                    State::Waiting => {
                        // Its device is back: made again.
                        self.make_again(row.id).await?;
                        requeue = true;
                        changed.push(row.id);
                        Action::Wait
                    }
                    State::Ready | State::Collecting => {
                        // Another of the account's devices took it first.
                        if row.device.is_none() && !self.claim(row.id, device).await? {
                            continue;
                        }
                        let file = row.file.filter(|_| row.file_state.as_deref() == Some("ready"));
                        match (file, row.bytes.and_then(|b| u64::try_from(b).ok())) {
                            (Some(_), Some(bytes)) => {
                                let key = self.new_key(row.id, now).await?;
                                let asked = parse_tracks(&row.asked_subtitles);
                                let made = parse_tracks(row.file_subtitles.as_deref().unwrap_or("[]"));
                                let languages = match row.file_copy {
                                    Some(copy) if !asked.is_empty() => match languages.entry(copy) {
                                        Entry::Occupied(known) => known.into_mut(),
                                        Entry::Vacant(new) => new.insert(self.subtitle_languages(copy).await),
                                    },
                                    _ => &HashMap::new(),
                                };
                                let collect = Collect {
                                    key,
                                    key_expires: now.saturating_add(KEY_LASTS_MS),
                                    bytes,
                                    chunk_bytes: CHUNK_BYTES,
                                    chunks: row.chunks.as_deref().map(parse_hashes).unwrap_or_default(),
                                    subtitles: asked
                                        .into_iter()
                                        .filter(|t| made.contains(t))
                                        .map(|t| (t, languages.get(&t).cloned().flatten()))
                                        .collect(),
                                };
                                actions.insert(row.id, (Action::Collect, Some(collect)));
                                continue;
                            }
                            _ => Action::Wait,
                        }
                    }
                    State::OnDevice => {
                        kept.push(row.id);
                        Action::Keep
                    }
                    State::Expired | State::Failed => Action::None,
                }
            };
            actions.insert(row.id, (action, None));
        }
        if !kept.is_empty() {
            let mut tx = self.db().write().await?;
            for id in kept {
                sqlx::query!("UPDATE downloads SET seen = ?2 WHERE id = ?1", id, now).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        for file in released {
            self.release(file).await?;
        }
        if requeue {
            self.queue_next(profile).await?;
        }
        self.changed(profile, changed);
        // Every one, the oldest asked first, as they're to be collected.
        let mut listed: HashMap<Uuid, Download> =
            self.listed(profile, i64::MAX).await?.into_iter().map(|d| (d.id, d)).collect();
        let downloads = order
            .into_iter()
            .filter_map(|id| {
                let download = listed.remove(&id)?;
                let (action, collect) = actions.remove(&id)?;
                Some(CheckedIn { download, action, collect })
            })
            .collect();
        Ok(CheckIn { downloads, keep_until: now.saturating_add(KEPT_ON_DEVICE_MS) })
    }

    /// The languages of a copy's subtitle tracks, by index, from its probe.
    async fn subtitle_languages(&self, copy: Uuid) -> HashMap<i64, Option<String>> {
        let probe = sqlx::query_scalar!(
            r#"SELECT f.probe AS "probe!: String" FROM copy_parts p JOIN files f ON f.id = p.file_id
               WHERE p.copy_id = ?1 AND f.probe IS NOT NULL ORDER BY p.position LIMIT 1"#,
            copy
        )
        .fetch_optional(self.db().read())
        .await;
        let Ok(Some(probe)) = probe else { return HashMap::new() };
        let Ok(media) = serde_json::from_str::<MediaInfo>(&probe) else { return HashMap::new() };
        crate::subtitles::tracks(&media).map(|s| (s.index, crate::subtitles::language(s))).collect()
    }

    /// Takes a download for "any of my devices" for `device`, unless
    /// another took it first.
    async fn claim(&self, download: Uuid, device: Uuid) -> Result<bool, DbError> {
        let mut tx = self.db().write().await?;
        let taken = sqlx::query!(
            "UPDATE downloads SET collector = ?2 WHERE id = ?1 AND (collector IS NULL OR collector = ?2)",
            download,
            device
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(taken > 0)
    }

    /// A new key for a download's file, lasting [`KEY_LASTS_MS`]; the
    /// newest [`KEYS_KEPT`] given before stay good as they were, so a fetch
    /// under way goes on, and the rest go.
    async fn new_key(&self, download: Uuid, now: i64) -> Result<String, DbError> {
        let key = self.inner.playback.new_key();
        let hash = key_hash(&key);
        let expires = now.saturating_add(KEY_LASTS_MS);
        let mut tx = self.db().write().await?;
        // The last few given stay good, so a fetch under way goes on; the
        // rest go.
        sqlx::query!(
            "DELETE FROM download_keys WHERE download_id = ?1 AND (expires <= ?2 OR hash NOT IN (
                 SELECT hash FROM download_keys WHERE download_id = ?1 ORDER BY expires DESC LIMIT ?3))",
            download,
            now,
            KEYS_KEPT
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO download_keys (hash, download_id, expires) VALUES (?1, ?2, ?3)",
            hash,
            download,
            expires
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(key)
    }

    /// The download a key opens, while it lasts, with its file ready and
    /// its account enabled. Access isn't checked here: the caller checks
    /// the profile's, and [`Downloads::refuse`]s it.
    pub async fn by_key(&self, key: &str) -> Result<Option<Keyed>, DbError> {
        if key.len() != KEY_LENGTH || !key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return Ok(None);
        }
        let hash = key_hash(key);
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.profile_id AS "profile!: Uuid", d.work_id AS "work!: Uuid",
                      IFNULL(w.title, '') AS "title!: String", d.size, d.subtitles, d.state,
                      d.copy_id AS "copy!: Uuid",
                      f.id AS "file!: Uuid", f.bytes AS "bytes!: i64", f.subtitles AS "made!: String"
               FROM download_keys k
               JOIN downloads d ON d.id = k.download_id
               JOIN download_files f ON f.id = d.file_id
               JOIN accounts a ON a.id = d.account_id
               LEFT JOIN works w ON w.id = d.work_id
               WHERE k.hash = ?1 AND k.expires > ?2 AND a.disabled = 0 AND f.state = 'ready' AND f.bytes IS NOT NULL
                 AND d.state IN ('ready', 'collecting') AND d.remove = 0"#,
            hash,
            now
        )
        .fetch_optional(self.db().read())
        .await?;
        Ok(row.and_then(|r| {
            let made = parse_tracks(&r.made);
            Some(Keyed {
                id: r.id,
                profile: r.profile,
                work: r.work,
                copy: r.copy,
                title: r.title,
                size: Size::of(&r.size)?,
                path: self.file_path(r.file),
                bytes: u64::try_from(r.bytes).ok()?,
                subtitles: parse_tracks(&r.subtitles).into_iter().filter(|t| made.contains(t)).collect(),
                file: r.file,
                collecting: r.state == "collecting",
            })
        }))
    }

    /// A device asked for a download's file up to byte `to`: it's
    /// `collecting`, with when it last asked and how far it has got, which
    /// tell a collection that stalled.
    pub async fn fetching(&self, keyed: &Keyed, to: u64) -> Result<(), DbError> {
        let now = self.now();
        let to = i64::try_from(to).unwrap_or(i64::MAX);
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE downloads SET state = 'collecting', fetched = ?2, fetched_to = MAX(fetched_to, ?3)
             WHERE id = ?1 AND state IN ('ready', 'collecting')",
            keyed.id,
            now,
            to
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if !keyed.collecting {
            self.changed(keyed.profile, vec![keyed.id]);
        }
        Ok(())
    }

    /// The profile may no longer reach a download it's fetching: it fails,
    /// and its device removes what it has at its next check-in.
    pub async fn refuse(&self, keyed: &Keyed) -> Result<(), DbError> {
        self.fail(keyed.id, why::NOT_ALLOWED, true).await?;
        self.release(keyed.file).await?;
        self.changed(keyed.profile, vec![keyed.id]);
        Ok(())
    }

    /// Fails a download, its keys gone; `remove` asks its device to remove
    /// what it has.
    async fn fail(&self, download: Uuid, why: &str, remove: bool) -> Result<(), DbError> {
        let mut tx = self.db().write().await?;
        failed(&mut tx, download, why, remove, self.now()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A `waiting` download whose device is back: its file is found or
    /// made again, and it's `queued` (or `ready`, when another download
    /// made the same meanwhile).
    async fn make_again(&self, download: Uuid) -> Result<(), DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT copy_id AS "copy!: Uuid", size, audio, burned, subtitles FROM downloads
               WHERE id = ?1 AND state = 'waiting'"#,
            download
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(());
        };
        let Some(size) = Size::of(&row.size) else { return Ok(()) };
        let plan = FilePlan {
            copy: row.copy,
            size,
            audio: row.audio,
            burned: row.burned,
            subtitles: parse_tracks(&row.subtitles),
        };
        let (file, state) = find_or_make_file(&mut tx, self.inner.playback.context(), &plan, now).await?;
        let ready = (state == State::Ready).then_some(now);
        let state = state.as_str();
        sqlx::query!(
            "UPDATE downloads SET file_id = ?2, state = ?3, ready = ?4, collector = NULL WHERE id = ?1",
            download,
            file,
            state,
            ready
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// What a device says of a download of `profile`'s it has or had.
    pub async fn report(
        &self,
        profile: Uuid,
        device: Uuid,
        download: Uuid,
        reported: Reported,
    ) -> Result<(), DownloadError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let row = sqlx::query!(
            r#"SELECT state, remove AS "remove!: bool", file_id AS "file?: Uuid" FROM downloads
               WHERE id = ?1 AND profile_id = ?2 AND (device_id = ?3 OR collector = ?3)"#,
            download,
            profile,
            device
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        let state = State::of(&row.state).ok_or(DownloadError::NotFound)?;
        match reported {
            Reported::OnDevice => match state {
                State::OnDevice => {}
                State::Ready | State::Collecting if !row.remove => {
                    sqlx::query!(
                        "UPDATE downloads SET state = 'on_device', collected = ?2, seen = ?2,
                             bytes = (SELECT bytes FROM download_files WHERE id = file_id)
                         WHERE id = ?1",
                        download,
                        now
                    )
                    .execute(&mut *tx)
                    .await?;
                    forget_keys(&mut tx, download).await?;
                }
                _ => return Err(DownloadError::NotNow),
            },
            // Cancelled by the person: it goes.
            Reported::Removed | Reported::Expired if row.remove && state != State::Failed => {
                sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
            }
            Reported::Removed | Reported::Expired => {
                sqlx::query!(
                    "UPDATE downloads SET state = CASE WHEN state = 'failed' THEN 'failed' ELSE 'expired' END,
                         ended = IFNULL(ended, ?2), remove = 0
                     WHERE id = ?1",
                    download,
                    now
                )
                .execute(&mut *tx)
                .await?;
                forget_keys(&mut tx, download).await?;
            }
            Reported::Failed => {
                if state.holds() {
                    failed(&mut tx, download, why::DEVICE, false, now).await?;
                }
            }
        }
        tx.commit().await?;
        if let Some(file) = row.file {
            self.release(file).await?;
        }
        self.changed(profile, vec![download]);
        Ok(())
    }

    // ---------------------------------------------------------------------
    // What devices haven't collected, for nudges
    // ---------------------------------------------------------------------

    /// What each device has waiting for it, by profile: ready and not
    /// collected, still to be made, being collected, and failed on the
    /// server since `failed_since` (notifications.md#downloads-by-web-push).
    /// A download for any of the account's devices that none has taken is
    /// waiting for each of them that keeps downloads; once taken, for the
    /// one that took it alone.
    pub async fn waiting_on_devices(&self, failed_since: i64) -> Result<Vec<Waiting>, DbError> {
        let rows = sqlx::query!(
            r#"SELECT d.account_id AS "account!: Uuid", d.profile_id AS "profile!: Uuid", v.id AS "device!: Uuid",
                      v.name, v.seen, d.state, d.ready, d.fetched, d.ended, d.error, f.bytes AS "bytes?: i64"
               FROM downloads d
               JOIN download_devices v ON v.account_id = d.account_id
                    AND (v.id = d.device_id
                         OR (d.device_id IS NULL AND v.keeps = 1 AND (d.collector = v.id OR d.collector IS NULL)))
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.remove = 0
                 AND (d.state IN ('queued', 'converting', 'ready', 'collecting')
                      OR (d.state = 'failed' AND d.ended > ?1 AND d.error IN ('conversion', 'copy_gone')))
               ORDER BY d.profile_id, v.id"#,
            failed_since
        )
        .fetch_all(self.db().read())
        .await?;
        let mut waiting: Vec<Waiting> = Vec::new();
        for row in rows {
            let same = waiting.last().is_some_and(|w| w.profile == row.profile && w.device == row.device);
            if !same {
                waiting.push(Waiting {
                    account: row.account,
                    profile: row.profile,
                    device: row.device,
                    name: row.name,
                    seen: row.seen,
                    ready: Vec::new(),
                    ready_bytes: 0,
                    converting: 0,
                    collecting: Vec::new(),
                    failed: Vec::new(),
                });
            }
            let Some(w) = waiting.last_mut() else { continue };
            match State::of(&row.state) {
                Some(State::Queued | State::Converting) => w.converting += 1,
                Some(State::Ready) => {
                    w.ready.push(row.ready.unwrap_or(0));
                    w.ready_bytes =
                        w.ready_bytes.saturating_add(row.bytes.and_then(|b| u64::try_from(b).ok()).unwrap_or(0));
                }
                Some(State::Collecting) => w.collecting.push(row.fetched.or(row.ready).unwrap_or(0)),
                Some(State::Failed) => w.failed.push((row.ended.unwrap_or(0), row.error.unwrap_or_default())),
                _ => {}
            }
        }
        Ok(waiting)
    }

    // ---------------------------------------------------------------------
    // Progress made offline
    // ---------------------------------------------------------------------

    /// What `device` played offline for `profile`: each kept as a progress
    /// report at its time, where it's newer than what the profile has
    /// (catalog.md#peoples-data), and each that passed watched as a play
    /// in History, on that device. A work the profile no longer sees, or a
    /// copy gone, is dropped. How many were kept.
    pub async fn played_offline(
        &self,
        profile: Uuid,
        device: Uuid,
        access: &Access,
        plays: &[PlayedOffline],
    ) -> Result<usize, DownloadError> {
        let playback = &self.inner.playback;
        let catalog = playback.catalog();
        let now = self.now();
        let mut kept = 0;
        for played in plays {
            let Some(work) = catalog.work_to_play(access, played.work).await? else { continue };
            let Some(copy) = work.copies.iter().find(|c| c.id == played.copy) else { continue };
            let position = played.position.max(0);
            let at = played.at.min(now);
            let timeline = catalog.timeline_of(copy.id, None).await?;
            let credits = timeline.credits_from(copy.duration);
            let to = PlayedTo {
                profile,
                work: work.id,
                copy: copy.id,
                edition_key: copy.edition_key.clone(),
                position,
                duration: copy.duration,
                credits,
            };
            // An older report, or one sent again, is the server's already.
            if catalog.played_offline(&to, at).await?.is_none() {
                continue;
            }
            kept += 1;
            if catalog::past_watched(position, copy.duration, credits) {
                let played_ms = played.played.max(0);
                let row = PlayRow {
                    id: playback.context().new_id(),
                    profile,
                    work: work.id,
                    copy: copy.id,
                    device,
                    method: "direct",
                    started: at.saturating_sub(played_ms),
                    played: played_ms,
                    position,
                    duration: copy.duration,
                    finished: true,
                    ended: Some(at),
                    updated: now,
                };
                playback.write_play(&row).await?;
            }
        }
        Ok(kept)
    }
}

/// What a download of `work` would be made of, as `ask` asks: the copy,
/// its size within the copy's, the audio track, the subtitles beside it
/// and one burned in.
fn plan(
    work: &WorkToPlay,
    copy: Option<Uuid>,
    ask: &Ask,
    addressed: &HashSet<Uuid>,
) -> Result<FilePlan, DownloadError> {
    let copy: &CopyToPlay = match copy {
        Some(id) => work.copies.iter().find(|c| c.id == id).ok_or(DownloadError::NotFound)?,
        None => work
            .copies
            .iter()
            .find(|c| !addressed.contains(&c.id) && offered(c).is_ok())
            .or(work.copies.first())
            .ok_or(DownloadError::NotOffered("no_copy"))?,
    };
    if addressed.contains(&copy.id) {
        return Err(DownloadError::NotOffered("at_an_address"));
    }
    let media = offered(copy).map_err(DownloadError::NotOffered)?;
    let video = media.video();
    let size = ask.size.within(video.and_then(|v| v.width), video.and_then(|v| v.height));
    let wanted_audio = ask.audio.as_deref().and_then(language::normalized);
    let audios = || media.streams.iter().filter(|s| s.kind == StreamKind::Audio);
    let audio = wanted_audio
        .and_then(|wanted| {
            audios().find(|s| s.language.as_deref().and_then(language::normalized).as_deref() == Some(&*wanted))
        })
        .or_else(|| media.default_audio())
        .map_or(-1, |s| s.index);
    let mut subtitles = Vec::new();
    let mut burned = -1;
    for wanted in ask.subtitles.iter().filter_map(|l| language::normalized(l)) {
        let tracks = media.streams.iter().filter(|s| {
            s.kind == StreamKind::Subtitle
                && s.language.as_deref().and_then(language::normalized).as_deref() == Some(&*wanted)
        });
        // The full track before a forced one, in each kind.
        let mut tracks: Vec<_> = tracks.collect();
        tracks.sort_by_key(|s| s.forced);
        if let Some(text) = tracks.iter().find(|s| crate::subtitles::is_text(s)) {
            if !subtitles.contains(&text.index) && subtitles.len() < SUBTITLES_AT_MOST {
                subtitles.push(text.index);
            }
        } else if let Some(picture) = tracks.first()
            && burned < 0
        {
            burned = picture.index;
        }
    }
    Ok(FilePlan { copy: copy.id, size, audio, burned, subtitles })
}

/// How many of `profile`'s downloads hold something on the server.
async fn held_in(db: &mut sqlx::SqliteConnection, profile: Uuid) -> Result<usize, DbError> {
    let n = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM downloads
       WHERE profile_id = ?1 AND state IN ('queued', 'converting', 'ready', 'collecting', 'waiting')"#,
        profile
    )
    .fetch_one(&mut *db)
    .await?;
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// Fails a download, its keys gone; `remove` asks its device to remove
/// what it has.
async fn failed(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    download: Uuid,
    why: &str,
    remove: bool,
    now: i64,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE downloads SET state = 'failed', error = ?2, ended = ?3, remove = MAX(remove, ?4) WHERE id = ?1",
        download,
        why,
        now,
        remove
    )
    .execute(&mut **tx)
    .await?;
    forget_keys(tx, download).await
}

/// A download's keys go: its file is no longer to be fetched.
async fn forget_keys(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, download: Uuid) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM download_keys WHERE download_id = ?1", download).execute(&mut **tx).await?;
    Ok(())
}

/// A copy's probe, when it's one converted for download: one file, read
/// by the transcoder, with video. Why not otherwise.
fn offered(copy: &CopyToPlay) -> Result<MediaInfo, &'static str> {
    let [part] = copy.parts.as_slice() else { return Err("several_parts") };
    let media: MediaInfo = part.probe.as_deref().and_then(|p| serde_json::from_str(p).ok()).ok_or("not_probed")?;
    if media.video().is_none() {
        return Err("no_video");
    }
    Ok(media)
}

/// The file made for `plan`, or a new one queued: its id and state. One
/// that failed is tried again.
async fn find_or_make_file(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    context: &context::Context,
    plan: &FilePlan,
    now: i64,
) -> Result<(Uuid, State), DbError> {
    let size = plan.size.as_str();
    let found = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", state FROM download_files
           WHERE copy_id = ?1 AND size = ?2 AND audio = ?3 AND burned = ?4"#,
        plan.copy,
        size,
        plan.audio,
        plan.burned
    )
    .fetch_optional(&mut **tx)
    .await?;
    match found {
        Some(row) if row.state == "failed" => {
            sqlx::query!(
                "UPDATE download_files SET state = 'queued', error = NULL, progress = 0, turn_of = NULL
                 WHERE id = ?1",
                row.id
            )
            .execute(&mut **tx)
            .await?;
            Ok((row.id, State::Queued))
        }
        Some(row) => Ok((row.id, State::of(&row.state).unwrap_or(State::Queued))),
        None => {
            let id = context.new_id();
            sqlx::query!(
                "INSERT INTO download_files (id, copy_id, size, audio, burned, state, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6)",
                id,
                plan.copy,
                size,
                plan.audio,
                plan.burned,
                now
            )
            .execute(&mut **tx)
            .await?;
            Ok((id, State::Queued))
        }
    }
}

/// A key's SHA-256: what's stored of it.
fn key_hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

fn json(tracks: &[i64]) -> String {
    serde_json::to_string(tracks).unwrap_or_else(|_| "[]".into())
}

fn parse_tracks(text: &str) -> Vec<i64> {
    serde_json::from_str(text).unwrap_or_default()
}

fn parse_hashes(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_never_bigger_than_its_copy() {
        assert_eq!(Size::P1080.within(Some(1280), Some(720)), Size::P720);
        assert_eq!(Size::P720.within(Some(3840), Some(2160)), Size::P720, "a smaller size asked for stays");
        assert_eq!(Size::P1080.within(Some(1920), Some(800)), Size::P1080, "a wide film counts as its 16:9 lines");
        assert_eq!(Size::P540.within(Some(640), Some(480)), Size::P360);
        assert_eq!(Size::P720.within(Some(320), Some(240)), Size::P360, "the smallest when none fits");
        assert_eq!(Size::P1080.within(None, None), Size::P1080, "an unknown size is taken as asked");
    }

    #[test]
    fn sizes_and_states_read_back_as_they_are_written() {
        for size in Size::LADDER {
            assert_eq!(Size::of(size.as_str()), Some(size));
        }
        for name in ["queued", "converting", "ready", "collecting", "on_device", "expired", "waiting", "failed"] {
            assert_eq!(State::of(name).map(State::as_str), Some(name));
        }
    }

    #[test]
    fn only_a_keys_hash_is_kept() {
        let key = "ab".repeat(KEY_LENGTH / 2);
        assert_eq!(key_hash(&key).len(), 32);
        assert_ne!(key_hash(&key), key.as_bytes()[..32].to_vec());
    }
}
