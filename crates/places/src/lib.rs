//! Places for addresses ([ops.md](../../../specs/ops.md#places-for-addresses)):
//! where an address is, said beside it wherever the web client shows one.
//! The home network, a private network (Tailscale's named), or a country
//! from a list kept on the server: DB-IP's free country list, downloaded
//! each month once an administrator turns it on, or a file the
//! administrator supplies. Each address is looked up in the list when an
//! answer is made; none is sent anywhere, and no place is stored.

pub mod jobs;
pub mod list;
pub mod network;
mod store;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

use std::fmt;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use context::{Context, ms};
use db::{Db, DbError};
use futures_util::StreamExt;
use integrations::{Call, OutsideClient, OutsideError, StatusCode};
use url::Url;

pub use list::{Credit, LIST_AT_MOST, List, ListError, Maker};
pub use network::{Home, Network, Subnet};
pub use store::{Settings, Source};

/// Where DB-IP publishes its free lists.
pub const DBIP_BASE: &str = "https://download.db-ip.com/free/";
/// The largest download read: DB-IP's gzipped country list is about 5 MB.
pub const DOWNLOAD_AT_MOST: usize = 64 * 1024 * 1024;
/// How long a download may take, start to end.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// After the first failed try, the next comes in an hour…
pub const RETRY_SOON: Duration = Duration::from_secs(60 * 60);
/// …and after that, and while a month's list isn't out, once a day.
pub const RETRY_DAILY: Duration = Duration::from_secs(24 * 60 * 60);
/// A list this many months older than this one is out of date.
pub const STALE_AFTER_MONTHS: i32 = 2;
/// How often a supplied file is looked at for changes.
pub const FILE_CHECK_EVERY: Duration = Duration::from_secs(30);
/// A try due this soon counts as due: the hourly check is queued a moment
/// before the hour the last try set, and would otherwise wait an hour more.
const DUE_WITHIN: Duration = Duration::from_secs(5 * 60);
/// How long the server's own networks are kept before a request has them
/// read again.
const HOME_KEPT: Duration = Duration::from_secs(60);
/// How often [`Places::watch`] reads them again: half that, so they're never
/// a minute old, however long a read takes.
pub const HOME_READ_EVERY: Duration = Duration::from_secs(30);
/// The downloaded list's file, in the places folder.
const LIST_FILE: &str = "list.mmdb";

/// A month, as DB-IP names its lists: `2026-12`. In UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month {
    pub year: i32,
    pub month: u8,
}

impl Month {
    /// The month `ms` (since 1970) falls in, in UTC.
    pub fn of_ms(ms: i64) -> Option<Self> {
        let at =
            context::jiff::Timestamp::from_millisecond(ms).ok()?.to_zoned_datetime(context::jiff::tz::TimeZone::UTC);
        Some(Self { year: i32::from(at.year()), month: u8::try_from(at.month()).ok()? })
    }

    pub fn parse(s: &str) -> Option<Self> {
        let (year, month) = s.split_once('-')?;
        let (year, month) = (year.parse().ok()?, month.parse().ok()?);
        ((1..=12).contains(&month) && (1970..=9999).contains(&year)).then_some(Self { year, month })
    }

    pub fn previous(self) -> Self {
        if self.month == 1 { Self { year: self.year - 1, month: 12 } } else { Self { month: self.month - 1, ..self } }
    }

    /// Months from `earlier` to this one.
    pub fn since(self, earlier: Self) -> i32 {
        (self.year - earlier.year) * 12 + i32::from(self.month) - i32::from(earlier.month)
    }
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// Where an address is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Home,
    Private,
    Tailscale,
    /// A country, as an ISO 3166 code, and the credit its list asks for.
    Country {
        code: String,
        by: Arc<Credit>,
    },
    /// No list, or an address the list hasn't: "Away from home".
    None,
}

