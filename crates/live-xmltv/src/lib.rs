//! The `xmltv` integration ([live.md](../../../specs/live.md#the-guide)): a
//! `GuideSource` read from an XMLTV guide, by its address (kept as a secret,
//! as it can hold credentials) or a file on this computer. Gzipped guides
//! are read too.
//!
//! A guide runs to hundreds of megabytes, so it's never held whole: an
//! address is fetched into the connection's cache folder as it comes (at
//! most [`GUIDE_AT_MOST`](live_api::GUIDE_AT_MOST) unpacked), and read from
//! there as it streams ([`read`]). Each refresh asks for the guide's
//! channels first, which fetches it again; its programs are read from that
//! copy. [`GuideFile`] is what other integrations with an XMLTV guide (an
//! Xtream account's `xmltv.php`) use too.

pub mod read;

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use integrations::{
    BoxFuture, CacheDir, Call, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError,
    Opened, OutsideClient, OutsideError, Reason, Role, RoleHandle, Secrets, Summary,
};
use live_api::{
    DateTime, GUIDE_AT_MOST, GuideChannel, GuideChannelId, GuideError, GuideSource, LiveError, Program, guide_error,
};
use schemars::Schema;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use url::Url;

/// The secret that holds a guide's address.
pub const ADDRESS: &str = "address";
/// The setting that names a guide's file.
pub const FILE: &str = "file";
/// How long a guide may take to start coming.
const START_WAIT: Duration = Duration::from_secs(60);
/// How long a guide may take to come whole.
const FETCH_WAIT: Duration = Duration::from_secs(30 * 60);

/// Where a guide is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// A web address, fetched into the cache.
    Address(Url),
    /// A file on this computer.
    File(PathBuf),
}

/// An XMLTV guide: fetched (or opened) for its channels, and read again for
/// their programs.
pub struct GuideFile {
    origin: Origin,
    http: OutsideClient,
    cache: CacheDir,
    /// The copy read last.
    copy: tokio::sync::Mutex<Option<PathBuf>>,
    /// The copy was fetched as the connection opened, and is fresh for the
    /// first refresh.
    fresh: AtomicBool,
    /// The last fetch failed.
    failed: AtomicBool,
}

impl GuideFile {
    pub fn new(origin: Origin, http: OutsideClient, cache: CacheDir) -> Self {
        Self {
            origin,
            http,
            cache,
            copy: tokio::sync::Mutex::new(None),
            fresh: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether the last fetch failed.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// The guide fetched again (or the file, as it is).
    async fn fetch(&self) -> Result<PathBuf, LiveError> {
        let fetched = match &self.origin {
            Origin::File(path) => {
                let meta = tokio::fs::metadata(path).await.map_err(|_| LiveError::NotFound)?;
                if !meta.is_file() {
                    return Err(LiveError::NotFound);
                }
                Ok(path.clone())
            }
            Origin::Address(url) => {
                let folder = self.cache.path().await.map_err(|err| LiveError::Unavailable(err.to_string()))?;
                fetch_into(&self.http, url, folder).await
            }
        };
        self.failed.store(fetched.is_err(), Ordering::Relaxed);
        let path = fetched?;
        *self.copy.lock().await = Some(path.clone());
        Ok(path)
    }

    /// The copy fetched last, fetched now if there's none.
    async fn last_copy(&self) -> Result<PathBuf, LiveError> {
        let last = self.copy.lock().await.clone();
        match last {
            Some(path) => Ok(path),
            None => self.fetch().await,
        }
    }

    /// Fetches the guide and reads its channels: what opening checks.
    pub async fn open(&self) -> Result<Vec<read::Channel>, LiveError> {
        let channels = self.read_channels(self.fetch().await?).await?;
        self.fresh.store(true, Ordering::Relaxed);
        Ok(channels)
    }

    async fn read_channels(&self, path: PathBuf) -> Result<Vec<read::Channel>, LiveError> {
        tokio::task::spawn_blocking(move || {
            let mut channels = Vec::new();
            read::read(open_copy(&path)?, 0..0, |c| channels.push(c), || None, |_| false).map_err(read_error)?;
            Ok(channels)
        })
        .await
        .map_err(|err| LiveError::Unavailable(err.to_string()))?
    }
}

impl GuideSource for GuideFile {
    /// Fetches the guide again (unless it was just fetched as the
    /// connection opened) and reads its channels.
    fn guide_channels(&self) -> BoxFuture<'_, Result<Vec<GuideChannel>, GuideError>> {
        Box::pin(async move {
            let path =
                if self.fresh.swap(false, Ordering::Relaxed) { self.last_copy().await } else { self.fetch().await }
                    .map_err(guide_error)?;
            let channels = self.read_channels(path).await.map_err(guide_error)?;
            Ok(channels.into_iter().map(read::Channel::into_guide_channel).collect())
        })
    }

    /// Reads the programs from the copy fetched last, as they come.
    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: Range<DateTime>,
    ) -> BoxStream<'a, Result<Program, GuideError>> {
        let wanted: HashSet<String> = channels.iter().map(|c| c.0.clone()).collect();
        let window = window.start.as_millisecond()..window.end.as_millisecond();
        let started = async move {
            let path = match self.last_copy().await {
                Ok(path) => path,
                Err(err) => return futures_util::stream::once(async move { Err(err) }).boxed(),
            };
            programs_of(path, wanted, window)
        };
        futures_util::stream::once(started)
            .flatten()
            .filter_map(|entry| async move {
                match entry {
                    Ok(entry) => entry.into_program().map(Ok),
                    Err(err) => Some(Err(guide_error(err))),
                }
            })
            .boxed()
    }
}

