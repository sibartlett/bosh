//! The blob store ([ops.md](../../../specs/ops.md#the-data-folder)):
//! pictures stored once by their SHA-256, as `blobs/ab/<sha256>` in the
//! data folder, where `ab` is the hash's first two characters. The catalog
//! refers to them by hash (catalog.md#artwork), never by path.
//!
//! A blob is written to a temporary file beside the others and renamed into
//! place, so a reader never sees half of one, and two writers of the same
//! picture leave the same file. One found damaged (cut short by a copy) is
//! written again when the picture is next stored, and is never read as
//! the blob.
//!
//! Pictures are served from here the one way, by the API and the
//! Jellyfin-compatible API alike ([`Blobs::serve`]): one gone from the
//! store or damaged there is fetched again ([`Repair`]); one asked for by
//! the tag it has now is kept a year ([`KEPT`]), any other checked each time
//! by its `ETag` ([`CHECKED`]); and one opened by itself runs nothing
//! ([`SANDBOX`]).

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use context::Context;
use sha2::{Digest, Sha256};

use crate::picture::Format;
use crate::resize::{Ask, Made, Resizer};

/// How long a picture asked for by the tag it has now is kept: a changed
/// picture has a new tag, and so a new address.
pub const KEPT: &str = "private, max-age=31536000, immutable";
/// A picture asked for without its tag, or an old one, is checked each
/// time by its `ETag`.
pub const CHECKED: &str = "private, no-cache";
/// A picture's `Content-Security-Policy`: opened by itself, it runs nothing.
pub const SANDBOX: &str = "default-src 'none'; sandbox";

/// The `Cache-Control` of a picture, `tagged` when asked for by the tag it
/// has now.
pub fn cache_control(tagged: bool) -> &'static str {
    if tagged { KEPT } else { CHECKED }
}

/// What's done about a blob found gone from the store, or damaged there,
/// as it's served (ops.md#restoring): the pictures that refer to it are
/// fetched again. A repair of the server's own state, not a change anyone
/// asked for, so a `GET` may make it. Answers whether it was recorded: one
/// that wasn't (the database busy) is tried again at
/// a request for it [`RETRY_AFTER`] later.
pub trait Repair: Send + Sync {
    fn missing<'a>(&'a self, hash: &'a str) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

/// The most missing blobs remembered as reported: past it, they're all
/// forgotten, and reported again when next asked for.
const REPORTED_AT_MOST: usize = 4096;

/// How long a blob whose report failed waits to be reported again: a
/// failure that doesn't clear is tried, and logged, once a minute, not at
/// each request for the blob.
pub const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The [`Repair`] the server set at start, and the blobs reported to it
/// since they were last stored, shared by every copy of the store: a blob
/// is reported once, not at each request for it (an app asks for one
/// picture at several sizes, and one that can't be fetched again stays
/// missing). A report that failed is kept with when it may be tried again.
#[derive(Clone, Default)]
struct Repairs {
    repair: Arc<OnceLock<(Arc<dyn Repair>, Context)>>,
    /// By hash, when a failed report may be tried again, as the clock's
    /// [`elapsed`](context::Clock::elapsed) counts.
    reported: Arc<std::sync::Mutex<HashMap<String, Option<Duration>>>>,
}

impl Repairs {
    /// Whether `hash` is reported now: not since it was last stored, or
    /// its report failed long enough ago.
    fn first_report(&self, hash: &str, now: Duration) -> bool {
        let Ok(mut reported) = self.reported.lock() else { return true };
        if let Some(retry) = reported.get_mut(hash) {
            return match retry {
                Some(at) if now >= *at => {
                    *retry = None;
                    true
                }
                _ => false,
            };
        }
        if reported.len() >= REPORTED_AT_MOST {
            // Those still waiting after a failure keep waiting.
            reported.retain(|_, retry| retry.is_some_and(|at| at > now));
            if reported.len() >= REPORTED_AT_MOST {
                reported.clear();
            }
        }
        reported.insert(hash.to_owned(), None);
        true
    }