/// The place of `ip` for a server on `home`, from `list` when there is one.
pub fn place_in(ip: IpAddr, home: &Home, list: Option<&List>) -> Place {
    match network::network(ip, home) {
        Network::Home => Place::Home,
        Network::Private => Place::Private,
        Network::Tailscale => Place::Tailscale,
        Network::Outside => match list.and_then(|l| l.country(ip).map(|code| (code, l.credit.clone()))) {
            Some((code, by)) => Place::Country { code, by },
            None => Place::None,
        },
    }
}

/// Why a supplied file can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileProblem {
    /// Not an absolute path to a `.mmdb` file.
    NotAllowed,
    /// Nothing there, or not a file Bosh may read.
    Missing,
    /// Not a country list in MaxMind DB form.
    NotAList,
    TooLarge,
}

impl FileProblem {
    pub fn word(self) -> &'static str {
        match self {
            Self::NotAllowed => "notAllowed",
            Self::Missing => "missing",
            Self::NotAList => "notAList",
            Self::TooLarge => "tooLarge",
        }
    }
}

/// What a supplied file was, to tell when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileState {
    NotRead,
    Read { stamp: Stamp, at: i64 },
    Unreadable { problem: FileProblem, stamp: Option<Stamp> },
}

/// A download under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub month: Month,
    pub got: u64,
    /// The whole, when the answer said.
    pub of: Option<u64>,
}

/// What the list is doing, for Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Off,
    /// The list is on its way; no list yet.
    Downloading(Option<Progress>),
    Ready,
    /// The downloads failed, and there's no list.
    Failed,
    /// The list is more than two months old: updates failed.
    Stale,
    /// A file is chosen, but no path given yet.
    Waiting,
    /// The supplied file can't be used.
    Unreadable(FileProblem),
}

/// The list in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListInfo {
    pub maker: Maker,
    /// The list's month: the downloaded one's, or a file's by when it was made.
    pub month: Option<Month>,
    pub credit: Arc<Credit>,
}

/// Places' settings and state, as Settings → Network shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub on: bool,
    pub source: Source,
    pub file: Option<String>,
    /// The file is set by `places_file` in the config file.
    pub file_from_config: bool,
    pub state: State,
    pub list: Option<ListInfo>,
    /// When the list was downloaded, or the file read.
    pub updated: Option<i64>,
    pub failing_since: Option<i64>,
    pub failure: Option<String>,
    /// When the next download is tried, when one is waiting.
    pub next_try: Option<i64>,
}

/// A change to the settings; a field not given stays.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub on: Option<bool>,
    pub source: Option<Source>,
    pub file: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlacesError {
    #[error("the config file sets the list's file")]
    SetInConfig,
    #[error(transparent)]
    Db(#[from] DbError),
}

/// What an update did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Updated {
    /// Nothing was due.
    Nothing,
    /// This month's list isn't out yet: looked again tomorrow.
    NotYet(Month),
    Downloaded(Month),
    Failed(String),
}

/// How a download went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DownloadError {
    /// That month's list isn't published (yet).
    NotPublished,
    /// Turned off, or changed, while it downloaded.
    Dropped,
    Failed {
        reason: &'static str,
        message: String,
    },
}

fn failed(reason: &'static str, message: impl fmt::Display) -> DownloadError {
    DownloadError::Failed { reason, message: message.to_string() }
}

/// Places' setup.
#[derive(Debug, Clone)]
pub struct Options {
    /// `places/` in the data folder.
    pub folder: PathBuf,
    /// `places_file` from the config file.
    pub config_file: Option<PathBuf>,
    /// Where DB-IP's lists are: [`DBIP_BASE`], or a test's server.
    pub base: Url,
    /// The server's networks, for tests; this computer's otherwise.
    pub home: Option<Home>,
}