/// The programs in the guide at `path` for `wanted` in `window`, read on a
/// blocking thread as they're taken.
fn programs_of(
    path: PathBuf,
    wanted: HashSet<String>,
    window: Range<read::Millis>,
) -> BoxStream<'static, Result<read::Entry, LiveError>> {
    let (send, receive) = tokio::sync::mpsc::channel::<Result<read::Entry, LiveError>>(512);
    tokio::task::spawn_blocking(move || {
        let input = match open_copy(&path) {
            Ok(input) => input,
            Err(err) => {
                let _ = send.blocking_send(Err(err));
                return;
            }
        };
        let read =
            read::read(input, window, |_| {}, || Some(wanted), |program| send.blocking_send(Ok(program)).is_ok());
        match read {
            Ok(()) | Err(read::ReadError::Stopped) => {}
            Err(err) => {
                let _ = send.blocking_send(Err(read_error(err)));
            }
        }
    });
    futures_util::stream::unfold(receive, |mut receive| async move { receive.recv().await.map(|item| (item, receive)) })
        .boxed()
}

fn read_error(err: read::ReadError) -> LiveError {
    match err {
        read::ReadError::TooLarge => LiveError::TooLarge,
        err => LiveError::Malformed(err.to_string()),
    }
}

/// Fetches the guide at `url` into `folder`, as it comes: at most
/// [`GUIDE_AT_MOST`] bytes. The copy before stays until this one is whole.
pub async fn fetch_into(http: &OutsideClient, url: &Url, folder: &Path) -> Result<PathBuf, LiveError> {
    let call = Call::get(url.clone()).timeout(START_WAIT);
    let streamed = http.stream(call).await.map_err(outside)?;
    match streamed.status.as_u16() {
        200..=299 => {}
        401 | 403 => return Err(LiveError::Refused),
        404 | 410 => return Err(LiveError::NotFound),
        status => return Err(LiveError::Unavailable(format!("the guide's server answered {status}"))),
    }
    // Each fetch writes its own part, so two at once (a refresh and a
    // re-open) never write one file; the last whole one wins. The first
    // fetch into a folder in a run removes the parts a run before left.
    static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    remove_stale_parts(folder);
    let turn = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = Part(folder.join(format!("guide.{turn}.part")));
    let whole = folder.join("guide");
    let written = tokio::time::timeout(FETCH_WAIT, async {
        let mut file = tokio::fs::File::create(&part.0).await.map_err(io)?;
        let mut body = streamed.body;
        let mut size: u64 = 0;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(outside)?;
            size += chunk.len() as u64;
            if size > GUIDE_AT_MOST {
                return Err(LiveError::TooLarge);
            }
            file.write_all(&chunk).await.map_err(io)?;
        }
        file.flush().await.map_err(io)?;
        Ok(())
    })
    .await
    .unwrap_or_else(|_| Err(LiveError::Unavailable("the guide didn't come in time".into())));
    written?;
    tokio::fs::rename(&part.0, &whole).await.map_err(io)?;
    Ok(whole)
}

