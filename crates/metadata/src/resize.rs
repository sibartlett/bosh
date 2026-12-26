//! Pictures resized to the size an app asks for (api.md#media-addresses,
//! jellyfin.md#pictures), decoded, resized and encoded in Rust
//! (practices.md#rust): `image` reads and writes them, `fast_image_resize`
//! scales them.
//!
//! - **Never larger**: a picture keeps its shape and is only ever made
//!   smaller. Asked for no size, or for one it's already within, it's
//!   served as it's stored.
//! - **A few sizes**: the width worked out from what's asked is rounded up
//!   to one of [`WIDTHS`], the quality to one of [`QUALITIES`] and a blur
//!   to one of [`BLURS`], so each picture has few variants however it's
//!   asked for.
//! - **Bounded work**: at most [`AT_ONCE`] pictures are resized at a time,
//!   on the processor pool; a picture's size is read from its header before
//!   it's decoded (not behind the pool's work, as a copy already made waits
//!   for it), and one over [`MAX_PIXELS`] is served as it's stored
//!   rather than decoded. So is one whose resize would hold more than
//!   [`MAX_HELD`] at once, the decoded picture and every copy made of it
//!   counted (a 16-bit picture near the cap). Decoding has its own limits
//!   too, and so has reading a header ([`open`]). Pictures not in the blob
//!   store are hashed at most [`HASHED_AT_ONCE`] at a time.
//! - **A variant that can't be made** (its picture is damaged, or too large,
//!   or makes its decoder panic) isn't tried again, nor logged again, until
//!   the next start (or [`FAILED_KEPT`] others can't be): the picture is
//!   served as it's stored.
//! - **After a start** no picture's size is known, and reading it reads and
//!   hashes the whole picture. A copy asked for by width alone is found
//!   without it ([`plan_by_width`]). For any other, the picture's size is
//!   kept beside its copies ([`size_record`]).
//! - **Card copies made ahead**: a poster or still fetched is made at
//!   [`CARD_WIDTHS`] beside the requests ([`Resizer::prepare`]), one at a
//!   time, so a grid's first screen is served from the cache rather than
//!   waiting for resizing.
//! - **Kept in `cache/pictures/`** (ops.md#the-data-folder), by the
//!   picture's SHA-256 and what was made of it, up to [`CACHE_LIMIT`] bytes:
//!   past it the least recently served go first, and none is kept more
//!   than 30 days after it was last served (ops.md#clean-up).
//! - **Formats**: a picture with see-through parts is written as a PNG, any
//!   other as a JPEG, unless `png` or `jpg` is asked for. WebP isn't
//!   written: only lossless WebP can be in Rust, and it's larger than a
//!   JPEG; a picture asked for as WebP comes as a JPEG or PNG, its
//!   `Content-Type` saying which.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::{Future, Ready};
use std::io::{self, Cursor, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use context::Context;
use fast_image_resize as fir;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::metadata::Orientation;
use image::{
    ColorType, DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits, RgbImage, RgbaImage,
};
use jobs::CpuPool;
use tokio::sync::Semaphore;
use tracing::Instrument;

use crate::blobs::{hash_of, is_hash};
use crate::picture::{self, Format};
use crate::plate::Bounds;
use crate::webp;

/// The widths a picture is made: what's asked for is rounded up to the
/// next, each at most a quarter wider than the one before.
pub const WIDTHS: &[u32] = &[160, 240, 320, 400, 480, 600, 720, 900, 1080, 1280, 1600, 1920, 2560, 3840];
/// The qualities a JPEG is written at.
pub const QUALITIES: &[u8] = &[60, 75, 90];
/// The quality when none is asked for, as Jellyfin's.
const QUALITY: u32 = 90;
/// The blurs a picture is given, in pixels.
pub const BLURS: &[u32] = &[5, 10, 20, 40];
/// The most pixels a picture may have to be decoded: about 6000 by 4000,
/// 96 MB as RGBA. Larger ones are served as they're stored.
pub const MAX_PIXELS: u64 = 24_000_000;
/// The longest side a picture may have to be decoded.
const MAX_SIDE: u32 = 16_384;
/// The most a decoder may allocate at once.
const MAX_ALLOC: u64 = 192 << 20;
/// What a picture is decoded within.
pub(crate) const BOUNDS: Bounds = Bounds { max_pixels: MAX_PIXELS, max_side: MAX_SIDE, max_alloc: MAX_ALLOC };
/// The most one resize may hold at once: the decoded picture, its 8-bit
/// copy (for a 16-bit or grey one) and what's made of it. A picture that
/// would need more is served as it's stored.
pub const MAX_HELD: u64 = 192 << 20;
/// Pictures resized at once: a few tens of MB each for a poster or a
/// backdrop, [`MAX_HELD`] at most.
pub const AT_ONCE: usize = 2;
/// Pictures not in the blob store (a profile's, a logo, at most 1 MB
/// each) hashed at once, off the async threads.
pub const HASHED_AT_ONCE: usize = 2;
/// The widths a poster's or still's card copies are made at as it's
/// fetched: what the web client's cards ask for at 1x and 2x
/// (DESIGN.md#poster).
pub const CARD_WIDTHS: &[u32] = &[240, 480];
/// Pictures waiting for their card copies; past this, those fetched are
/// made as they're first asked for.
const PREPARED_AT_MOST: usize = 256;
/// The most bytes `cache/pictures/` holds.
pub const CACHE_LIMIT: u64 = 1 << 30;
/// How long a variant nobody asks for is kept.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How stale a variant's time may be before serving it records the time
/// again: once a day at most.
const TOUCHED: Duration = Duration::from_secs(24 * 60 * 60);
/// The most pictures whose size is remembered, so a variant already made
/// is served without reading its picture.
const SIZES_KEPT: usize = 20_000;
/// The most variants and covers remembered as ones that can't be made.
const FAILED_KEPT: usize = 4096;
/// What ends the name of a picture's size in the cache, after its hash.
const SIZE: &str = "-size";
/// A size's bytes, near enough: they're counted without asking the disk.
const SIZE_LENGTH: u64 = 75;
/// How long something in the cache that seems left behind stays there: it
/// may still be being written, or what it's for still being made.
const LEFT: Duration = Duration::from_secs(60 * 60);

/// What an app asks of a picture. Every size is a bound: none makes it
/// larger, and its shape is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ask {
    /// At most this wide (Jellyfin's `width`, which Jellyfin itself would
    /// stretch to).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// Large enough to cover this box, within the other bounds.
    pub fill_width: Option<u32>,
    pub fill_height: Option<u32>,
    /// 1 to 100.
    pub quality: Option<u32>,
    pub format: Want,
    /// A blur's radius, in pixels.
    pub blur: Option<u32>,
}

/// The format asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Want {
    /// PNG for a picture with see-through parts, else JPEG.
    #[default]
    Any,
    Jpeg,
    Png,
}

impl Want {
    /// As Jellyfin names formats (`Jpg`, `Png`, `Webp`…), in any case. Those
    /// that aren't written are [`Want::Any`].
    pub fn named(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Self::Jpeg,
            "png" => Self::Png,
            _ => Self::Any,
        }
    }

    fn letter(self) -> char {
        match self {
            Self::Any => 'a',
            Self::Jpeg => 'j',
            Self::Png => 'p',
        }
    }
}

impl Ask {
    /// The `ETag` of what's made of the picture `source` names (its hash,
    /// or another tag of its bytes): the same each time it's asked for the
    /// same way, so an app holding it is answered without reading anything.
    pub fn etag(&self, source: &str) -> String {
        if self.is_plain() {
            return format!("\"{source}\"");
        }
        let n = |v: Option<u32>| v.map_or(String::new(), |v| v.to_string());
        format!(
            "\"{source}-{}.{}.{}.{}.{}.{}.{}.{}.{}\"",
            n(self.width),
            n(self.height),
            n(self.max_width),
            n(self.max_height),
            n(self.fill_width),
            n(self.fill_height),
            n(self.quality),
            n(self.blur),
            self.format.letter(),
        )
    }

    /// Whether it asks for nothing that changes a picture.
    fn is_plain(&self) -> bool {
        [self.width, self.height, self.max_width, self.max_height, self.fill_width, self.fill_height, self.blur]
            .iter()
            .all(|v| v.is_none_or(|v| v == 0))
    }
}

/// Whether a request's `If-None-Match` values name `etag`: compared weakly,
/// as `If-None-Match` is.
pub fn unchanged<'a>(if_none_match: impl IntoIterator<Item = &'a str>, etag: &str) -> bool {
    if_none_match
        .into_iter()
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|tag| tag.strip_prefix("W/").unwrap_or(tag) == etag || tag == "*")
}

/// What's made of a picture of `width` by `height` for an [`Ask`]; `None`
/// to serve it as it's stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    width: u32,
    quality: u8,
    blur: u32,
    want: Want,
}

impl Plan {
    /// Its name among a picture's variants.
    fn name(&self) -> String {
        format!("w{}-q{}-b{}-{}", self.width, self.quality, self.blur, self.want.letter())
    }
}

fn plan(width: u32, height: u32, ask: &Ask) -> Option<Plan> {
    if ask.is_plain() || width == 0 || height == 0 {
        return None;
    }
    let given = |v: Option<u32>| v.filter(|v| *v > 0).map(f64::from);
    let least = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let (w, h) = (f64::from(width), f64::from(height));
    // Covering the fill box, if one is given; then within every bound;
    // never larger.
    let mut scale = match (given(ask.fill_width), given(ask.fill_height)) {
        (None, None) => 1.0,
        (fw, fh) => (fw.unwrap_or(0.0) / w).max(fh.unwrap_or(0.0) / h),
    };
    if let Some(most) = least(given(ask.width), given(ask.max_width)) {
        scale = scale.min(most / w);
    }
    if let Some(most) = least(given(ask.height), given(ask.max_height)) {
        scale = scale.min(most / h);
    }
    let scale = scale.min(1.0);
    // Rounded, at least a pixel, at most the picture's.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let wanted = ((w * scale).round() as u32).clamp(1, width);
    let snapped = WIDTHS.iter().copied().find(|step| *step >= wanted).unwrap_or(width).min(width);
    let blur = ask.blur.filter(|b| *b > 0).map_or(0, |b| BLURS.iter().copied().find(|s| *s >= b).unwrap_or(40));
    // As large as it is and not blurred, it's as it's stored, whatever
    // format is asked for: apps take each of the four.
    if snapped == width && blur == 0 {
        return None;
    }
    let quality = match ask.quality.unwrap_or(QUALITY) {
        ..=67 => QUALITIES[0],
        68..=82 => QUALITIES[1],
        _ => QUALITIES[2],
    };
    Some(Plan { width: snapped, quality, blur, want: ask.format })
}