    /// `hash`'s report failed: it's tried again [`RETRY_AFTER`] from now.
    /// (One stored meanwhile is forgotten already, and stays so.)
    fn failed(&self, hash: &str, now: Duration) {
        if let Ok(mut reported) = self.reported.lock()
            && let Some(retry) = reported.get_mut(hash)
        {
            *retry = Some(now + RETRY_AFTER);
        }
    }

    /// `hash` is stored again, or its request ended before its report did:
    /// it's reported when next found missing.
    fn forget(&self, hash: &str) {
        if let Ok(mut reported) = self.reported.lock() {
            reported.remove(hash);
        }
    }
}

/// Forgets a report on drop unless it finished.
struct Unreported<'a> {
    repairs: &'a Repairs,
    hash: Option<&'a str>,
}

impl Drop for Unreported<'_> {
    fn drop(&mut self) {
        if let Some(hash) = self.hash {
            self.repairs.forget(hash);
        }
    }
}

impl fmt::Debug for Repairs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.repair.get().is_some() { "Repairs(set)" } else { "Repairs(none)" })
    }
}

/// A picture asked of the store, as [`Blobs::serve`] answers.
#[derive(Debug)]
pub enum Served {
    /// The client has it already: its `If-None-Match` names the `ETag`.
    NotModified,
    /// The picture, made as asked, and what its own bytes say it is.
    Picture { bytes: Vec<u8>, format: Format },
    /// Gone from the store, damaged there, or not a picture: it's being
    /// fetched again.
    Missing,
}

/// How long a blob just stored is kept from removal: what stored it
/// names it in the catalog within moments, so one found named by nothing
/// in the meantime (an old poster with the same bytes as a new one, say)
/// is being taken up again, not let go. Remembered in memory, and in the
/// file's modified time, so a restart keeps it.
pub const STORED_KEPT: Duration = Duration::from_secs(10 * 60);

/// How long after a blob's modified time one stored again marks it anew:
/// not each time, so one stored often isn't written to each time.
const MARKED_AFTER: Duration = Duration::from_secs(5 * 60);

/// How far ahead of now a blob's modified time still counts as lately.
const AHEAD_AT_MOST: Duration = Duration::from_secs(24 * 60 * 60);

/// How many blobs are remembered as just stored before those stored longer
/// ago than [`STORED_KEPT`] are forgotten.
const STORED_AT_MOST: usize = 4096;

/// The blobs stored lately, by hash, with when (as its context's clock's
/// [`elapsed`](context::Clock::elapsed) counts): shared by every copy of
/// the store, as the removals it guards are.
#[derive(Clone)]
struct Stored {
    at: Arc<std::sync::Mutex<Kept>>,
    context: Context,
}

/// The hashes stored lately, and how many there may be before those
/// stored long enough ago are forgotten: at least [`STORED_AT_MOST`],
/// twice what a forgetting left, so a burst of stores doesn't look
/// through them all at each.
#[derive(Default)]
struct Kept {
    at: HashMap<String, Duration>,
    forget_at: usize,
}

impl Default for Stored {
    fn default() -> Self {
        Self::with_context(Context::system())
    }
}

impl fmt::Debug for Stored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stored")
    }
}