impl Options {
    pub fn new(folder: PathBuf) -> Self {
        #[allow(clippy::expect_used, reason = "a constant that parses")]
        let base = Url::parse(DBIP_BASE).expect("DB-IP's address");
        Self { folder, config_file: None, base, home: None }
    }
}

/// Places, cheap to clone.
#[derive(Clone)]
pub struct Places {
    inner: Arc<Inner>,
}

impl fmt::Debug for Places {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Places").finish_non_exhaustive()
    }
}

struct Inner {
    context: Context,
    db: Db,
    http: OutsideClient,
    options: Options,
    list: RwLock<Option<Arc<List>>>,
    /// The server's networks, and when they were read (the clock's elapsed).
    home: RwLock<Option<(Duration, Arc<Home>)>>,
    /// Set while they're read again, off the request path.
    reading_home: AtomicBool,
    /// A test's networks, from [`Options::home`], which aren't read again.
    fixed_home: Option<Arc<Home>>,
    state: Mutex<Inside>,
    /// Changes and swaps, one at a time.
    changing: tokio::sync::Mutex<()>,
    /// Counts changes that drop the list: a download begun before one
    /// isn't swapped in.
    generation: AtomicU64,
    jobs: OnceLock<::jobs::Jobs>,
}

struct Inside {
    settings: Settings,
    downloading: Option<Progress>,
    file: FileState,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Places {
    /// Places for a server whose outside requests go through `http`. Off
    /// until [`Places::load`] reads the settings.
    pub fn new(context: Context, db: Db, http: OutsideClient, options: Options) -> Self {
        let fixed_home = options.home.clone().map(Arc::new);
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                http,
                options,
                list: RwLock::new(None),
                home: RwLock::new(None),
                reading_home: AtomicBool::new(false),
                fixed_home,
                state: Mutex::new(Inside {
                    settings: Settings::default(),
                    downloading: None,
                    file: FileState::NotRead,
                }),
                changing: tokio::sync::Mutex::new(()),
                generation: AtomicU64::new(0),
                jobs: OnceLock::new(),
            }),
        }
    }

    /// The queue, for Try now.
    pub fn set_jobs(&self, jobs: ::jobs::Jobs) {
        let _ = self.inner.jobs.set(jobs);
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
    }

    fn list_path(&self) -> PathBuf {
        self.inner.options.folder.join(LIST_FILE)
    }

    /// The settings as they apply: `places_file` in the config file turns
    /// places on with that file.
    fn effective(&self, mut s: Settings) -> Settings {
        if let Some(path) = &self.inner.options.config_file {
            s.on = true;
            s.source = Source::File;
            s.file = Some(path.to_string_lossy().into_owned());
        }
        s
    }

    fn settings(&self) -> Settings {
        self.effective(lock(&self.inner.state).settings.clone())
    }

    /// Reads the server's networks, the settings, and the list they name:
    /// the downloaded one, or the supplied file.
    pub async fn load(&self) -> Result<(), DbError> {
        // The server's networks, read before any request needs them.
        if self.inner.fixed_home.is_none() {
            let places = self.clone();
            let _ = tokio::task::spawn_blocking(move || places.read_home()).await;
        }
        let _changing = self.inner.changing.lock().await;
        let settings = store::read(&self.inner.db).await?;
        lock(&self.inner.state).settings = settings;
        let s = self.settings();
        if !s.on {
            return Ok(());
        }
        match s.source {
            Source::File => self.read_file(s.file.as_deref()).await,
            Source::DbIp => {
                let path = self.list_path();
                let opened = tokio::task::spawn_blocking(move || read_list(&path)).await;
                match opened {
                    Ok(Ok(list)) => self.swap(Some(list)),
                    Ok(Err(problem)) if problem != FileProblem::Missing => {
                        tracing::warn!("the downloaded country list can't be read, so it's downloaded again");
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn swap(&self, list: Option<List>) {
        *self.inner.list.write().unwrap_or_else(PoisonError::into_inner) = list.map(Arc::new);
    }

    fn list(&self) -> Option<Arc<List>> {
        self.inner.list.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The server's networks, as they change (a new lease, a VPN coming
    /// up): read again every half minute by [`Places::watch`], or by a
    /// request that finds them a minute old (without it). A request never
    /// waits for the read, which runs in the background, and goes on with
    /// the ones it has. Only the very first, when [`Places::load`] hasn't
    /// read them yet, reads them itself.
    pub fn home(&self) -> Arc<Home> {
        if let Some(home) = &self.inner.fixed_home {
            return home.clone();
        }
        let read = self.inner.home.read().unwrap_or_else(PoisonError::into_inner).clone();
        let Some((at, home)) = read else { return self.read_home() };
        if self.inner.context.clock().elapsed().saturating_sub(at) >= HOME_KEPT {
            self.read_home_again();
        }
        home
    }

    /// Reads the server's networks now, and keeps them.
    fn read_home(&self) -> Arc<Home> {
        let home = Arc::new(Home::of_this_computer());
        let at = self.inner.context.clock().elapsed();
        *self.inner.home.write().unwrap_or_else(PoisonError::into_inner) = Some((at, home.clone()));
        home
    }

    /// Starts reading the server's networks again on the blocking pool,
    /// unless a read is already under way. Outside a runtime, reads them
    /// at once.
    fn read_home_again(&self) {
        /// Lets the next read start however this one ends.
        struct Reading(Places);
        impl Drop for Reading {
            fn drop(&mut self) {
                self.0.inner.reading_home.store(false, Ordering::Release);
            }
        }
        if self.inner.reading_home.swap(true, Ordering::AcqRel) {
            return;
        }
        let reading = Reading(self.clone());
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_blocking(move || {
                    reading.0.read_home();
                });
            }
            Err(_) => {
                reading.0.read_home();
            }
        }
    }

    /// Whether a player at `ip` is at home ([`network::at_home`]).
    pub fn at_home(&self, ip: IpAddr) -> bool {
        network::at_home(ip, &self.home())
    }

    /// Where `ip` is.
    pub fn place(&self, ip: IpAddr) -> Place {
        let list = self.list();
        place_in(ip, &self.home(), list.as_deref())
    }

    /// Where an address as answers keep it is: an IP address, with a port
    /// or not. None for one that isn't.
    pub fn place_of(&self, address: &str) -> Option<Place> {
        parse_address(address).map(|ip| self.place(ip))
    }

    /// The settings and the list's state.
    pub fn status(&self) -> Status {
        let s = self.settings();
        let (downloading, file) = {
            let inside = lock(&self.inner.state);
            (inside.downloading, inside.file)
        };
        let list = self.list();
        let info = list.as_ref().map(|l| ListInfo {
            maker: l.maker.clone(),
            month: if s.source == Source::DbIp { s.month.or(l.month) } else { l.month },
            credit: l.credit.clone(),
        });
        let now_month = Month::of_ms(self.now());
        let state = if !s.on {
            State::Off
        } else {
            match s.source {
                Source::DbIp => match (&list, downloading) {
                    (None, Some(p)) => State::Downloading(Some(p)),
                    (None, None) if s.failure.is_some() => State::Failed,
                    (None, None) => State::Downloading(None),
                    (Some(_), _) => {
                        let stale = s.month.zip(now_month).is_some_and(|(m, now)| now.since(m) >= STALE_AFTER_MONTHS);
                        if stale { State::Stale } else { State::Ready }
                    }
                },
                Source::File => match (&s.file, file) {
                    (None, _) => State::Waiting,
                    (Some(_), FileState::Unreadable { problem, .. }) => State::Unreadable(problem),
                    (Some(_), FileState::Read { .. }) => State::Ready,
                    (Some(_), FileState::NotRead) => State::Waiting,
                },
            }
        };
        let updated = match (s.source, file) {
            (Source::DbIp, _) => s.updated,
            (Source::File, FileState::Read { at, .. }) => Some(at),
            (Source::File, _) => None,
        };
        let dbip = s.on && s.source == Source::DbIp;
        Status {
            on: s.on,
            source: s.source,
            file: s.file.clone(),
            file_from_config: self.inner.options.config_file.is_some(),
            state,
            list: if s.on { info } else { None },
            updated: if s.on { updated } else { None },
            failing_since: s.failing_since.filter(|_| dbip),
            failure: s.failure.clone().filter(|_| dbip),
            next_try: s.next_try.filter(|_| dbip),
        }
    }

    /// Changes the settings. Turning places off deletes the downloaded list
    /// at once; turning them on with DB-IP's list downloads it; a file is
    /// read before this answers.
    pub async fn change(&self, change: Change) -> Result<Status, PlacesError> {
        if self.inner.options.config_file.is_some() {
            return Err(PlacesError::SetInConfig);
        }
        let changing = self.inner.changing.lock().await;
        let mut s = lock(&self.inner.state).settings.clone();
        let before = s.clone();
        match change.on {
            Some(false) => s = Settings::default(),
            Some(true) if !s.on => {
                s = Settings { on: true, source: change.source.unwrap_or(Source::DbIp), ..Settings::default() };
            }
            _ => {}
        }
        if s.on
            && let Some(source) = change.source
            && source != s.source
        {
            s = Settings { on: true, source, ..Settings::default() };
        }
        // A path given is read again, the same or not: it may be readable
        // now (its permissions changed).
        let mut given = false;
        if s.on
            && s.source == Source::File
            && let Some(file) = change.file
        {
            let file = file.trim().to_owned();
            s.file = Some(file).filter(|f| !f.is_empty());
            given = true;
        }
        store::write(&self.inner.db, &s).await?;
        let dropped =
            !s.on || !before.on || s.source != before.source || (s.source == Source::File && s.file != before.file);
        if dropped {
            self.inner.generation.fetch_add(1, Ordering::SeqCst);
            self.swap(None);
            let mut inside = lock(&self.inner.state);
            inside.downloading = None;
            inside.file = FileState::NotRead;
        }
        lock(&self.inner.state).settings = s.clone();
        if before.source == Source::DbIp && (!s.on || s.source != Source::DbIp) && before.on {
            // The downloaded list goes with the choice of it, and only it:
            // a supplied file may be kept in the same folder.
            remove_list(&self.inner.options.folder).await;
        }
        if s.on && s.source == Source::File && (dropped || given) {
            self.read_file(s.file.as_deref()).await;
        }
        drop(changing);
        if s.on && s.source == Source::DbIp && self.list().is_none() && dropped {
            self.queue_update().await;
        }
        Ok(self.status())
    }

    /// Try now: the download, at once, whatever its next try said.
    pub async fn try_now(&self) -> Result<Status, PlacesError> {
        {
            let _changing = self.inner.changing.lock().await;
            let mut s = lock(&self.inner.state).settings.clone();
            if s.on && s.source == Source::DbIp {
                s.next_try = None;
                store::write(&self.inner.db, &s).await?;
                lock(&self.inner.state).settings = s;
            }
        }
        let s = self.settings();
        if s.on && s.source == Source::DbIp {
            self.queue_update().await;
        } else if s.on {
            let _changing = self.inner.changing.lock().await;
            self.read_file(s.file.as_deref()).await;
        }
        Ok(self.status())
    }

    async fn queue_update(&self) {
        if let Some(jobs) = self.inner.jobs.get()
            && let Err(err) = jobs.queue(jobs::UPDATE, "", ::jobs::Class::Waiting, true).await
        {
            tracing::error!("the country list's download can't be queued: {err}");
        }
    }

    /// Reads the supplied file at `path` into use, or says why it can't
    /// be. Called holding `changing`.
    async fn read_file(&self, path: Option<&str>) {
        let Some(path) = path.map(PathBuf::from) else { return };
        let read = tokio::task::spawn_blocking(move || {
            let stamp = stamp_of(&path);
            (read_supplied(&path), stamp)
        })
        .await;
        let now = self.now();
        match read {
            Ok((Ok(list), Some(stamp))) => {
                self.swap(Some(list));
                lock(&self.inner.state).file = FileState::Read { stamp, at: now };
            }
            Ok((Ok(_), None)) => {
                lock(&self.inner.state).file = FileState::Unreadable { problem: FileProblem::Missing, stamp: None };
            }
            Ok((Err(problem), stamp)) => {
                // A list read before stays in use: the file may be being
                // written, and is read again when it changes.
                lock(&self.inner.state).file = FileState::Unreadable { problem, stamp };
            }
            Err(_) => {}
        }
    }

    /// Reads a supplied file again when it changes, and the server's
    /// networks every half minute, so an idle server's first request isn't
    /// told by old ones; until `stopping`.
    pub async fn watch(self, mut stopping: tokio::sync::watch::Receiver<bool>) {
        let every = |period| {
            let mut ticks = tokio::time::interval(period);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // The first a period from now, not at once.
            ticks.reset();
            ticks
        };
        let (mut file, mut networks) = (every(FILE_CHECK_EVERY), every(HOME_READ_EVERY));
        loop {
            tokio::select! {
                _ = file.tick() => self.check_file().await,
                _ = networks.tick() => {
                    if self.inner.fixed_home.is_none() {
                        self.read_home_again();
                    }
                }
                _ = stopping.changed() => return,
            }
            if *stopping.borrow() {
                return;
            }
        }
    }

    /// Reads the supplied file again if it changed since it was read.
    pub async fn check_file(&self) {
        let s = self.settings();
        let Some(path) = s.file.clone().filter(|_| s.on && s.source == Source::File) else { return };
        let known = match lock(&self.inner.state).file {
            FileState::Read { stamp, .. } => Some(stamp),
            // One Bosh couldn't open may be opened once its permissions
            // change, which leaves its stamp as it was: tried each time.
            FileState::Unreadable { problem: FileProblem::Missing, .. } => None,
            FileState::Unreadable { stamp, .. } => stamp,
            FileState::NotRead => None,
        };
        let path_buf = PathBuf::from(&path);
        let now = tokio::task::spawn_blocking(move || stamp_of(&path_buf)).await.ok().flatten();
        if now == known && known.is_some() {
            return;
        }
        let _changing = self.inner.changing.lock().await;
        if self.settings().file.as_deref() == Some(path.as_str()) {
            self.read_file(Some(&path)).await;
            if matches!(lock(&self.inner.state).file, FileState::Read { .. }) {
                tracing::info!("the country list's file changed, and was read again");
            }
        }
    }

    /// When the download is next tried, while one waits.
    pub fn next_try(&self) -> Option<i64> {
        let s = self.settings();
        (s.on && s.source == Source::DbIp).then_some(s.next_try).flatten()
    }

    /// The download, when one is due: this month's list, unless it's in;
    /// last month's too while there's no list, as this month's may not be
    /// out yet. What [`jobs::UPDATE`] runs.
    pub async fn update(&self) -> Updated {
        let s = self.settings();
        let now = self.now();
        if !s.on || s.source != Source::DbIp || s.next_try.is_some_and(|at| at > now.saturating_add(ms(DUE_WITHIN))) {
            return Updated::Nothing;
        }
        let Some(current) = Month::of_ms(now) else { return Updated::Nothing };
        let have = self.list().is_some();
        if have && s.month == Some(current) {
            return Updated::Nothing;
        }
        let generation = self.inner.generation.load(Ordering::SeqCst);
        let mut tries = vec![current];
        if !have {
            tries.push(current.previous());
        }
        for month in tries {
            match self.download(month, generation).await {
                Ok(()) => return Updated::Downloaded(month),
                Err(DownloadError::NotPublished) => {}
                Err(DownloadError::Dropped) => return Updated::Nothing,
                Err(DownloadError::Failed { reason, message }) => {
                    self.record(generation, |s| {
                        s.next_try = Some(now.saturating_add(ms(if s.failing_since.is_some() {
                            RETRY_DAILY
                        } else {
                            RETRY_SOON
                        })));
                        s.failing_since.get_or_insert(now);
                        s.failure = Some(reason.to_owned());
                    })
                    .await;
                    tracing::warn!("the country list couldn't be downloaded: {message}");
                    return Updated::Failed(message);
                }
            }
        }
        // Not out yet: looked for again tomorrow, which isn't a failure.
        self.record(generation, |s| s.next_try = Some(now.saturating_add(ms(RETRY_DAILY)))).await;
        Updated::NotYet(current)
    }

    /// Changes the stored settings, unless they changed since `generation`.
    async fn record(&self, generation: u64, change: impl FnOnce(&mut Settings)) {
        let _changing = self.inner.changing.lock().await;
        if self.inner.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let mut s = lock(&self.inner.state).settings.clone();
        change(&mut s);
        match store::write(&self.inner.db, &s).await {
            Ok(()) => lock(&self.inner.state).settings = s,
            Err(err) => tracing::error!("places' settings can't be saved: {err}"),
        }
    }

    fn progress(&self, p: Option<Progress>) {
        lock(&self.inner.state).downloading = p;
    }

    async fn download(&self, month: Month, generation: u64) -> Result<(), DownloadError> {
        let result = self.fetch(month).await;
        self.progress(None);
        let gz = result?;
        // Unzipped and checked whole before anything is written: a list
        // that doesn't open and answer never replaces the one in use.
        let (list, bytes) = tokio::task::spawn_blocking(move || -> Result<(List, Vec<u8>), DownloadError> {
            let mut bytes = Vec::new();
            flate2::read::GzDecoder::new(gz.as_slice())
                .take(LIST_AT_MOST + 1)
                .read_to_end(&mut bytes)
                .map_err(|err| failed("notAList", format_args!("it isn't gzipped: {err}")))?;
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LIST_AT_MOST {
                return Err(failed("tooLarge", ListError::TooLarge));
            }
            let list = List::open(bytes.clone()).map_err(|err| failed("notAList", err))?;
            Ok((list, bytes))
        })
        .await
        .map_err(|err| failed("notAList", err))??;
        let _changing = self.inner.changing.lock().await;
        let s = self.settings();
        if self.inner.generation.load(Ordering::SeqCst) != generation || !s.on || s.source != Source::DbIp {
            return Err(DownloadError::Dropped);
        }
        let folder = self.inner.options.folder.clone();
        tokio::task::spawn_blocking(move || write_atomically(&folder, LIST_FILE, &bytes))
            .await
            .map_err(|err| failed("notSaved", err))?
            .map_err(|err| failed("notSaved", format_args!("the list can't be saved: {err}")))?;
        self.swap(Some(list));
        let mut s = lock(&self.inner.state).settings.clone();
        s.month = Some(month);
        s.updated = Some(self.now());
        s.failing_since = None;
        s.failure = None;
        s.next_try = None;
        if let Err(err) = store::write(&self.inner.db, &s).await {
            tracing::error!("places' settings can't be saved: {err}");
        }
        lock(&self.inner.state).settings = s;
        tracing::info!(%month, "the country list was downloaded");
        Ok(())
    }

    /// DB-IP's list for `month`, gzipped, as it comes.
    async fn fetch(&self, month: Month) -> Result<Vec<u8>, DownloadError> {
        let url = self
            .inner
            .options
            .base
            .join(&format!("dbip-country-lite-{month}.mmdb.gz"))
            .map_err(|err| failed("unreachable", err))?;
        let call = Call::get(url).timeout(Duration::from_secs(60)).at_most(DOWNLOAD_AT_MOST);
        self.progress(Some(Progress { month, got: 0, of: None }));
        let read = async {
            let answer = self.inner.http.stream(call).await.map_err(|err| failed("unreachable", outside(&err)))?;
            if answer.status == StatusCode::NOT_FOUND {
                return Err(DownloadError::NotPublished);
            }
            if !answer.status.is_success() {
                return Err(failed("answer", format_args!("db-ip.com answered {}", answer.status.as_u16())));
            }
            let of =
                answer.headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
            if of.is_some_and(|of| of > DOWNLOAD_AT_MOST as u64) {
                return Err(failed("tooLarge", "the list is larger than Bosh downloads"));
            }
            let mut body = answer.body;
            let mut gz = Vec::new();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|err| failed("unreachable", outside(&err)))?;
                if gz.len() + chunk.len() > DOWNLOAD_AT_MOST {
                    return Err(failed("tooLarge", "the list is larger than Bosh downloads"));
                }
                gz.extend_from_slice(&chunk);
                self.progress(Some(Progress { month, got: gz.len() as u64, of }));
            }
            Ok(gz)
        };
        match tokio::time::timeout(DOWNLOAD_TIMEOUT, read).await {
            Ok(result) => result,
            Err(_) => Err(failed("unreachable", "db-ip.com didn't send the list in time")),
        }
    }
}

fn outside(err: &OutsideError) -> String {
    err.to_string()
}

/// An address as answers keep it: an IP address, or one with a port.
pub fn parse_address(address: &str) -> Option<IpAddr> {
    let address = address.trim();
    address
        .parse::<IpAddr>()
        .ok()
        .or_else(|| address.parse::<std::net::SocketAddr>().ok().map(|s| s.ip()))
        .map(|ip| ip.to_canonical())
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| Stamp { len: meta.len(), modified: meta.modified().ok() })
}