/// The plan for `ask` when only widths bound it, for a picture wide enough
/// that they make it smaller: its size isn't needed to know it. A variant
/// kept under this plan's name is what [`plan`] gives for the picture's real
/// size: one is only named by one of [`WIDTHS`] when its picture is at least
/// that wide. With a height asked for, the picture's shape decides, so
/// there's none.
fn plan_by_width(ask: &Ask) -> Option<Plan> {
    if [ask.height, ask.max_height, ask.fill_height].iter().any(|v| v.is_some_and(|v| v > 0)) {
        return None;
    }
    plan(u32::MAX, u32::MAX, ask).filter(|plan| WIDTHS.contains(&plan.width))
}

/// A picture to serve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub bytes: Vec<u8>,
    /// What its bytes are; `None` for a stored picture that isn't one of
    /// the formats (damaged in the data folder).
    pub format: Option<Format>,
    /// The variant's name; `None` when it's the picture as it's stored.
    pub variant: Option<String>,
}

impl Made {
    fn stored(bytes: Vec<u8>) -> Self {
        Self { format: Format::of(&bytes), bytes, variant: None }
    }

    fn stored_arc(bytes: Arc<Vec<u8>>) -> Self {
        Self::stored(Arc::try_unwrap(bytes).unwrap_or_else(|shared| shared.as_ref().clone()))
    }
}

/// Makes and keeps resized pictures. Cheap to clone.
#[derive(Clone)]
pub struct Resizer {
    inner: Arc<Inner>,
}

struct Inner {
    /// The clock for the cache's ages; none without a cache.
    context: Option<Context>,
    /// `cache/pictures`; none keeps nothing.
    cache: Option<PathBuf>,
    /// The processor pool; none runs the work on Tokio's blocking threads,
    /// as tests do.
    cpu: Option<CpuPool>,
    permits: Arc<Semaphore>,
    /// Hashing pictures: those not in the blob store, and the store's own
    /// as they're read and checked.
    hashing: Arc<Semaphore>,
    /// Card copies made ahead: one at a time, so requests keep a turn.
    ahead: Arc<Semaphore>,
    /// Pictures waiting for their card copies.
    waiting: Arc<Semaphore>,
    limit: u64,
    /// The bytes the cache holds, as far as is known.
    used: AtomicU64,
    /// The bytes ever written to it, so what's written while it's being
    /// cleaned is counted.
    written: AtomicU64,
    /// When it was last cleaned, in seconds since 1970; 0 before the first
    /// time, which counts what's there.
    cleaned: AtomicU64,
    /// Whether `used` has been counted since the server started.
    counted: AtomicBool,
    pruning: AtomicBool,
    /// Told when a cleaning ends.
    pruned: tokio::sync::Notify,
    /// The variants being made, so two requests for one make it once.
    making: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    /// Pictures' sizes, by their hash.
    sizes: Mutex<Remembered<Size>>,
    /// The variants that couldn't be made, by name (and the covers, by
    /// key): they won't be the next time either.
    failed: Mutex<Remembered<()>>,
}

/// A picture's size as it's seen (turned as its EXIF says).
#[derive(Debug, Clone, Copy)]
struct Size {
    width: u32,
    height: u32,
    /// Whether it's been written to the cache, so it isn't at each request.
    written: bool,
}

/// What's remembered of pictures, and the order it was first remembered in:
/// past `most`, the oldest is forgotten first, not the least used, so a
/// request reading one takes no write.
struct Remembered<T> {
    seen: HashMap<String, T>,
    order: VecDeque<String>,
    most: usize,
}

impl<T> Remembered<T> {
    fn at_most(most: usize) -> Self {
        Self { seen: HashMap::new(), order: VecDeque::new(), most }
    }

    fn insert(&mut self, key: &str, value: T) {
        if self.seen.insert(key.to_owned(), value).is_none() {
            self.order.push_back(key.to_owned());
        }
        while self.seen.len() > self.most {
            let Some(oldest) = self.order.pop_front() else { break };
            self.seen.remove(&oldest);
        }
    }
}

impl fmt::Debug for Resizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resizer").field("cache", &self.inner.cache).field("limit", &self.inner.limit).finish()
    }
}

impl Resizer {
    /// One keeping its variants in `cache` (`<data>/cache/pictures`), made
    /// on `cpu`.
    pub fn new(context: Context, cache: impl Into<PathBuf>, cpu: CpuPool) -> Self {
        Self::make(Some(context), Some(cache.into()), Some(cpu), CACHE_LIMIT)
    }

    /// One that keeps nothing, and works on Tokio's blocking threads: for
    /// tests, and a blob store nobody gave one.
    pub fn uncached() -> Self {
        Self::make(None, None, None, 0)
    }

    /// The same, holding at most `limit` bytes.
    #[must_use]
    pub fn with_limit(self, limit: u64) -> Self {
        let inner = &self.inner;
        Self::make(inner.context.clone(), inner.cache.clone(), inner.cpu.clone(), limit)
    }

    fn make(context: Option<Context>, cache: Option<PathBuf>, cpu: Option<CpuPool>, limit: u64) -> Self {
        let at_once = cpu.as_ref().map_or(AT_ONCE, |cpu| cpu.threads().clamp(1, AT_ONCE));
        Self {
            inner: Arc::new(Inner {
                context,
                cache,
                cpu,
                permits: Arc::new(Semaphore::new(at_once)),
                hashing: Arc::new(Semaphore::new(HASHED_AT_ONCE)),
                ahead: Arc::new(Semaphore::new(1)),
                waiting: Arc::new(Semaphore::new(PREPARED_AT_MOST)),
                limit,
                used: AtomicU64::new(0),
                written: AtomicU64::new(0),
                cleaned: AtomicU64::new(0),
                counted: AtomicBool::new(false),
                pruned: tokio::sync::Notify::new(),
                pruning: AtomicBool::new(false),
                making: Mutex::new(HashMap::new()),
                sizes: Mutex::new(Remembered::at_most(SIZES_KEPT)),
                failed: Mutex::new(Remembered::at_most(FAILED_KEPT)),
            }),
        }
    }