impl Stored {
    fn with_context(context: Context) -> Self {
        Self { at: Arc::default(), context }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.at.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Now, as the file's modified time records a blob stored.
    fn wall(&self) -> std::time::SystemTime {
        self.context.clock().now()
    }

    /// `hash` is stored now.
    fn stored(&self, hash: &str) {
        let now = self.context.clock().elapsed();
        let mut kept = self.lock();
        if kept.at.len() >= kept.forget_at.max(STORED_AT_MOST) {
            kept.at.retain(|_, at| now.saturating_sub(*at) < STORED_KEPT);
            kept.forget_at = kept.at.len() * 2;
        }
        kept.at.insert(hash.to_owned(), now);
    }

    /// Whether `hash` was stored within the last [`STORED_KEPT`].
    #[cfg(test)]
    fn lately(&self, hash: &str) -> bool {
        let now = self.context.clock().elapsed();
        self.lock().at.get(hash).is_some_and(|at| now.saturating_sub(*at) < STORED_KEPT)
    }

    /// Removes the file at `path`, blob `hash`, unless it was stored within
    /// the last [`STORED_KEPT`]: checked and removed at once, so one stored
    /// meanwhile (which says so before it looks for the file) is either
    /// left or written again. Before a restart, its modified time says so.
    /// Whether it was there and is gone.
    fn remove_unless_lately(&self, hash: &str, path: &Path) -> io::Result<bool> {
        // Looked at before the lock: a store from now on says so first.
        if self.modified_lately(path) {
            return Ok(false);
        }
        let now = self.context.clock().elapsed();
        let kept = self.lock();
        if kept.at.get(hash).is_some_and(|at| now.saturating_sub(*at) < STORED_KEPT) {
            return Ok(false);
        }
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Whether the file at `path` was modified lately: within the last
    /// [`STORED_KEPT`], and [`MARKED_AFTER`] more, as a blob stored again
    /// is marked only that long after.
    fn modified_lately(&self, path: &Path) -> bool {
        std::fs::metadata(path).and_then(|m| m.modified()).is_ok_and(|at| self.within(at, STORED_KEPT + MARKED_AFTER))
    }

    /// Whether `at` is within `kept` of now, or ahead of it by less than a
    /// day (a clock set back since): one further ahead was a clock wrong
    /// then, and doesn't keep a blob for good.
    fn within(&self, at: std::time::SystemTime, kept: Duration) -> bool {
        match self.wall().duration_since(at) {
            Ok(ago) => ago < kept,
            Err(ahead) => ahead.duration() < AHEAD_AT_MOST,
        }
    }
}

/// The blob store, in a folder of its own. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Blobs {
    root: PathBuf,
    /// Makes pictures the size asked for.
    resizer: Resizer,
    repairs: Repairs,
    /// Blobs stored lately, which a removal leaves.
    stored: Stored,
    /// The covers being made, to be kept here.
    pub(crate) covers: crate::cover::Making,
}

impl Blobs {
    /// The store in `root`: `<data>/blobs`. It's made when the first blob
    /// is written.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            resizer: Resizer::uncached(),
            repairs: Repairs::default(),
            stored: Stored::default(),
            covers: crate::cover::Making::default(),
        }
    }

    /// The store timing what it stored lately by `context`'s clock (the
    /// system's otherwise): set as it's made, before it's copied.
    pub fn with_context(mut self, context: Context) -> Self {
        self.stored = Stored::with_context(context);
        self
    }

    /// Sets what's done about a blob found missing as it's served, for this
    /// store and every copy of it, and the clock that times a failed
    /// report's wait: once, at start (later ones are left).
    pub fn on_missing(&self, repair: Arc<dyn Repair>, context: Context) {
        let _ = self.repairs.repair.set((repair, context));
    }

    /// The blob `hash` as a picture, made as `ask` asks; `NotModified` when
    /// the request's `If-None-Match` values name its `ETag` (`ask.etag(hash)`),
    /// and nothing is read. One gone, damaged or that isn't a picture (only
    /// what its own bytes say counts, never what a server once said) is
    /// [`Served::Missing`], and fetched again: reported once until it's
    /// stored again (a failed report, again after [`RETRY_AFTER`]).
    pub async fn serve<'a>(
        &self,
        hash: &str,
        ask: &Ask,
        if_none_match: impl IntoIterator<Item = &'a str>,
    ) -> io::Result<Served> {
        if crate::resize::unchanged(if_none_match, &ask.etag(hash)) {
            return Ok(Served::NotModified);
        }
        match self.made(hash, ask).await? {
            Some(Made { bytes, format: Some(format), .. }) => return Ok(Served::Picture { bytes, format }),
            Some(Made { format: None, .. }) => tracing::error!(hash, "a blob isn't a picture: it's fetched again"),
            // One there but damaged goes, so the store says it's gone, as
            // it is: what's made of it (a composed cover) is made again.
            None => {
                let (root, damaged) = (self.root.clone(), hash.to_owned());
                match self.resizer.hashed(move || remove_damaged(&root, &damaged)).await.flatten() {
                    Ok(true) => tracing::warn!(hash, "a blob was damaged: it's removed and fetched again"),
                    Ok(false) => {}
                    Err(err) => tracing::warn!(hash, "a damaged blob can't be removed: {err}"),
                }
            }
        }
        self.report_missing(hash).await;
        Ok(Served::Missing)
    }

    /// Reports the blob `hash` missing to the server's [`Repair`], once
    /// until it's stored again, so what refers to it is fetched or read
    /// again.
    pub async fn report_missing(&self, hash: &str) {
        if let Some((repair, context)) = self.repairs.repair.get()
            && self.repairs.first_report(hash, context.clock().elapsed())
        {
            // A repair whose request ended before it did is tried again at
            // the next; one that failed, a while later. (One stored just as
            // it was found missing is fetched once more, at worst.)
            let mut unreported = Unreported { repairs: &self.repairs, hash: Some(hash) };
            let recorded = repair.missing(hash).await;
            unreported.hash = None;
            if !recorded {
                self.repairs.failed(hash, context.clock().elapsed());
            }
        }
    }

    /// The same, resizing pictures with `resizer` (one keeping what it
    /// makes in `cache/pictures`).
    #[must_use]
    pub fn with_resizer(mut self, resizer: Resizer) -> Self {
        self.resizer = resizer;
        self
    }

    /// What resizes its pictures, for pictures kept elsewhere.
    pub fn resizer(&self) -> &Resizer {
        &self.resizer
    }

    /// The blob with `hash`, made as `ask` asks ([`crate::resize`]); `None`
    /// as for [`Blobs::read`]. A blob gone from the store is `None` even
    /// when a variant of it is kept, so that it's noticed and fetched
    /// again; one damaged there is noticed when it's next read whole.
    pub(crate) async fn made(&self, hash: &str, ask: &Ask) -> io::Result<Option<Made>> {
        let Some(path) = path_of(&self.root, hash) else {
            return Ok(None);
        };
        if !tokio::fs::try_exists(&path).await? {
            return Ok(None);
        }
        self.resizer.made(hash, ask, self.read(hash)).await
    }

    /// Makes the blob with `hash`, seen `width` by `height`, at each of
    /// `widths` beside the requests, as [`Resizer::prepare`] does: a card's
    /// copies, made as its picture is fetched.
    pub fn prepare(&self, hash: &str, width: u32, height: u32, widths: &'static [u32]) {
        let blobs = self.clone();
        let read = hash.to_owned();
        self.resizer.prepare(hash, (width, height), widths, move || async move { blobs.read(&read).await });
    }

    /// Stores `bytes`, if they aren't already, and answers their hash.
    pub async fn put(&self, bytes: Vec<u8>) -> io::Result<String> {
        let root = self.root.clone();
        let stored = self.stored.clone();
        let hash =
            tokio::task::spawn_blocking(move || put(&root, &bytes, &stored)).await.map_err(io::Error::other)??;
        self.repairs.forget(&hash);
        Ok(hash)
    }

    /// Removes the blob with `hash`, if it's there: only for one nothing
    /// refers to, as a composed cover no longer named (its copies at other
    /// sizes leave the picture cache in their turn). One stored in the last
    /// [`STORED_KEPT`] stays: found named by nothing between being stored
    /// again and being named, it's about to be named (one that never is
    /// goes in the daily clear-up, [`crate::clear_up`]). A damaged one
    /// goes as it's served ([`Blobs::serve`]), checked first. Answers
    /// whether it was there and is gone.
    pub async fn remove(&self, hash: &str) -> io::Result<bool> {
        let Some(path) = path_of(&self.root, hash) else {
            return Ok(false);
        };
        let (stored, hash) = (self.stored.clone(), hash.to_owned());
        tokio::task::spawn_blocking(move || stored.remove_unless_lately(&hash, &path))
            .await
            .map_err(io::Error::other)?
    }

    /// Keeps the blob `hash` from removal for a while, as storing it again
    /// would: said before a picture already there is read to be named by
    /// something new, so it's either found gone or stays.
    pub fn hold(&self, hash: &str) {
        self.stored.stored(hash);
    }

    /// The blobs in the store whose hashes start with `first` (two
    /// characters: its folder's name), by hash. Only what the store itself
    /// would have put there: anything else in the folder is left out.
    pub(crate) async fn listed(&self, first: u8) -> io::Result<Vec<String>> {
        let folder = format!("{first:02x}");
        let path = self.root.join(&folder);
        tokio::task::spawn_blocking(move || {
            let entries = match std::fs::read_dir(path) {
                Ok(entries) => entries,
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(err) => return Err(err),
            };
            let mut hashes = Vec::new();
            for entry in entries {
                let entry = entry?;
                if let Ok(name) = entry.file_name().into_string()
                    && is_hash(&name)
                    && name.starts_with(&folder)
                    && entry.file_type()?.is_file()
                {
                    hashes.push(name);
                }
            }
            Ok(hashes)
        })
        .await
        .map_err(io::Error::other)?
    }

    /// Whether the blob with `hash` is in the store (not read: whole or not).
    pub async fn read_exists(&self, hash: &str) -> bool {
        match path_of(&self.root, hash) {
            Some(path) => tokio::fs::try_exists(&path).await.unwrap_or(false),
            None => false,
        }
    }

    /// The blob with `hash`; `None` when there's none, or `hash` isn't one,
    /// or what's there isn't whole (its hash is another).
    pub async fn read(&self, hash: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(path) = path_of(&self.root, hash) else {
            return Ok(None);
        };
        let hash = hash.to_owned();
        self.resizer
            .hashed(move || match std::fs::read(path) {
                Ok(bytes) => Ok((hash_of(&bytes) == hash).then_some(bytes)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(err),
            })
            .await?
    }
}