/// Whether `path` may be a supplied list: absolute, and a `.mmdb` file.
pub fn allowed_path(path: &Path) -> bool {
    path.is_absolute() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mmdb"))
}

/// Reads a supplied file: an absolute path to a `.mmdb` file that is one.
fn read_supplied(path: &Path) -> Result<List, FileProblem> {
    if !allowed_path(path) {
        return Err(FileProblem::NotAllowed);
    }
    read_list(path)
}

/// Reads a list from a file, at most [`LIST_AT_MOST`] of it.
fn read_list(path: &Path) -> Result<List, FileProblem> {
    let meta = std::fs::metadata(path).map_err(|_| FileProblem::Missing)?;
    if !meta.is_file() {
        return Err(FileProblem::Missing);
    }
    if meta.len() > LIST_AT_MOST {
        return Err(FileProblem::TooLarge);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(LIST_AT_MOST + 1).read_to_end(&mut bytes))
        .map_err(|_| FileProblem::Missing)?;
    List::open(bytes).map_err(|err| match err {
        ListError::TooLarge => FileProblem::TooLarge,
        _ => FileProblem::NotAList,
    })
}

/// Writes `bytes` to `name` in `folder` whole or not at all: beside it
/// first, flushed, then renamed over it.
fn write_atomically(folder: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!("{name}.part"));
    let written = (|| {
        let mut file = std::fs::File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&part, folder.join(name))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written?;
    // The rename itself, on systems that keep it with the folder.
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(folder) {
        let _ = dir.sync_all();
    }
    Ok(())
}

async fn remove_list(folder: &Path) {
    for name in [LIST_FILE.to_owned(), format!("{LIST_FILE}.part")] {
        match tokio::fs::remove_file(folder.join(name)).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!("the downloaded country list can't be deleted: {err}"),
        }
    }
}