    /// Runs `work`, which hashes a picture, off the async threads but not
    /// behind the processor pool's queue: [`HASHED_AT_ONCE`] at a time,
    /// each holding its turn to the end, even if its caller goes away.
    pub(crate) async fn hashed<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> io::Result<T> {
        let turn = self.inner.hashing.clone().acquire_owned().await.map_err(io::Error::other)?;
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            work()
        })
        .await
        .map_err(io::Error::other)
    }

    /// `bytes`, made as `ask` asks: for a picture that isn't in the blob
    /// store (a profile's, a channel's logo).
    pub async fn bytes(&self, bytes: Vec<u8>, ask: &Ask) -> io::Result<Made> {
        if ask.is_plain() {
            return Ok(Made::stored(bytes));
        }
        let (hash, bytes) = self.hashed(move || (hash_of(&bytes), bytes)).await?;
        let source = Source::<Ready<_>> { load: None, bytes: Some(Some(Arc::new(bytes))) };
        let made = self.made_from(&hash, ask, source).await?;
        Ok(made.unwrap_or_else(|| Made::stored(Vec::new())))
    }

    /// The picture whose SHA-256 is `hash`, made as `ask` asks: from the
    /// cache, or from what `load` reads (`None` when there's no picture).
    pub async fn made<F>(&self, hash: &str, ask: &Ask, load: F) -> io::Result<Option<Made>>
    where
        F: Future<Output = io::Result<Option<Vec<u8>>>>,
    {
        self.made_from(hash, ask, Source { load: Some(load), bytes: None }).await
    }

    async fn made_from<F>(&self, hash: &str, ask: &Ask, mut source: Source<F>) -> io::Result<Option<Made>>
    where
        F: Future<Output = io::Result<Option<Vec<u8>>>>,
    {
        if ask.is_plain() || !is_hash(hash) {
            return Ok(source.take().await?.map(Made::stored_arc));
        }
        let by_width = plan_by_width(ask);
        // Its size on the disk saves reading the picture: no use when it's
        // been read, or the copy's name is known without it.
        let on_disk = by_width.is_none() && source.bytes.is_none();
        let known = self.inner.sizes.lock().unwrap_or_else(PoisonError::into_inner).seen.get(hash).copied();
        let kept = if known.is_none() && on_disk { self.kept_size(hash).await } else { None };
        let size = match known.or(kept) {
            Some(size) => size,
            None => {
                if let Some(plan) = by_width
                    && let Some(made) = self.kept(&format!("{hash}-{}", plan.name())).await
                {
                    return Ok(Some(made));
                }
                let Some(bytes) = source.get().await? else { return Ok(None) };
                // Its header's: quick, and a copy already made waits for it.
                let Some((width, height)) = self.run_soon(move || seen_size(&bytes)).await? else {
                    return Ok(source.take().await?.map(Made::stored_arc));
                };
                let size = Size { width, height, written: false };
                self.remember(hash, size);
                size
            }
        };
        let Size { width, height, written } = size;
        let too_big = u64::from(width) * u64::from(height) > MAX_PIXELS || width.max(height) > MAX_SIDE;
        let Some(plan) = plan(width, height, ask).filter(|_| !too_big) else {
            return Ok(source.take().await?.map(Made::stored_arc));
        };
        let name = format!("{hash}-{}", plan.name());
        if self.has_failed(&name) {
            return Ok(source.take().await?.map(Made::stored_arc));
        }
        if let Some(made) = self.kept(&name).await {
            if on_disk && !written {
                self.keep_size(hash, size).await;
            }
            return Ok(Some(made));
        }
        // Made once, however many ask at once.
        let making = self.making(&name).lock_owned().await;
        if self.has_failed(&name) {
            return Ok(source.take().await?.map(Made::stored_arc));
        }
        if let Some(made) = self.kept(&name).await {
            return Ok(Some(made));
        }
        let Some(bytes) = source.get().await? else { return Ok(None) };
        // Made and kept by a task of its own, holding its turn to the end:
        // a request given up on doesn't free its turn while the picture is
        // still being made, and what it made is kept for the next.
        let resizer = self.clone();
        let (task_name, task_hash) = (name.clone(), hash.to_owned());
        // Given up on while still waiting its turn (the request, and so
        // `_waiting`, dropped), it's never made; once its turn comes, it's
        // made and kept.
        let (_waiting, given_up) = tokio::sync::oneshot::channel::<()>();
        let work = async move {
            let _making = making;
            let turn = tokio::select! {
                biased;
                turn = resizer.inner.permits.clone().acquire_owned() => turn.map_err(io::Error::other)?,
                _ = given_up => return Err(io::Error::other("given up on")),
            };
            let made = resizer
                .run(move || {
                    let _turn = turn;
                    caught(|| render(&bytes, plan)).unwrap_or(Err(RenderError::Panicked))
                })
                .await?;
            match &made {
                Ok((made, _)) => {
                    resizer.keep(&task_name, made, true).await;
                    // Again if it was before: it goes with a picture's last
                    // copy, and this may be its first since.
                    if on_disk || written {
                        resizer.keep_size(&task_hash, size).await;
                    }
                }
                // Before the next to ask for it has its turn (`_making`).
                Err(_) => resizer.failed(&task_name),
            }
            Ok::<_, io::Error>(made)
        };
        let task = tokio::spawn(work.in_current_span());
        // Not made, it's served as it's stored.
        match task.await.map_err(io::Error::other).flatten() {
            Ok(Ok((made, format))) => {
                return Ok(Some(Made { bytes: made, format: Some(format), variant: Some(name) }));
            }
            Ok(Err(err)) if err.is_expected() => tracing::debug!(hash, "a picture is served as it is: {err}"),
            Ok(Err(err)) => tracing::warn!(hash, "a picture can't be resized, so it's served as it is: {err}"),
            // The pool is stopping, say: it's tried again.
            Err(err) => tracing::warn!(hash, "a picture can't be resized now, so it's served as it is: {err}"),
        }
        Ok(source.take().await?.map(Made::stored_arc))
    }

    /// Makes the picture whose SHA-256 is `hash`, seen `size`, at each of
    /// `widths` beside the requests, and keeps what's made, so it's served
    /// from the cache when it's first asked for: a card's copies, made as
    /// its picture is fetched. Its bytes are read by `load` when its turn
    /// comes, one picture at a time, each made in a resize's turn as a
    /// request's is. Nothing is made without a cache, when
    /// [`PREPARED_AT_MOST`] wait already, nor once the cache is nearly
    /// full (or before what it holds is counted): those are made when
    /// asked for, so copies made ahead never fill it themselves.
    pub fn prepare<F, Fut>(&self, hash: &str, size: (u32, u32), widths: &'static [u32], load: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = io::Result<Option<Vec<u8>>>> + Send + 'static,
    {
        let (width, height) = size;
        let too_big = u64::from(width) * u64::from(height) > MAX_PIXELS || width.max(height) > MAX_SIDE;
        if self.inner.cache.is_none() || !is_hash(hash) || too_big {
            return;
        }
        if self.inner.counted.load(Ordering::Acquire) && self.nearly_full() {
            return;
        }
        let Ok(waiting) = self.inner.waiting.clone().try_acquire_owned() else {
            return;
        };
        self.remember(hash, Size { width, height, written: false });
        let (resizer, hash) = (self.clone(), hash.to_owned());
        tokio::spawn(async move {
            let _waiting = waiting;
            let Ok(_turn) = resizer.inner.ahead.clone().acquire_owned().await else { return };
            // What the cache holds is counted by cleaning it, the first
            // time: here, or by a request's cleaning, waited for.
            if !resizer.inner.counted.load(Ordering::Acquire) {
                let pruned = resizer.inner.pruned.notified();
                tokio::pin!(pruned);
                pruned.as_mut().enable();
                if resizer.inner.pruning.swap(true, Ordering::AcqRel) {
                    pruned.await;
                } else {
                    resizer.prune().await;
                }
            }
            if resizer.nearly_full() {
                return;
            }
            let asks: Vec<(Ask, PathBuf)> = widths
                .iter()
                .filter_map(|w| {
                    let ask = Ask { max_width: Some(*w), ..Ask::default() };
                    let plan = plan(width, height, &ask)?;
                    Some((ask, resizer.path_of(&format!("{hash}-{}", plan.name()))?))
                })
                .collect();
            // Those already made aren't read, nor made again.
            let asks = tokio::task::spawn_blocking(move || {
                asks.into_iter().filter(|(_, path)| !path.is_file()).map(|(ask, _)| ask).collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            if asks.is_empty() {
                return;
            }
            let bytes = match load().await {
                Ok(Some(bytes)) => Arc::new(bytes),
                Ok(None) => return,
                Err(err) => {
                    tracing::debug!(hash, "a picture's card copies can't be made: {err}");
                    return;
                }
            };
            let mut bytes = Some(bytes);
            let last = asks.len() - 1;
            for (i, ask) in asks.into_iter().enumerate() {
                // Share the original across widths. The last can take it even on a fallback.
                let bytes = if i == last { bytes.take() } else { bytes.clone() };
                let Some(bytes) = bytes else { return };
                let source = Source::<Ready<_>> { load: None, bytes: Some(Some(bytes)) };
                if let Err(err) = resizer.made_from(&hash, &ask, source).await {
                    tracing::debug!(hash, "a picture's card copy can't be made: {err}");
                }
            }
        });
    }

    /// Whether copies made ahead would fill the cache: past 95%, above
    /// the 90% it's cleaned down to, so they never set off its cleaning
    /// themselves.
    fn nearly_full(&self) -> bool {
        self.inner.used.load(Ordering::Relaxed) > self.inner.limit / 20 * 19
    }

    /// Remembers a picture's size: still as one written, if it was.
    fn remember(&self, hash: &str, mut size: Size) {
        let mut sizes = self.inner.sizes.lock().unwrap_or_else(PoisonError::into_inner);
        size.written |= sizes.seen.get(hash).is_some_and(|known| known.written);
        sizes.insert(hash, size);
    }

    /// Remembers that what `name` names (a variant, or a cover's key) can't
    /// be made.
    pub(crate) fn failed(&self, name: &str) {
        self.inner.failed.lock().unwrap_or_else(PoisonError::into_inner).insert(name, ());
    }

    /// Whether `name` is remembered as one that can't be made.
    pub(crate) fn has_failed(&self, name: &str) -> bool {
        self.inner.failed.lock().unwrap_or_else(PoisonError::into_inner).seen.contains_key(name)
    }

    fn making(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut making = self.inner.making.lock().unwrap_or_else(PoisonError::into_inner);
        making.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = making.get(name).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        making.insert(name.to_owned(), Arc::downgrade(&lock));
        lock
    }

    /// Runs `f` on the processor pool pictures are made on (on a blocking
    /// thread when there's none, as in tests): for other work on pictures
    /// kept here, such as reading a logo's plate.
    pub async fn run<T, F>(&self, f: F) -> io::Result<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        match &self.inner.cpu {
            Some(cpu) => cpu.run(f).await.map_err(io::Error::other),
            None => tokio::task::spawn_blocking(f).await.map_err(io::Error::other),
        }
    }

    /// [`Self::run`] for quick work a request waits for: not behind the
    /// pool's queue, which a scan's pictures fill ([`CpuPool::run_soon`]).
    async fn run_soon<T, F>(&self, f: F) -> io::Result<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        match &self.inner.cpu {
            Some(cpu) => cpu.run_soon(f).await.map_err(io::Error::other),
            None => tokio::task::spawn_blocking(f).await.map_err(io::Error::other),
        }
    }

    fn path_of(&self, name: &str) -> Option<PathBuf> {
        let cache = self.inner.cache.as_ref()?;
        // Names are a hash and the plan's letters and digits: never a path.
        if !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') || name.len() < 2 {
            return None;
        }
        Some(cache.join(&name[..2]).join(name))
    }

    fn now(&self) -> Option<SystemTime> {
        self.inner.context.as_ref().map(|c| c.clock().now())
    }

    /// A variant already made, if it's whole.
    async fn kept(&self, name: &str) -> Option<Made> {
        let bytes = self.cached(name, |bytes| whole(&bytes).then_some(bytes)).await?;
        Some(Made { format: Format::of(&bytes), bytes, variant: Some(name.to_owned()) })
    }

    /// The size of the picture `hash`, if it's on the disk, and remembers it.
    async fn kept_size(&self, hash: &str) -> Option<Size> {
        let of = hash.to_owned();
        let read = move |record: Vec<u8>| read_size(&of, &record);
        let (width, height) = self.cached(&format!("{hash}{SIZE}"), read).await?;
        let size = Size { width, height, written: true };
        self.remember(hash, size);
        Some(size)
    }

    /// Puts the size of the picture `hash` on the disk, for the next start.
    /// Not tried again at each request if it can't be.
    async fn keep_size(&self, hash: &str, size: Size) {
        self.remember(hash, Size { written: true, ..size });
        let record = size_record(hash, size.width, size.height);
        self.keep(&format!("{hash}{SIZE}"), record.as_bytes(), false).await;
    }

    /// What `read` makes of the file `name` in the cache; its time is
    /// recorded again, so the cache keeps what's served. One that `read`
    /// makes nothing of (cut short by a power cut, say) is removed.
    async fn cached<T: Send + 'static>(
        &self,
        name: &str,
        read: impl FnOnce(Vec<u8>) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let path = self.path_of(name)?;
        let now = self.now()?;
        self.clean_daily(now);
        let read = tokio::task::spawn_blocking(move || {
            let Some(made) = read(std::fs::read(&path).ok()?) else {
                let _ = std::fs::remove_file(&path);
                return None;
            };
            let stale = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > TOUCHED));
            if stale && let Ok(file) = std::fs::File::options().append(true).open(&path) {
                let _ = file.set_modified(now);
            }
            Some(made)
        });
        read.await.ok().flatten()
    }

    /// Keeps a variant just made, or a picture's size, as `name`, written
    /// whole or not at all: after a power cut too if `synced`.
    async fn keep(&self, name: &str, bytes: &[u8], synced: bool) {
        let Some(path) = self.path_of(name) else { return };
        let len = bytes.len() as u64;
        if len > self.inner.limit / 4 {
            return;
        }
        let Some(now) = self.now() else { return };
        let bytes = bytes.to_vec();
        let written =
            tokio::task::spawn_blocking(move || write(&path, &bytes, now, synced)).await.map_err(io::Error::other);
        match written.and_then(|w| w) {
            Ok(()) => {
                self.inner.written.fetch_add(len, Ordering::Relaxed);
                let used = self.inner.used.fetch_add(len, Ordering::Relaxed) + len;
                if used > self.inner.limit {
                    self.clean();
                }
            }
            Err(err) => tracing::warn!("a resized picture can't be kept in the cache: {err}"),
        }
    }

    /// Cleans the cache beside the requests when it hasn't been for a day,
    /// as when the server starts.
    fn clean_daily(&self, now: SystemTime) {
        let secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if secs.saturating_sub(self.inner.cleaned.load(Ordering::Relaxed)) > TOUCHED.as_secs() {
            self.clean();
        }
    }

    /// Cleans the cache beside the requests, unless it's being cleaned.
    fn clean(&self) {
        if !self.inner.pruning.swap(true, Ordering::AcqRel) {
            let resizer = self.clone();
            tokio::spawn(async move { resizer.prune().await });
        }
    }

    /// Removes variants not served in 30 days, then the least recently
    /// served until the cache is a tenth under its limit.
    async fn prune(&self) {
        if let (Some(cache), Some(now)) = (self.inner.cache.clone(), self.now()) {
            let secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            self.inner.cleaned.store(secs, Ordering::Relaxed);
            let limit = self.inner.limit;
            let before = self.inner.written.load(Ordering::Relaxed);
            match tokio::task::spawn_blocking(move || prune(&cache, now, limit)).await {
                // What was written meanwhile may be counted twice: the
                // cache is cleaned a little early, never late.
                Ok(left) => {
                    let since = self.inner.written.load(Ordering::Relaxed).saturating_sub(before);
                    self.inner.used.store(left + since, Ordering::Relaxed);
                }
                Err(err) => tracing::warn!("the picture cache can't be cleaned: {err}"),
            }
        }
        // Counted, or as well as it can be: a cleaning that failed isn't
        // tried again by each copy made ahead.
        self.inner.counted.store(true, Ordering::Release);
        self.inner.pruning.store(false, Ordering::Release);
        self.inner.pruned.notify_waiters();
    }
}