/// Whether `hash` is a SHA-256 as the store names blobs: 64 characters of
/// lowercase hex. Nothing else ever becomes a path.
pub fn is_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn path_of(root: &Path, hash: &str) -> Option<PathBuf> {
    if !is_hash(hash) {
        return None;
    }
    Some(root.join(&hash[..2]).join(hash))
}

/// The SHA-256 of `bytes`, in lowercase hex.
pub(crate) fn hash_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes the blob `hash` if what's there isn't whole: whether it did.
/// It's moved aside before it's read, so a whole copy stored meanwhile is
/// never what's removed; one found whole after all goes back.
fn remove_damaged(root: &Path, hash: &str) -> io::Result<bool> {
    let Some(path) = path_of(root, hash) else { return Ok(false) };
    let Some(folder) = path.parent().filter(|_| path.exists()) else { return Ok(false) };
    // A name of its own beside it, kept: nothing is removed unless checked.
    let aside = match tempfile::Builder::new().prefix(".damaged-").tempfile_in(folder) {
        Ok(file) => file.into_temp_path().keep().map_err(|err| err.error)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    if let Err(err) = std::fs::rename(&path, &aside) {
        let _ = std::fs::remove_file(&aside);
        return if err.kind() == io::ErrorKind::NotFound { Ok(false) } else { Err(err) };
    }
    let whole = std::fs::read(&aside).map(|bytes| hash_of(&bytes) == hash);
    if !matches!(whole, Ok(false)) {
        // Stored whole meanwhile, or not read: back in place. (A copy
        // stored since is the same bytes.)
        std::fs::rename(&aside, &path)?;
        return whole.map(|_| false);
    }
    std::fs::remove_file(&aside)?;
    Ok(true)
}

fn put(root: &Path, bytes: &[u8], stored: &Stored) -> io::Result<String> {
    let hash = hash_of(bytes);
    let path = path_of(root, &hash).ok_or_else(|| io::Error::other("a hash that isn't one"))?;
    // Said before it's looked for: a removal of it from now on leaves it,
    // and one before has taken it, so it's written again.
    stored.stored(&hash);
    // One already there is kept only if it's whole: a copy cut short is
    // written again. Kept, its modified time says it was stored now, for a
    // removal after a restart, once it's been [`MARKED_AFTER`].
    if let Some(there) = holds(&path, bytes) {
        if !there.modified().is_ok_and(|at| stored.within(at, MARKED_AFTER))
            && let Err(err) =
                std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(stored.wall()))
        {
            tracing::debug!(hash, "a blob stored again can't be marked so: {err}");
        }
        return Ok(hash);
    }
    let folder = path.parent().ok_or_else(|| io::Error::other("a blob's path has no folder"))?;
    std::fs::create_dir_all(folder)?;
    let mut file = tempfile::Builder::new().prefix(".new-").tempfile_in(folder)?;
    file.write_all(bytes)?;
    // Where a modified time can't be set, its own (now, but by the
    // system's clock) does.
    if let Err(err) = file.as_file().set_modified(stored.wall()) {
        tracing::debug!(hash, "a new blob's modified time can't be set: {err}");
    }
    file.as_file().sync_all()?;
    match file.persist(&path) {
        Ok(_) => Ok(hash),
        // Windows won't rename over a file that's open: another writer of
        // the same picture got there first, or a reader has it. Whole, it's
        // the blob.
        Err(_) if holds(&path, bytes).is_some() => Ok(hash),
        Err(err) => Err(err.error),
    }
}