/// A guide's part being written: removed if it's never made whole, even
/// when the fetch is dropped part way.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        // Gone already once it's renamed.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Removes the parts in `folder` that a run before this one left, the
/// first time this run fetches into it. Done under the lock, so no part of
/// this run's is made there before.
fn remove_stale_parts(folder: &Path) {
    static CLEANED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut cleaned = CLEANED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cleaned.iter().any(|f| f == folder) {
        return;
    }
    cleaned.push(folder.to_path_buf());
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|n| n.starts_with("guide.") && n.ends_with(".part")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn io(err: std::io::Error) -> LiveError {
    LiveError::Unavailable(err.to_string())
}

fn outside(err: OutsideError) -> LiveError {
    match err {
        OutsideError::TooLarge { .. } => LiveError::TooLarge,
        err => LiveError::Unavailable(err.to_string()),
    }
}

/// A copy of a guide opened to read, unpacked if it's gzipped, and bounded
/// to [`GUIDE_AT_MOST`] bytes unpacked.
fn open_copy(path: &Path) -> Result<Box<dyn BufRead + Send>, LiveError> {
    let file = std::fs::File::open(path).map_err(|_| LiveError::NotFound)?;
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let gzipped = reader.fill_buf().map_err(io)?.starts_with(&[0x1f, 0x8b]);
    let input: Box<dyn Read + Send> =
        if gzipped { Box::new(flate2::bufread::MultiGzDecoder::new(reader)) } else { Box::new(reader) };
    Ok(Box::new(BufReader::with_capacity(1 << 20, Bounded { inner: input, left: GUIDE_AT_MOST })))
}

/// Reads at most `left` bytes, then fails.
struct Bounded<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n as u64 > self.left {
            return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, "the guide is too large"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The `xmltv` integration.
#[derive(Debug, Clone, Default)]
pub struct Xmltv;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    file: Option<String>,
}

/// The settings' schema: a guide's address (a secret) or its file.
pub fn schema() -> Schema {
    let schema = serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            ADDRESS: {
                "type": "string",
                "title": "connections.integrations.xmltv.address",
                "description": "connections.integrations.xmltv.addressHelp",
                "writeOnly": true,
            },
            FILE: {
                "type": "string",
                "title": "connections.integrations.xmltv.file",
                "description": "connections.integrations.xmltv.fileHelp",
            },
        },
    });
    match schema {
        serde_json::Value::Object(map) => Schema::from(map),
        _ => Schema::default(),
    }
}

/// A web address: http or https, with a host.
pub fn web_address(text: &str) -> Option<Url> {
    let url = Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// Where a connection's guide is read from, from its settings: its address
/// or its file, not both; and why not, as a reason's key.
pub fn origin(config: &Config, secrets: &Secrets) -> Result<Origin, &'static str> {
    let settings: Settings = config.parse().map_err(|_| "settings_invalid")?;
    let address = secrets.get(ADDRESS).map(|a| a.expose().trim().to_owned()).filter(|a| !a.is_empty());
    let file = settings.file.map(|f| f.trim().to_owned()).filter(|f| !f.is_empty());
    match (address, file) {
        (Some(address), None) => web_address(&address).map(Origin::Address).ok_or("live.address_not_web"),
        (None, Some(file)) => live_api::local_file(&file).map(Origin::File).ok_or("live.file_elsewhere"),
        _ => Err("live.address_or_file"),
    }
}

/// What a guide's failure to open is, as a reason's key.
pub fn reason_of(err: &LiveError) -> &'static str {
    match err {
        LiveError::NotFound => "live.not_found",
        LiveError::Refused => "live.refused",
        LiveError::TooLarge => "live.too_large",
        LiveError::Malformed(_) => "live.not_a_guide",
        _ => "cant_connect",
    }
}

impl Integration for Xmltv {
    fn id(&self) -> &'static str {
        "xmltv"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::GuideSource]
    }

    fn config_schema(&self) -> Schema {
        schema()
    }

    /// A guide's server is asked once a refresh.
    fn limits(&self) -> Limits {
        Limits { per_window: 4, window: Duration::from_secs(1), at_once: 2 }
    }

    fn address(&self, _config: &Config, secrets: &Secrets) -> Option<Url> {
        secrets.get(ADDRESS).and_then(|a| web_address(a.expose()))
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let origin = origin(&config, &secrets).map_err(|key| OpenError::new(Reason::new(key)))?;
            let guide = Arc::new(GuideFile::new(origin, cx.http, cx.cache_dir));
            let channels = match guide.open().await {
                Ok(channels) => channels,
                Err(err) => {
                    cx.log.info(&format!("the guide didn't open: {err}"));
                    return Err(OpenError::new(Reason::new(reason_of(&err))));
                }
            };
            let summary = Summary { facts: vec![Fact::new("live.guide").with("channels", channels.len().to_string())] };
            Ok(Opened { connection: Arc::new(XmltvConnection { guide, roles: cx.roles }), summary })
        })
    }
}

struct XmltvConnection {
    guide: Arc<GuideFile>,
    roles: Vec<Role>,
}

impl Connection for XmltvConnection {
    /// Degraded while its last fetch failed: the programs it has stay.
    fn health(&self) -> BoxFuture<'_, Health> {
        let health = if self.guide.failed() {
            Health::Degraded { reason: Reason::new("live.guide_not_fetched") }
        } else {
            Health::Online
        };
        Box::pin(std::future::ready(health))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::GuideSource && self.roles.contains(&role))
            .then(|| live_api::guide_source_handle(self.guide.clone()))
    }
}