/// A picture's format and size as it's seen: as its header says, turned as
/// its EXIF says (a phone's photo is often stored on its side), as
/// resizing turns it; `None` if its header can't be read. Nothing is
/// decoded. What the catalog records of a picture's size. One whose decoder
/// can't read its header, or panics as it does, isn't turned.
pub fn seen(bytes: &[u8]) -> Option<(Format, u32, u32)> {
    let (format, width, height) = picture::read(bytes)?;
    let turned = caught(|| turned(bytes, format));
    Some(if turned == Some(true) { (format, height, width) } else { (format, width, height) })
}

/// Whether a picture's EXIF turns it on its side.
fn turned(bytes: &[u8], format: Format) -> bool {
    open(bytes, format, BOUNDS).is_ok_and(|opened| on_its_side(opened.orientation))
}

/// Reads a picture's header as [`seen`] does, but panics where its decoder
/// does: for the fuzz test that looks for one.
#[cfg(feature = "test-util")]
pub fn read_header(bytes: &[u8]) {
    if let Some((format, _, _)) = picture::read(bytes) {
        turned(bytes, format);
    }
}

/// Decodes a picture as resizing it does: for the fuzz tests of what its
/// decoder holds.
#[cfg(feature = "test-util")]
pub fn read_whole(bytes: &[u8]) {
    if let Some((format, width, height)) = picture::read(bytes)
        && u64::from(width) * u64::from(height) <= MAX_PIXELS
        && let Ok(opened) = open(bytes, format, BOUNDS)
    {
        let _ = opened.decode();
    }
}

/// Counts a WebP's tables as decoding it does: for the fuzz test that looks
/// for a panic.
#[cfg(feature = "test-util")]
pub fn count_tables(bytes: &[u8]) {
    if picture::read(bytes).is_some_and(|(_, w, h)| u64::from(w) * u64::from(h) <= MAX_PIXELS) {
        webp::tables(bytes);
    }
}

/// A lossless WebP of 500 by 750 whose decoder would hold `groups` times
/// 87 KB for its tables.
#[cfg(feature = "test-util")]
pub fn webp_with_tables(groups: u32) -> Vec<u8> {
    webp::written::with_tables(groups)
}

fn seen_size(bytes: &[u8]) -> Option<(u32, u32)> {
    seen(bytes).map(|(_, width, height)| (width, height))
}

/// Whether turning a picture as `orientation` says swaps its width and
/// height.
pub(crate) fn on_its_side(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    )
}

/// Runs `work`, which reads a picture someone else made: `None` if it
/// panics, as a decoder's fault may make it. (The server's panic hook has
/// logged it.)
pub(crate) fn caught<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}

/// A picture with its header read ([`open`]), to be decoded.
pub(crate) struct Opened<'a, D> {
    bytes: &'a [u8],
    format: Format,
    decoder: D,
    /// How its EXIF says to turn it.
    pub(crate) orientation: Orientation,
}

impl<D: ImageDecoder> Opened<'_, D> {
    /// Its size as it's stored.
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        self.decoder.dimensions()
    }

    pub(crate) fn color_type(&self) -> ColorType {
        self.decoder.color_type()
    }

    /// The bytes it takes decoded.
    pub(crate) fn total_bytes(&self) -> u64 {
        self.decoder.total_bytes()
    }

    /// Decodes it, not turned. Refuses one whose decoder would hold more
    /// than [`webp::MAX_TABLES`] beside the picture, which its size says
    /// nothing of.
    pub(crate) fn decode(self) -> Result<DynamicImage, RenderError> {
        if self.format == Format::Webp && webp::tables(self.bytes).ok_or(RenderError::Tables)? > webp::MAX_TABLES {
            return Err(RenderError::TooLarge);
        }
        Ok(DynamicImage::from_decoder(self.decoder)?)
    }
}

/// Reads a picture's header: every picture decoded is opened here. Whatever
/// a header says, reading it takes memory of a few times the picture's own bytes, and time that grows
/// no faster than they do. It may panic ([`caught`]). Of `bounds`, the
/// pixels are the caller's to check.
pub(crate) fn open(bytes: &[u8], format: Format, bounds: Bounds) -> Result<Opened<'_, impl ImageDecoder>, RenderError> {
    #[cfg(test)]
    tests::panic_on_purpose(bytes);
    if format == Format::Jpeg && picture::slow_jpeg(bytes) {
        return Err(RenderError::Slow);
    }
    if format == Format::Webp && picture::webp_overflows(bytes) {
        return Err(RenderError::TooLarge);
    }
    let read = if format == Format::Png { picture::png_without_extras(bytes) } else { Cow::Borrowed(bytes) };
    let mut reader = ImageReader::with_format(
        Cursor::new(read),
        match format {
            Format::Jpeg => image::ImageFormat::Jpeg,
            Format::Png => image::ImageFormat::Png,
            Format::Webp => image::ImageFormat::WebP,
            Format::Gif => image::ImageFormat::Gif,
        },
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(bounds.max_side);
    limits.max_image_height = Some(bounds.max_side);
    limits.max_alloc = Some(bounds.max_alloc);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = match format {
        // Its decoder makes room for as much EXIF as the file says it has,
        // up to 4 GB, before it reads any.
        Format::Webp => picture::webp_exif(bytes).and_then(Orientation::from_exif_chunk),
        _ => decoder.orientation().ok(),
    };
    Ok(Opened { bytes, format, decoder, orientation: orientation.unwrap_or(Orientation::NoTransforms) })
}

/// Whether a variant is all there: a JPEG to its end marker, a PNG to its
/// `IEND` chunk (the only formats written).
fn whole(bytes: &[u8]) -> bool {
    const IEND: &[u8] = b"\0\0\0\0IEND\xAE\x42\x60\x82";
    match Format::of(bytes) {
        Some(Format::Jpeg) => bytes.ends_with(&[0xFF, 0xD9]),
        Some(Format::Png) => bytes.ends_with(IEND),
        _ => false,
    }
}

/// The bytes a picture is made from, read when they're first needed.
struct Source<F> {
    load: Option<F>,
    bytes: Option<Option<Arc<Vec<u8>>>>,
}

impl<F: Future<Output = io::Result<Option<Vec<u8>>>>> Source<F> {
    /// The bytes, shared.
    async fn get(&mut self) -> io::Result<Option<Arc<Vec<u8>>>> {
        if self.bytes.is_none() {
            let load = self.load.take().ok_or_else(|| io::Error::other("a picture read twice"))?;
            self.bytes = Some(load.await?.map(Arc::new));
        }
        Ok(self.bytes.clone().flatten())
    }

    async fn take(&mut self) -> io::Result<Option<Arc<Vec<u8>>>> {
        self.get().await?;
        Ok(self.bytes.take().flatten())
    }
}

/// A picture's size as it's kept in the cache: the size, and a sum of it and
/// the picture's hash, so one damaged, or another picture's, isn't taken.
fn size_record(hash: &str, width: u32, height: u32) -> String {
    let size = format!("{width}x{height}");
    let sum = hash_of(format!("{hash} {size}").as_bytes());
    format!("{size} {sum}")
}

/// The size a [`size_record`] of the picture `hash` gives.
fn read_size(hash: &str, record: &[u8]) -> Option<(u32, u32)> {
    let record = std::str::from_utf8(record).ok()?;
    let (width, height) = record.split_once(' ')?.0.split_once('x')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    (record == size_record(hash, width, height)).then_some((width, height))
}

/// Writes a file of the cache, its time the clock's; on the disk before it's
/// in place if `synced`.
fn write(path: &Path, bytes: &[u8], now: SystemTime, synced: bool) -> io::Result<()> {
    let folder = path.parent().ok_or_else(|| io::Error::other("a variant's path has no folder"))?;
    std::fs::create_dir_all(folder)?;
    let mut file = tempfile::Builder::new().prefix(".new-").tempfile_in(folder)?;
    file.write_all(bytes)?;
    file.as_file().set_modified(now)?;
    // So a power cut never leaves a variant cut short under its name.
    if synced {
        file.as_file().sync_all()?;
    }
    match file.persist(path) {
        Ok(_) => Ok(()),
        // Windows won't rename over an open file: one already there is as
        // good.
        Err(_) if path.is_file() => Ok(()),
        Err(err) => Err(err.error),
    }
}