/// The file at `path`'s metadata, if it's `bytes`, whole.
fn holds(path: &Path, bytes: &[u8]) -> Option<std::fs::Metadata> {
    let there = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() == bytes.len() as u64)?;
    std::fs::read(path).is_ok_and(|read| read == bytes).then_some(there)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_blob_is_stored_once_by_its_hash() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(dir.path().join("blobs/ba").join(&hash).is_file());
        assert_eq!(blobs.put(b"abc".to_vec()).await.unwrap(), hash);
        assert_eq!(std::fs::read_dir(dir.path().join("blobs/ba")).unwrap().count(), 1, "no temporary file is left");
        assert_eq!(blobs.read(&hash).await.unwrap().as_deref(), Some(&b"abc"[..]));
    }

    #[tokio::test]
    async fn a_blob_stored_again_lately_isnt_removed() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(context::ManualClock::at_unix_secs(0));
        let blobs = Blobs::new(dir.path().join("blobs"))
            .with_context(Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1))));
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        let path = dir.path().join("blobs/ba").join(&hash);
        // Named by nothing as it's stored again for something new: it stays.
        blobs.clone().remove(&hash).await.unwrap();
        assert!(path.is_file(), "stored moments ago, so about to be named");
        // Long after, nothing named it: it goes.
        clock.advance(STORED_KEPT + MARKED_AFTER);
        blobs.remove(&hash).await.unwrap();
        assert!(!path.exists());
        blobs.remove(&hash).await.unwrap();
    }

    #[tokio::test]
    async fn a_blob_stored_lately_isnt_removed_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_800_000_000));
        let context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1)));
        let blobs = Blobs::new(dir.path().join("blobs")).with_context(context.clone());
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        let path = dir.path().join("blobs/ba").join(&hash);
        // Stored again long after it was first, then the server restarts.
        clock.advance(STORED_KEPT * 3);
        blobs.put(b"abc".to_vec()).await.unwrap();
        clock.advance(STORED_KEPT / 2);
        let restarted = Blobs::new(dir.path().join("blobs")).with_context(context);
        restarted.remove(&hash).await.unwrap();
        assert!(path.is_file(), "stored moments before the restart, so about to be named");
        clock.advance(STORED_KEPT / 2 + MARKED_AFTER);
        restarted.remove(&hash).await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_blob_modified_ahead_of_now_is_kept_for_a_day_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_800_000_000));
        let context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1)));
        let blobs = Blobs::new(dir.path().join("blobs")).with_context(context.clone());
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        let path = dir.path().join("blobs/ba").join(&hash);
        let ahead = |by: Duration| {
            let at = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000) + by;
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        };
        // Stored by a clock set back since: a restart keeps it.
        ahead(Duration::from_secs(60 * 60));
        let restarted = || Blobs::new(dir.path().join("blobs")).with_context(context.clone());
        restarted().remove(&hash).await.unwrap();
        assert!(path.is_file(), "an hour ahead: lately");
        // A clock wrong by more than a day: it can go.
        ahead(AHEAD_AT_MOST * 2);
        restarted().remove(&hash).await.unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn what_was_stored_lately_is_bounded() {
        let clock = Arc::new(context::ManualClock::at_unix_secs(0));
        let stored = Stored::with_context(Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1))));
        for n in 0..STORED_AT_MOST {
            stored.stored(&format!("{n}"));
        }
        clock.advance(STORED_KEPT);
        stored.stored("new");
        assert_eq!(stored.lock().at.len(), 1, "those stored long ago are forgotten");
        assert!(stored.lately("new"));
        assert!(!stored.lately("0"));
    }

    #[tokio::test]
    async fn a_damaged_blob_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        let path = dir.path().join("blobs/ba").join(&hash);
        std::fs::write(&path, b"ab").unwrap();
        assert_eq!(blobs.put(b"abc".to_vec()).await.unwrap(), hash);
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::write(&path, b"abd").unwrap();
        assert_eq!(blobs.read(&hash).await.unwrap(), None, "what's there isn't the blob");
        assert_eq!(blobs.put(b"abc".to_vec()).await.unwrap(), hash);
        assert_eq!(blobs.read(&hash).await.unwrap().as_deref(), Some(&b"abc"[..]));
    }

    #[derive(Default)]
    struct Counted(std::sync::Mutex<Vec<String>>);

    impl Repair for Counted {
        fn missing<'a>(&'a self, hash: &'a str) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            self.0.lock().unwrap().push(hash.to_owned());
            Box::pin(async { true })
        }
    }

    #[tokio::test]
    async fn a_missing_blob_is_reported_once_until_it_is_stored_again() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let counted = Arc::new(Counted::default());
        blobs.clone().on_missing(counted.clone(), Context::system());
        let hash = "a".repeat(64);
        for width in [None, Some(240), Some(480)] {
            let ask = Ask { max_width: width, ..Ask::default() };
            assert!(matches!(blobs.serve(&hash, &ask, []).await.unwrap(), Served::Missing));
        }
        assert_eq!(*counted.0.lock().unwrap(), [hash], "once, at whatever size");

        let stored = blobs.put(b"abc".to_vec()).await.unwrap();
        std::fs::remove_file(dir.path().join("blobs").join(&stored[..2]).join(&stored)).unwrap();
        blobs.serve(&stored, &Ask::default(), []).await.unwrap();
        blobs.put(b"abc".to_vec()).await.unwrap();
        std::fs::remove_file(dir.path().join("blobs").join(&stored[..2]).join(&stored)).unwrap();
        blobs.serve(&stored, &Ask::default(), []).await.unwrap();
        assert_eq!(counted.0.lock().unwrap().len(), 3, "stored again, then gone again: reported again");
    }

    #[tokio::test]
    async fn a_damaged_blob_is_removed_as_it_is_served() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let counted = Arc::new(Counted::default());
        blobs.on_missing(counted.clone(), Context::system());
        let hash = blobs.put(b"abc".to_vec()).await.unwrap();
        std::fs::write(dir.path().join("blobs").join(&hash[..2]).join(&hash), b"ab").unwrap();
        assert!(matches!(blobs.serve(&hash, &Ask::default(), []).await.unwrap(), Served::Missing));
        assert!(!blobs.read_exists(&hash).await, "gone, as it is");
        assert_eq!(*counted.0.lock().unwrap(), [hash], "and fetched again");
    }

    #[tokio::test]
    async fn after_a_start_a_damaged_blob_is_noticed_when_its_next_read() {
        let dir = tempfile::tempdir().unwrap();
        // The store as it is after a start.
        let started = || {
            let resizer = Resizer::new(Context::system(), dir.path().join("pictures"), jobs::CpuPool::new(1));
            Blobs::new(dir.path().join("blobs")).with_resizer(resizer)
        };
        let ask = |width| Ask { max_width: Some(width), ..Ask::default() };
        let blobs = started();
        let hash = blobs.put(crate::resize::tests::jpeg_of(1000, 1500)).await.unwrap();
        let Served::Picture { bytes: made, .. } = blobs.serve(&hash, &ask(300), []).await.unwrap() else {
            unreachable!("it's there")
        };
        let path = dir.path().join("blobs").join(&hash[..2]).join(&hash);
        std::fs::write(&path, b"damaged").unwrap();
        // A copy made of it while it was whole is still right.
        let blobs = started();
        let served = blobs.serve(&hash, &ask(300), []).await.unwrap();
        assert!(matches!(served, Served::Picture { bytes, .. } if bytes == made));
        assert!(matches!(blobs.serve(&hash, &ask(600), []).await.unwrap(), Served::Missing));
        assert!(!path.exists(), "removed, to be fetched again");
        assert!(matches!(blobs.serve(&hash, &ask(300), []).await.unwrap(), Served::Missing));
    }

    /// A repair that can't be recorded.
    struct Failing(std::sync::atomic::AtomicUsize);

    impl Repair for Failing {
        fn missing<'a>(&'a self, _: &'a str) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Box::pin(async { false })
        }
    }

    #[tokio::test]
    async fn a_repair_that_failed_is_tried_again_a_while_later() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let failing = Arc::new(Failing(std::sync::atomic::AtomicUsize::new(0)));
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        blobs.on_missing(failing.clone(), Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1))));
        let hash = "b".repeat(64);
        let tries = || failing.0.load(std::sync::atomic::Ordering::Relaxed);
        blobs.serve(&hash, &Ask::default(), []).await.unwrap();
        blobs.serve(&hash, &Ask::default(), []).await.unwrap();
        assert_eq!(tries(), 1, "not at each request");
        clock.advance(RETRY_AFTER);
        blobs.serve(&hash, &Ask::default(), []).await.unwrap();
        blobs.serve(&hash, &Ask::default(), []).await.unwrap();
        assert_eq!(tries(), 2, "once more, a while later");
        blobs.serve(&"d".repeat(64), &Ask::default(), []).await.unwrap();
        assert_eq!(tries(), 3, "another blob isn't kept waiting");
    }

    /// A repair that never ends: its request is dropped first.
    struct Endless(std::sync::atomic::AtomicUsize);

    impl Repair for Endless {
        fn missing<'a>(&'a self, _: &'a str) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Box::pin(std::future::pending())
        }
    }

    #[tokio::test]
    async fn a_repair_whose_request_ended_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        let endless = Arc::new(Endless(std::sync::atomic::AtomicUsize::new(0)));
        blobs.on_missing(endless.clone(), Context::system());
        let (hash, ask) = ("c".repeat(64), Ask::default());
        for _ in 0..2 {
            let served = blobs.serve(&hash, &ask, []);
            assert!(tokio::time::timeout(std::time::Duration::from_millis(20), served).await.is_err());
        }
        assert_eq!(endless.0.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn only_hashes_become_paths() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("secret"), b"no").unwrap();
        let blobs = Blobs::new(dir.path().join("blobs"));
        for bad in ["../secret", "", "ab", &"A".repeat(64), &format!("../{}", "a".repeat(61))] {
            assert_eq!(blobs.read(bad).await.unwrap(), None, "{bad}");
        }
        assert_eq!(blobs.read(&"a".repeat(64)).await.unwrap(), None, "a hash with no blob");
    }
}