/// Cleans `cache` and answers the bytes left in it. A picture's size goes
/// with the last of its copies, however long ago it was read: it's no use
/// without them, and is remembered while the server runs.
fn prune(cache: &Path, now: SystemTime, limit: u64) -> u64 {
    let (mut kept, mut sizes) = (Vec::new(), Vec::new());
    let folders = std::fs::read_dir(cache).into_iter().flatten().flatten();
    for entry in folders.flat_map(|folder| std::fs::read_dir(folder.path()).into_iter().flatten().flatten()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(hash) = name.strip_suffix(SIZE) {
            sizes.push((hash.to_owned(), entry));
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let at = meta.modified().unwrap_or(now);
        let older = |than| now.duration_since(at).is_ok_and(|age| age > than);
        if older(KEPT) || (name.starts_with(".new-") && older(LEFT)) {
            // The second is a temporary file, of a write that stopped part way.
            let _ = std::fs::remove_file(entry.path());
        } else {
            kept.push((at, name, meta.len(), entry.path()));
        }
    }
    let mut total = kept.iter().map(|(_, _, len, _)| len).sum::<u64>() + sizes.len() as u64 * SIZE_LENGTH;
    let target = if total > limit { limit / 10 * 9 } else { limit };
    kept.sort_by_key(|(at, ..)| *at);
    let mut copied = HashSet::new();
    for (_, name, len, path) in &kept {
        if total > target && std::fs::remove_file(path).is_ok() {
            total -= len;
        } else if let Some((hash, _)) = name.split_once('-') {
            copied.insert(hash);
        }
    }
    for (_, entry) in sizes.iter().filter(|(hash, _)| !copied.contains(hash.as_str())) {
        let written = entry.metadata().and_then(|meta| meta.modified());
        let left = written.is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > LEFT));
        if left && std::fs::remove_file(entry.path()).is_ok() {
            total -= SIZE_LENGTH;
        }
    }
    total
}

/// Why a picture couldn't be made.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RenderError {
    #[error("it can't be read: {0}")]
    Image(#[from] image::ImageError),
    #[error("it can't be resized: {0}")]
    Resize(#[from] fir::ResizeError),
    #[error("it isn't a picture")]
    NotOne,
    #[error("resizing it would take too much memory")]
    TooLarge,
    #[error("its header would take too long to read")]
    Slow,
    #[error("its tables can't be read")]
    Tables,
    #[error("its decoder panicked")]
    Panicked,
}

impl RenderError {
    /// Whether the picture was left alone on purpose, by its header, rather
    /// than tried in vain.
    fn is_expected(&self) -> bool {
        matches!(self, Self::TooLarge | Self::Slow)
    }
}

/// What a resize holds at once at most, in bytes: the picture decoded
/// (`decoded`, as its decoder says), its 8-bit copy unless it's decoded as
/// 8-bit RGB or RGBA already, and what's made of it (`made` pixels), with
/// the few copies of that its turning, blurring and encoding take.
fn held(decoded: u64, eight_bit: bool, stored: (u32, u32), made: (u32, u32), alpha: bool) -> u64 {
    let channels = if alpha { 4 } else { 3 };
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    let copy = if eight_bit { 0 } else { pixels(stored) * channels };
    decoded.saturating_add(copy).saturating_add(pixels(made) * channels * 4)
}

/// Decodes, resizes, blurs and encodes a picture, on the processor pool.
/// It's made smaller as it's stored, then turned as its EXIF says: the
/// whole picture is never turned, nor held twice at full size.
fn render(bytes: &[u8], plan: Plan) -> Result<(Vec<u8>, Format), RenderError> {
    let format = Format::of(bytes).ok_or(RenderError::NotOne)?;
    // Turned as its EXIF says, as the EXIF isn't written again.
    let opened = open(bytes, format, BOUNDS)?;
    let orientation = opened.orientation;
    let turned = on_its_side(orientation);
    let color = opened.color_type();
    let alpha = color.has_alpha();
    // Its shape as it's stored, and as it's seen, from its header.
    let stored = opened.dimensions();
    let (w, h) = if turned { (stored.1, stored.0) } else { stored };
    if w == 0 || h == 0 {
        return Err(RenderError::NotOne);
    }
    let width = plan.width.min(w);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let height = ((f64::from(h) * f64::from(width) / f64::from(w)).round() as u32).clamp(1, h);
    // Made smaller as it's stored, turned after.
    let target = if turned { (height, width) } else { (width, height) };
    // The whole resize within its bound, before anything's decoded.
    let eight_bit = matches!(color, ColorType::Rgb8 | ColorType::Rgba8);
    if held(opened.total_bytes(), eight_bit, stored, target, alpha) > MAX_HELD {
        return Err(RenderError::TooLarge);
    }
    let decoded = opened.decode()?;
    // An 8-bit RGB or RGBA picture is taken as it is, not copied.
    let source = if alpha {
        DynamicImage::ImageRgba8(decoded.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(decoded.into_rgb8())
    };
    let mut made = if target == stored {
        source
    } else {
        let (tw, th) = target;
        let mut made = if alpha { DynamicImage::new_rgba8(tw, th) } else { DynamicImage::new_rgb8(tw, th) };
        let options = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3));
        fir::Resizer::new().resize(&source, &mut made, &options)?;
        drop(source);
        made
    };
    made.apply_orientation(orientation);
    let (width, height) = (made.width(), made.height());
    if plan.blur > 0 {
        #[allow(clippy::cast_precision_loss)]
        let sigma = plan.blur as f32;
        made = match made {
            // Blurred with its colors weighed by how much they show, so the
            // see-through parts' color doesn't bleed in.
            DynamicImage::ImageRgba8(mut rgba) => {
                premultiply(&mut rgba, true);
                let mut blurred = image::imageops::fast_blur(&rgba, sigma);
                premultiply(&mut blurred, false);
                DynamicImage::ImageRgba8(blurred)
            }
            other => other.fast_blur(sigma),
        };
    }
    let see_through = made.as_rgba8().is_some_and(|rgba| rgba.pixels().any(|p| p.0[3] < u8::MAX));
    let png = match plan.want {
        Want::Png => true,
        Want::Jpeg => false,
        Want::Any => see_through,
    };
    let mut out = Vec::new();
    if png {
        let (color, raw) = match &made {
            DynamicImage::ImageRgba8(rgba) if see_through => (ExtendedColorType::Rgba8, rgba.as_raw().as_slice()),
            _ => {
                made = DynamicImage::ImageRgb8(flat(made));
                let raw = made.as_rgb8().map_or(&[][..], |rgb| rgb.as_raw().as_slice());
                (ExtendedColorType::Rgb8, raw)
            }
        };
        PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive)
            .write_image(raw, width, height, color)?;
        Ok((out, Format::Png))
    } else {
        let rgb = flat(made);
        JpegEncoder::new_with_quality(&mut out, plan.quality).encode_image(&rgb)?;
        Ok((out, Format::Jpeg))
    }
}

/// Weighs each pixel's color by how much it shows (`by` true), or takes
/// that back.
fn premultiply(picture: &mut RgbaImage, by: bool) {
    for pixel in picture.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let a16 = u16::from(a);
        let to = |c: u8| -> u8 {
            let c = u16::from(c);
            // Rounded each way, so faint edges keep their color.
            let v = if by {
                (c * a16 + 127) / 255
            } else if a == 0 {
                0
            } else {
                ((c * 255 + a16 / 2) / a16).min(255)
            };
            u8::try_from(v).unwrap_or(u8::MAX)
        };
        pixel.0 = [to(r), to(g), to(b), a];
    }
}

/// The picture with no see-through parts: those laid on black.
fn flat(picture: DynamicImage) -> RgbImage {
    match picture {
        DynamicImage::ImageRgb8(rgb) => rgb,
        DynamicImage::ImageRgba8(rgba) => {
            let mut rgb = RgbImage::new(rgba.width(), rgba.height());
            for (to, from) in rgb.pixels_mut().zip(rgba.pixels()) {
                let [r, g, b, a] = from.0;
                let over = |c: u8| u8::try_from(u16::from(c) * u16::from(a) / 255).unwrap_or(u8::MAX);
                to.0 = [over(r), over(g), over(b)];
            }
            rgb
        }
        other => other.into_rgb8(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::AtomicUsize;

    use image::{Rgb, Rgba};

    use super::*;

    /// A JPEG of `width` by `height`, in a gradient.
    pub(crate) fn jpeg_of(width: u32, height: u32) -> Vec<u8> {
        let picture = RgbImage::from_fn(width, height, |x, y| {
            Rgb([u8::try_from(x % 256).unwrap(), u8::try_from(y % 256).unwrap(), 128])
        });
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90).encode_image(&picture).unwrap();
        out
    }

    /// A PNG of `width` by `height`, see-through on its left half if
    /// `see_through`.
    fn png_of(width: u32, height: u32, see_through: bool) -> Vec<u8> {
        let picture = RgbaImage::from_fn(width, height, |x, _| {
            // See-through black, as pictures usually have it.
            if see_through && x < width / 2 { Rgba([0, 0, 0, 0]) } else { Rgba([200, 30, 30, 255]) }
        });
        let mut out = Vec::new();
        PngEncoder::new(&mut out).write_image(picture.as_raw(), width, height, ExtendedColorType::Rgba8).unwrap();
        out
    }

    /// What ends a picture whose header is to make its decoder panic: no
    /// file that does is known.
    const PANICS: &[u8] = b"panic on purpose";
    /// The pictures whose decoders panicked, by hash.
    static PANICKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    #[allow(clippy::panic, reason = "a decoder's, on purpose")]
    pub(super) fn panic_on_purpose(bytes: &[u8]) {
        if bytes.ends_with(PANICS) {
            PANICKED.lock().unwrap().push(hash_of(bytes));
            panic!("on purpose");
        }
    }

    /// A poster whose header makes its decoder panic.
    pub(crate) fn panicking(width: u32, height: u32) -> Vec<u8> {
        [jpeg_of(width, height).as_slice(), PANICS].concat()
    }

    /// How often `bytes`' decoder has panicked.
    pub(crate) fn panics(bytes: &[u8]) -> usize {
        let hash = hash_of(bytes);
        PANICKED.lock().unwrap().iter().filter(|h| **h == hash).count()
    }

    fn context() -> Context {
        Context::new(
            Arc::new(context::ManualClock::at_unix_secs(1_800_000_000)),
            Arc::new(context::SeededRandom::new(1)),
        )
    }

    fn ask(max_width: u32) -> Ask {
        Ask { max_width: Some(max_width), ..Ask::default() }
    }

    #[test]
    fn sizes_are_bounds_and_round_up_to_a_few_widths() {
        let plain = Ask::default();
        assert_eq!(plan(2000, 3000, &plain), None, "nothing asked");
        assert_eq!(plan(2000, 3000, &ask(500)).map(|p| p.width), Some(600));
        assert_eq!(plan(2000, 3000, &ask(480)).map(|p| p.width), Some(480));
        assert_eq!(plan(2000, 3000, &ask(5000)), None, "never larger");
        assert_eq!(plan(300, 450, &ask(290)), None, "rounded up past it: as it is");
        // Height bounds it too: 300 high is 200 wide, rounded to 240.
        let high = Ask { max_height: Some(300), ..Ask::default() };
        assert_eq!(plan(2000, 3000, &high).map(|p| p.width), Some(240));
        // Width and height together are both bounds; Jellyfin would
        // stretch.
        let both = Ask { width: Some(1000), height: Some(300), ..Ask::default() };
        assert_eq!(plan(2000, 3000, &both).map(|p| p.width), Some(240));
        // A fill box is covered: 400 by 400 from 2:3 is 400 wide.
        let fill = Ask { fill_width: Some(400), fill_height: Some(400), ..Ask::default() };
        assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(400));
        let fill = Ask { fill_width: Some(400), fill_height: Some(900), ..Ask::default() };
        assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(600));
        // Within the bounds still.
        let fill = Ask { fill_height: Some(900), max_width: Some(300), ..Ask::default() };
        assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(320));
        // Zero is none.
        assert_eq!(plan(2000, 3000, &ask(0)), None);
    }

    #[test]
    fn quality_and_blur_round_to_a_few() {
        let at = |quality, blur| {
            let p = plan(2000, 3000, &Ask { max_width: Some(400), quality, blur, ..Ask::default() }).unwrap();
            (p.quality, p.blur)
        };
        assert_eq!(at(None, None), (90, 0));
        assert_eq!(at(Some(96), Some(1)), (90, 5));
        assert_eq!(at(Some(70), Some(18)), (75, 20));
        assert_eq!(at(Some(10), Some(1000)), (60, 40));
        // Blurred, a picture is made at its own size.
        let blurred = Ask { blur: Some(20), ..Ask::default() };
        assert_eq!(plan(300, 450, &blurred).map(|p| p.width), Some(300));
    }

    #[tokio::test]
    async fn a_poster_is_made_smaller_as_a_jpeg_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path().join("pictures"), CpuPool::new(2));
        let poster = jpeg_of(1000, 1500);
        let hash = hash_of(&poster);
        let loads = Arc::new(AtomicUsize::new(0));
        let load = || {
            let loads = loads.clone();
            let poster = poster.clone();
            async move {
                loads.fetch_add(1, Ordering::SeqCst);
                Ok(Some(poster))
            }
        };
        let made = resizer.made(&hash, &ask(300), load()).await.unwrap().unwrap();
        assert_eq!(made.format, Some(Format::Jpeg));
        assert_eq!(picture::read(&made.bytes).map(|(_, w, h)| (w, h)), Some((320, 480)));
        assert_eq!(made.variant.as_deref(), Some(format!("{hash}-w320-q90-b0-a").as_str()));
        assert!(dir.path().join("pictures").join(&hash[..2]).join(made.variant.as_ref().unwrap()).is_file());
        // Asked again, it's the one kept, and the poster isn't read.
        let again = resizer.made(&hash, &ask(310), load()).await.unwrap().unwrap();
        assert_eq!(again, made);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        // Larger than it is: as it's stored.
        let whole = resizer.made(&hash, &ask(4000), load()).await.unwrap().unwrap();
        assert_eq!((whole.bytes, whole.variant), (poster.clone(), None));
    }

    #[tokio::test]
    async fn after_a_start_a_copy_already_made_is_served_while_the_processor_pool_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let poster = jpeg_of(1000, 1500);
        let hash = hash_of(&poster);
        // By height, so its size has to be read (`plan_by_width`).
        let ask = Ask { max_height: Some(450), ..Ask::default() };
        let before = Resizer::new(context(), dir.path(), CpuPool::new(1));
        let made = before.made(&hash, &ask, async { Ok(Some(poster.clone())) }).await.unwrap();

        // Started again, with the pool's only thread held, as by a scan's
        // pictures: the poster's size isn't known yet.
        let cpu = CpuPool::new(1);
        let after = Resizer::new(context(), dir.path(), cpu.clone());
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (begins, begun) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            cpu.run(move || {
                let _ = begins.send(());
                let _ = held.recv();
            })
            .await
        });
        begun.await.unwrap();
        let served = after.made(&hash, &ask, async { Ok(Some(poster.clone())) });
        let served = tokio::time::timeout(Duration::from_secs(20), served).await.expect("it waited behind the pool");
        assert_eq!(served.unwrap(), made);
        assert!(made.is_some_and(|made| made.variant.is_some()));
        drop(release);
    }

    #[test]
    fn a_width_alone_names_the_copy_whatever_the_pictures_size() {
        let some = [None, Some(0), Some(90), Some(300), Some(480), Some(481), Some(3840), Some(5000)];
        let mut asks = Vec::new();
        for width in some {
            for max_width in some {
                for fill_width in some {
                    for blur in [None, Some(20)] {
                        asks.push(Ask { width, max_width, fill_width, blur, ..Ask::default() });
                    }
                }
            }
        }
        let mut known = 0;
        for (width, height) in [(80, 120), (300, 450), (480, 720), (481, 100), (700, 700), (3840, 2160), (6000, 4000)] {
            let made: Vec<Plan> = asks.iter().filter_map(|ask| plan(width, height, ask)).collect();
            for ask in &asks {
                // One that may be kept is what's served, had the size been read.
                if let Some(by_width) = plan_by_width(ask)
                    && made.contains(&by_width)
                {
                    assert_eq!(plan(width, height, ask), Some(by_width), "{ask:?} of {width}x{height}");
                    known += 1;
                }
            }
        }
        assert!(known > 100, "{known}");
        // Its shape decides, or it's as it's stored.
        let high = |height| Ask { max_height: height, ..ask(300) };
        assert_eq!(plan_by_width(&high(Some(300))), None);
        assert_eq!(plan_by_width(&high(Some(0))).map(|p| p.width), Some(320));
        assert_eq!(plan_by_width(&Ask { height: Some(300), ..ask(300) }), None);
        assert_eq!(plan_by_width(&Ask { fill_height: Some(300), ..ask(300) }), None);
        assert_eq!(plan_by_width(&Ask::default()), None);
        assert_eq!(plan_by_width(&Ask { blur: Some(20), ..Ask::default() }), None);
    }

    #[tokio::test]
    async fn after_a_start_a_copy_asked_for_by_width_is_served_without_its_picture() {
        let dir = tempfile::tempdir().unwrap();
        let poster = jpeg_of(1000, 1500);
        let hash = hash_of(&poster);
        let before = Resizer::new(context(), dir.path(), CpuPool::new(1));
        let made = before.made(&hash, &ask(300), async { Ok(Some(poster.clone())) }).await.unwrap();
        let after = Resizer::new(context(), dir.path(), CpuPool::new(1));
        let unread = async { Err(io::Error::other("read")) };
        assert_eq!(after.made(&hash, &ask(300), unread).await.unwrap(), made);
        // At a width with no copy yet, it's read.
        let unread = async { Err(io::Error::other("read")) };
        assert!(after.made(&hash, &ask(600), unread).await.is_err());
        // Asked for by height, its size is read first.
        let high = Ask { max_height: Some(480), ..Ask::default() };
        assert_eq!(after.made(&hash, &high, async { Ok(Some(poster)) }).await.unwrap(), made);
    }

    /// Started with its cache just cleaned. The cleaning at a start goes by the
    /// tests' clock, which may be weeks past the disk's: a file being written,
    /// its time not set yet, would look left behind and be removed.
    fn started_clean(cache: &Path) -> Resizer {
        let resizer = Resizer::new(context(), cache, CpuPool::new(1));
        let now = resizer.now().unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap();
        resizer.inner.cleaned.store(now.as_secs(), Ordering::Relaxed);
        resizer
    }

    /// Asked for as Jellyfin's web client asks: a box to cover.
    fn covering(width: u32, height: u32) -> Ask {
        Ask { fill_width: Some(width), fill_height: Some(height), ..Ask::default() }
    }

    async fn unread() -> io::Result<Option<Vec<u8>>> {
        Err(io::Error::other("read"))
    }

    #[tokio::test]
    async fn after_a_start_a_copy_asked_for_by_height_is_served_without_its_picture() {
        let dir = tempfile::tempdir().unwrap();
        let started = || started_clean(dir.path());
        let poster = on_its_side(&jpeg_of(1500, 1000));
        let hash = hash_of(&poster);
        let record = dir.path().join(&hash[..2]).join(format!("{hash}-size"));
        let ask = covering(200, 450);
        let made = started().made(&hash, &ask, async { Ok(Some(poster.clone())) }).await.unwrap().unwrap();
        assert_eq!(made.variant, Some(format!("{hash}-w320-q90-b0-a")));
        assert_eq!(started().made(&hash, &ask, unread()).await.unwrap().as_ref(), Some(&made));
        // Its shape as it's seen, for whatever is asked next.
        let whole = std::fs::read_to_string(&record).unwrap();
        assert!(whole.starts_with("1000x1500 "), "{whole}");
        // A copy made for a width, then asked for by height: from then on.
        std::fs::remove_file(&record).unwrap();
        let resizer = started();
        resizer.made(&hash, &self::ask(300), unread()).await.unwrap().unwrap();
        assert!(!record.exists(), "no use to a width");
        assert!(resizer.made(&hash, &ask, unread()).await.is_err());
        resizer.made(&hash, &ask, async { Ok(Some(poster.clone())) }).await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&record).unwrap(), whole);
        // Both cleaned away, and the copy made again for a width: once written,
        // its size is written again whoever asks, after the picture's fetched
        // again too.
        for fetched in [false, true] {
            std::fs::remove_dir_all(record.parent().unwrap()).unwrap();
            if fetched {
                resizer.prepare(&hash, (1000, 1500), &[], unread);
            }
            resizer.made(&hash, &self::ask(300), async { Ok(Some(poster.clone())) }).await.unwrap().unwrap();
            assert_eq!(std::fs::read_to_string(&record).unwrap(), whole);
        }
    }

    #[tokio::test]
    async fn a_size_that_isnt_its_pictures_isnt_taken() {
        let dir = tempfile::tempdir().unwrap();
        let started = || started_clean(dir.path());
        let poster = jpeg_of(1000, 1500);
        let hash = hash_of(&poster);
        let record = dir.path().join(&hash[..2]).join(format!("{hash}-size"));
        let ask = covering(200, 450);
        let made = started().made(&hash, &ask, async { Ok(Some(poster.clone())) }).await.unwrap();
        let whole = std::fs::read(&record).unwrap();
        let other = size_record(&"a".repeat(64), 1000, 1500).into_bytes();
        let larger = String::from_utf8(whole.clone()).unwrap().replace("1000x", "3000x").into_bytes();
        for wrong in [other, larger, vec![], whole[..20].to_vec(), [&whole[..], b" "].concat(), vec![0xFF; 80]] {
            std::fs::write(&record, &wrong).unwrap();
            assert!(started().made(&hash, &ask, unread()).await.is_err(), "it's read again");
            assert!(!record.exists(), "{}", wrong.escape_ascii());
            let again = started().made(&hash, &ask, async { Ok(Some(poster.clone())) }).await.unwrap();
            assert_eq!(again, made);
            assert_eq!(std::fs::read(&record).unwrap(), whole);
        }
        // Random and cut short, as any file there may be.
        let mut seed = 1_u32;
        for length in 0..300 {
            let random: Vec<u8> = std::iter::repeat_with(|| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b"0123456789x -\xFF"[(seed >> 16) as usize % 14]
            })
            .take(length)
            .collect();
            assert_eq!(read_size(&hash, &random), None);
            assert_eq!(read_size(&hash, whole.get(..length.min(whole.len() - 1)).unwrap()), None);
        }
    }

    #[test]
    fn a_size_is_kept_as_long_as_a_copy_of_its_picture() {
        let dir = tempfile::tempdir().unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        let now = SystemTime::UNIX_EPOCH + day * 20_000;
        let put = |name: &str, bytes: usize, age: Duration| {
            write(&dir.path().join("ab").join(name), &vec![0; bytes], now - age, false).unwrap();
        };
        let left = || {
            let mut left: Vec<String> = std::fs::read_dir(dir.path().join("ab"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            left.sort();
            left
        };
        // Sizes read when the server started, 90 days ago: one with a copy
        // served since, one whose copy wasn't. And one just written, its
        // copy still being made.
        put("a-size", 75, day * 90);
        put("a-w240", 1000, day);
        put("b-size", 75, day * 90);
        put("b-w240", 1000, day * 31);
        put("c-size", 75, Duration::ZERO);
        assert_eq!(prune(dir.path(), now, 10_000), 1000 + 2 * SIZE_LENGTH);
        assert_eq!(left(), ["a-size", "a-w240", "c-size"]);
        // Its copies gone for room, it goes too; and it's counted.
        put("d-w240", 1000, Duration::ZERO);
        assert_eq!(prune(dir.path(), now, 2100), 1000 + SIZE_LENGTH);
        assert_eq!(left(), ["c-size", "d-w240"]);
    }

    #[tokio::test]
    async fn a_picture_whose_decoder_panics_is_served_as_its_stored() {
        let dir = tempfile::tempdir().unwrap();
        // One turn to make pictures: kept by a panic, none would be again.
        let resizer = Resizer::new(context(), dir.path(), CpuPool::new(1));
        let poster = panicking(1001, 1500);
        assert_eq!(seen(&poster), Some((Format::Jpeg, 1001, 1500)), "as a header that can't be read");
        assert_eq!(panics(&poster), 1);
        let ask = ask(300);
        let served = futures_util::future::join_all((0..4).map(|_| resizer.bytes(poster.clone(), &ask))).await;
        for served in served {
            let served = served.unwrap();
            assert_eq!((served.format, served.variant), (Some(Format::Jpeg), None));
            assert_eq!(served.bytes, poster);
        }
        let tried = panics(&poster);
        resizer.bytes(poster.clone(), &ask).await.unwrap();
        assert_eq!(panics(&poster), tried, "not tried, nor logged, at each request");
        // Its size once for each that asked at once, and one try.
        assert!((3..=6).contains(&tried), "{tried}");
        assert!(resizer.bytes(jpeg_of(1000, 1500), &ask).await.unwrap().variant.is_some());
    }

    /// `picture` as a PNG with a color profile, and EXIF turning it a
    /// quarter clockwise.
    fn png_with_profile(picture: &RgbImage, profile: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = PngEncoder::new(&mut out);
        encoder.set_icc_profile(profile).unwrap();
        encoder
            .set_exif_metadata(b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec())
            .unwrap();
        encoder.write_image(picture.as_raw(), picture.width(), picture.height(), ExtendedColorType::Rgb8).unwrap();
        out
    }

    #[test]
    fn a_pngs_color_profile_isnt_unpacked() {
        let picture = RgbImage::from_fn(900, 600, |x, y| {
            Rgb([u8::try_from(x % 256).unwrap(), u8::try_from(y % 256).unwrap(), 128])
        });
        let png = png_with_profile(&picture, vec![7; 16 << 20]);
        assert!(png.len() < 1 << 20, "{}", png.len());
        assert_eq!(open(&png, Format::Png, BOUNDS).unwrap().decoder.icc_profile().unwrap(), None);
        // The picture is the same without it, turned as its EXIF says.
        assert_eq!(seen_size(&png), Some((600, 900)));
        let mut whole = image::codecs::png::PngDecoder::new(Cursor::new(&png)).unwrap();
        assert_eq!(whole.icc_profile().unwrap().map(|p| p.len()), Some(16 << 20));
        assert_eq!(DynamicImage::from_decoder(whole).unwrap().into_rgb8(), picture);
        assert_eq!(open(&png, Format::Png, BOUNDS).unwrap().decode().unwrap().into_rgb8(), picture);
    }

    #[test]
    fn a_webp_whose_picture_is_larger_than_it_says_isnt_decoded() {
        let webp = |width: u16| {
            // 500 by 750, and a lossy picture of `width` by 750 in it.
            let mut webp = b"RIFF\x2C\0\0\0WEBPVP8X\x0A\0\0\0\0\0\0\0\xF3\x01\0\xED\x02\0".to_vec();
            webp.extend_from_slice(b"VP8 \x0E\0\0\0\0\0\0\x9D\x01\x2A");
            webp.extend_from_slice(&width.to_le_bytes());
            webp.extend_from_slice(&[0xEE, 2, 0, 0, 0, 0]);
            webp
        };
        assert!(open(&webp(500), Format::Webp, BOUNDS).is_ok());
        assert!(matches!(open(&webp(16_383), Format::Webp, BOUNDS), Err(RenderError::TooLarge)));
    }

    #[tokio::test]
    async fn a_webp_with_too_many_tables_isnt_decoded() {
        let few = webp::written::with_tables(3);
        let many = webp::written::with_tables(1000);
        let asked = plan(500, 750, &ask(300)).unwrap();
        // Both are cut short after their tables: only one gets that far.
        assert!(matches!(render(&few, asked), Err(RenderError::Image(_))));
        assert!(matches!(render(&many, asked), Err(RenderError::TooLarge)));
        assert_eq!(seen(&many), Some((Format::Webp, 500, 750)));
        let served = Resizer::uncached().bytes(many.clone(), &ask(300)).await.unwrap();
        assert_eq!((served.bytes, served.variant), (many, None));
        // An ordinary one is.
        let real = include_bytes!("../tests/fixtures/lossless.webp").to_vec();
        let served = Resizer::uncached().bytes(real, &ask(160)).await.unwrap();
        assert_eq!(picture::read(&served.bytes), Some((Format::Jpeg, 160, 240)));
    }

    #[tokio::test]
    async fn a_jpeg_made_to_be_slow_to_read_is_served_as_its_stored() {
        let poster = jpeg_of(1000, 1500);
        let with_xmp = |segments: u32| {
            let mut jpeg = poster[..2].to_vec();
            for n in 0..segments {
                let mut data = picture::EXTENDED_XMP.to_vec();
                data.extend_from_slice(&[b'a'; 32]);
                // How long the whole is, where this part starts, and it.
                data.extend_from_slice(&u32::MAX.to_be_bytes());
                data.extend_from_slice(&n.to_be_bytes());
                data.push(b'x');
                jpeg.extend_from_slice(&[0xFF, 0xE1]);
                jpeg.extend_from_slice(&u16::try_from(data.len() + 2).unwrap().to_be_bytes());
                jpeg.extend_from_slice(&data);
            }
            jpeg.extend_from_slice(&poster[2..]);
            jpeg
        };
        let resizer = Resizer::uncached();
        // As many as a photo of 20 MB has at most.
        assert!(resizer.bytes(with_xmp(320), &ask(300)).await.unwrap().variant.is_some());
        let slow = with_xmp(6000);
        assert_eq!(seen_size(&slow), Some((1000, 1500)));
        let served = resizer.bytes(slow.clone(), &ask(300)).await.unwrap();
        assert_eq!((served.bytes == slow, served.variant), (true, None));
    }

    #[tokio::test]
    async fn a_logo_keeps_its_see_through_parts() {
        let resizer = Resizer::uncached();
        let logo = png_of(800, 310, true);
        let made = resizer.bytes(logo.clone(), &ask(400)).await.unwrap();
        assert_eq!(made.format, Some(Format::Png));
        let decoded = image::load_from_memory(&made.bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (400, 155));
        assert_eq!(decoded.to_rgba8().get_pixel(10, 10).0[3], 0, "see-through still");
        // Asked for as a JPEG, it's laid on black.
        let jpeg = resizer.bytes(logo, &Ask { format: Want::Jpeg, ..ask(400) }).await.unwrap();
        assert_eq!(jpeg.format, Some(Format::Jpeg));
        // A PNG with nothing see-through is a JPEG, unless a PNG is asked
        // for.
        let opaque = png_of(800, 310, false);
        assert_eq!(resizer.bytes(opaque.clone(), &ask(400)).await.unwrap().format, Some(Format::Jpeg));
        let png = resizer.bytes(opaque, &Ask { format: Want::named("PNG"), ..ask(400) }).await.unwrap();
        assert_eq!(png.format, Some(Format::Png));
        assert_eq!(Want::named("Webp"), Want::Any);
    }

    #[tokio::test]
    async fn what_cant_be_resized_is_served_as_it_is() {
        let resizer = Resizer::uncached();
        // A header saying it's huge: never decoded.
        let mut huge = crate::picture::tests::png_of(20_000, 20_000);
        huge.extend_from_slice(&[0; 64]);
        let served = resizer.bytes(huge.clone(), &ask(400)).await.unwrap();
        assert_eq!((served.bytes, served.variant), (huge, None));
        // Cut short after its header: it can't be decoded.
        let mut cut = jpeg_of(1000, 1500);
        cut.truncate(400);
        let served = resizer.bytes(cut.clone(), &ask(400)).await.unwrap();
        assert_eq!(served.variant, None);
        assert_eq!(served.bytes, cut);
        // Not a picture.
        let served = resizer.bytes(b"<svg/>".to_vec(), &ask(400)).await.unwrap();
        assert_eq!((served.format, served.variant), (None, None));
    }

    /// `jpeg` with an EXIF block saying to turn it a quarter clockwise, as
    /// a phone stores a photo taken upright.
    fn on_its_side(jpeg: &[u8]) -> Vec<u8> {
        let mut exif = b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01".to_vec();
        // Orientation (0x0112), a SHORT, one of them: 6.
        exif.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
        out.extend_from_slice(&exif);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[tokio::test]
    async fn a_photo_stored_on_its_side_is_turned_and_bounded_as_its_seen() {
        let resizer = Resizer::uncached();
        // Stored 1500 wide and 1000 high; seen 1000 wide and 1500 high.
        let photo = on_its_side(&jpeg_of(1500, 1000));
        assert_eq!(seen_size(&photo), Some((1000, 1500)));
        let made = resizer.bytes(photo, &ask(300)).await.unwrap();
        assert_eq!(picture::read(&made.bytes).map(|(_, w, h)| (w, h)), Some((320, 480)));
    }

    #[test]
    fn a_resize_is_bounded_whole() {
        // Near the cap, as stored and as it's made.
        let (stored, made) = ((4000, 6000), (480, 720));
        let pixels = 4000 * 6000;
        // 8-bit RGB: the decoded picture is taken as it is.
        assert!(held(pixels * 3, true, stored, made, false) <= MAX_HELD);
        // 16-bit: decoded twice as large, then copied to 8-bit.
        assert!(held(pixels * 6, false, stored, made, false) > MAX_HELD);
        assert!(held(pixels * 8, false, stored, made, true) > MAX_HELD);
        // A 16-bit poster as providers give them is made.
        assert!(held(780 * 1170 * 8, false, (780, 1170), (480, 720), true) <= MAX_HELD);
    }

    #[tokio::test]
    async fn a_16_bit_picture_on_its_side_is_made_8_bit_and_turned() {
        let picture = image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::from_fn(900, 600, |x, y| {
            image::Rgb([u16::try_from(x * 70).unwrap(), u16::try_from(y * 100).unwrap(), 30_000])
        });
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(bytemuck_bytes(picture.as_raw()).as_slice(), 900, 600, ExtendedColorType::Rgb16)
            .unwrap();
        let made = Resizer::uncached().bytes(png, &ask(300)).await.unwrap();
        assert_eq!(made.format, Some(Format::Jpeg));
        assert_eq!(picture::read(&made.bytes).map(|(_, w, h)| (w, h)), Some((320, 213)));
        // A JPEG on its side is made smaller as it's stored, then turned.
        let photo = on_its_side(&jpeg_of(1500, 1000));
        let made = Resizer::uncached().bytes(photo, &ask(240)).await.unwrap();
        assert_eq!(picture::read(&made.bytes).map(|(_, w, h)| (w, h)), Some((240, 360)));
    }

    /// 16-bit samples as a PNG's bytes: big-endian.
    fn bytemuck_bytes(samples: &[u16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_be_bytes()).collect()
    }

    #[tokio::test]
    async fn a_cards_copies_are_made_ahead_and_served_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path().join("pictures"), CpuPool::new(2));
        let poster = jpeg_of(780, 1170);
        let hash = hash_of(&poster);
        let given = poster.clone();
        resizer.prepare(&hash, (780, 1170), CARD_WIDTHS, move || async move { Ok(Some(given)) });
        let kept = |width: u32| dir.path().join("pictures").join(&hash[..2]).join(format!("{hash}-w{width}-q90-b0-a"));
        for _ in 0..1000 {
            if CARD_WIDTHS.iter().all(|w| kept(*w).is_file()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(CARD_WIDTHS.iter().all(|w| kept(*w).is_file()), "both made");
        // Asked for, each is served without reading the poster.
        for width in CARD_WIDTHS {
            let made = resizer.made(&hash, &ask(*width), unread()).await.unwrap().unwrap();
            assert_eq!(picture::read(&made.bytes).map(|(_, w, _)| w), Some(*width));
            assert_eq!(made, Resizer::uncached().bytes(poster.clone(), &ask(*width)).await.unwrap());
        }
        // Without a cache, nothing is made.
        let read = Arc::new(AtomicUsize::new(0));
        let counted = read.clone();
        Resizer::uncached().prepare(&hash, (780, 1170), CARD_WIDTHS, move || async move {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(read.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn copies_made_ahead_never_fill_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path().join("pictures"), CpuPool::new(2)).with_limit(1 << 20);
        // A cache counted as past 95% full.
        resizer.inner.counted.store(true, Ordering::Release);
        resizer.inner.used.store((1 << 20) / 20 * 19 + 1, Ordering::Relaxed);
        let poster = jpeg_of(780, 1170);
        let hash = hash_of(&poster);
        let read = Arc::new(AtomicUsize::new(0));
        let counted = read.clone();
        resizer.prepare(&hash, (780, 1170), CARD_WIDTHS, move || async move {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(Some(poster))
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read.load(Ordering::SeqCst), 0, "made when asked for instead");
    }

    #[tokio::test]
    async fn copies_made_ahead_wait_for_a_cleaning_under_way() {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path().join("pictures"), CpuPool::new(2));
        // A request's cleaning, counting the cache, is under way.
        resizer.inner.pruning.store(true, Ordering::Release);
        let poster = jpeg_of(780, 1170);
        let hash = hash_of(&poster);
        let read = Arc::new(AtomicUsize::new(0));
        let counted = read.clone();
        resizer.prepare(&hash, (780, 1170), CARD_WIDTHS, move || async move {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(Some(poster))
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read.load(Ordering::SeqCst), 0, "waiting for the count");
        // It ends, with room: the copies are made, not dropped.
        resizer.inner.counted.store(true, Ordering::Release);
        resizer.inner.pruning.store(false, Ordering::Release);
        resizer.inner.pruned.notify_waiters();
        for _ in 0..1000 {
            if read.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(read.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sizes_past_the_bound_forget_the_oldest() {
        let resizer = Resizer::uncached();
        let size = Size { width: 1, height: 1, written: false };
        for i in 0..=SIZES_KEPT {
            resizer.remember(&format!("{i:064x}"), size);
        }
        // Remembered again, it keeps its place.
        resizer.remember(&format!("{:064x}", 1), size);
        let sizes = resizer.inner.sizes.lock().unwrap();
        assert_eq!(sizes.seen.len(), SIZES_KEPT);
        assert!(!sizes.seen.contains_key(&format!("{:064x}", 0)), "the oldest forgotten");
        assert!(sizes.seen.contains_key(&format!("{SIZES_KEPT:064x}")), "the newest kept");
    }

    #[tokio::test]
    async fn a_see_through_picture_blurs_without_dark_edges() {
        let resizer = Resizer::uncached();
        let logo = png_of(800, 310, true);
        let made = resizer.bytes(logo, &Ask { blur: Some(20), format: Want::Png, ..ask(400) }).await.unwrap();
        let decoded = image::load_from_memory(&made.bytes).unwrap().to_rgba8();
        // Where the logo fades out, its color is still its own.
        let edge = decoded.pixels().find(|p| p.0[3] > 20 && p.0[3] < 200).unwrap();
        assert!(edge.0[0] > 150, "{edge:?}");
    }

    #[tokio::test]
    async fn a_variant_cut_short_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path().join("pictures"), CpuPool::new(1));
        let poster = jpeg_of(1000, 1500);
        let made = resizer.bytes(poster.clone(), &ask(300)).await.unwrap();
        let hash = hash_of(&poster);
        let path = dir.path().join("pictures").join(&hash[..2]).join(made.variant.as_ref().unwrap());
        let mut cut = std::fs::read(&path).unwrap();
        cut.truncate(cut.len() / 2);
        std::fs::write(&path, &cut).unwrap();
        let again = resizer.bytes(poster, &ask(300)).await.unwrap();
        assert_eq!(again.bytes, made.bytes);
        assert_eq!(std::fs::read(&path).unwrap(), made.bytes, "kept whole again");
    }

    #[tokio::test]
    async fn the_cache_keeps_to_its_limit_and_age() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_800_000_000));
        let context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1)));
        let cache = dir.path().join("pictures");
        // Room for five of the variants.
        let one = Resizer::uncached().bytes(jpeg_of(400, 600), &ask(200)).await.unwrap().bytes.len() as u64;
        let limit = one * 5;
        let resizer = Resizer::new(context, &cache, CpuPool::new(1)).with_limit(limit);
        let files = || {
            std::fs::read_dir(&cache)
                .unwrap()
                .flatten()
                .flat_map(|d| std::fs::read_dir(d.path()).unwrap().flatten())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        for n in 0..6 {
            let poster = jpeg_of(400 + n, 600);
            resizer.bytes(poster, &ask(200)).await.unwrap();
            // Pruning runs beside the requests.
            tokio::task::yield_now().await;
            for _ in 0..1000 {
                if !resizer.inner.pruning.load(Ordering::Acquire) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(!resizer.inner.pruning.load(Ordering::Acquire), "cleaned");
        }
        let total: u64 = files().len() as u64;
        assert!((1..6).contains(&total), "some were removed: {total}");
        assert!(resizer.inner.used.load(Ordering::Relaxed) <= limit);
        // A new start, 31 days on: none is kept.
        clock.advance(Duration::from_secs(31 * 24 * 60 * 60));
        let context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1)));
        let fresh = Resizer::new(context, &cache, CpuPool::new(1));
        fresh.clean();
        for _ in 0..1000 {
            if !fresh.inner.pruning.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!fresh.inner.pruning.load(Ordering::Acquire), "cleaned");
        assert!(files().is_empty(), "{:?}", files());
    }
}
