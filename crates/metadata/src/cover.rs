//! A collection's automatic cover (catalog.md#a-collections-cover): its
//! cover works' posters composed into one 2:3 picture, 960 by 1440, so the
//! web client and Jellyfin's apps show the same cover.
//!
//! - **Four works**: a 2×2 of whole posters, each cell itself 2:3 (479 by
//!   719, a 2-pixel seam of the theme's `night` between them).
//! - **Three**: the first two above, the third across the foot, cropped to
//!   a band 40 % down it.
//! - **Two**: side by side, each cropped to a full-height strip.
//! - **One**: it stands whole in the middle, 730 pixels wide, on its own
//!   poster scaled down to 32 pixels wide and back up (a blur without a
//!   blur filter), darkened.
//!
//! A playlist's is square, 1440 by 1440, as the web client draws it: its
//! first four works' posters in a 2×2 (each cropped to a square cell of 719,
//! the same seam), or the first alone, cropped to the square.
//!
//! A library's is wide, 1280 by 720: its three posters side by side (each
//! cropped at its sides to 425 by 720, the same seam). Fewer stand whole in the
//! middle, on the first's field, as a collection's lone poster does.
//!
//! Made on the processor pool, at most two at once, beside resizes, with
//! the crates resizing uses (`image` to decode, place and encode;
//! `fast_image_resize` to scale). A collection's four works, and a library's, are read from
//! their posters' 480-pixel card copies (no place is wider); the wider
//! places from the posters as stored. A cover is stored in the blob store
//! like any picture, under a key ([`catalog::CoverShape::key`]: the shape,
//! the layout's version and the posters' hashes in order), so it's remade only when one of them or
//! the layout changes.
//!
//! However many ask at once for one not made yet, it's made once, by a task of
//! its own ([`Making`]): begun, it's finished and kept, though every request
//! for it goes away.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fast_image_resize as fir;
use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, DynamicImage, ImageDecoder, Rgb, RgbImage};
use tokio::sync::{Semaphore, watch};
use tracing::Instrument;

use catalog::{Catalog, ComposedCover, Cover, CoverShape, Picture};

use crate::blobs::Blobs;
use crate::picture::Format;
use crate::resize::{Ask, BOUNDS, MAX_HELD, Opened, caught, on_its_side, open};

/// A cover's size.
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 1440;
/// A square cover's width and height.
pub const SQUARE: u32 = 1440;
/// A wide cover's width and height.
pub const WIDE: (u32, u32) = (1280, 720);
/// The most posters a cover is made from.
pub const AT_MOST: usize = catalog::COVER_WORKS;

/// The seam between cells: the theme's `night`.
const SEAM: Rgb<u8> = Rgb([0x0c, 0x1f, 0x19]);
/// A cell of the 2×2: half the cover less the seam.
const CELL: (u32, u32) = (479, 719);
/// Where the second column and row start.
const SECOND: (u32, u32) = (WIDTH - CELL.0, HEIGHT - CELL.1);
/// A cell of a square cover's 2×2.
const SQUARE_CELL: u32 = 719;
/// Where a wide cover's three posters go: from where, and how wide.
const COLUMNS: [(u32, u32); catalog::LIBRARY_COVER_WORKS] = [(0, 425), (427, 426), (855, 425)];
/// A poster on a wide cover with fewer: as much of its height as a lone one
/// has of a collection's, and what's between two.
const STANDING: (u32, u32) = (365, 547);
const BETWEEN: u32 = 40;
/// A lone poster's width (76 % of the cover's), and its height at 2:3.
const LONE: (u32, u32) = (730, 1095);
/// How wide a lone poster's field is made before it's scaled back up.
const FIELD_WIDTH: u32 = 32;
/// How much of a lone poster's field shows through: it's darkened.
const FIELD_LIGHT: f32 = 0.55;
/// The card copy four posters are read from.
const CARD_WIDTH: u32 = 480;
/// The JPEG's quality.
const QUALITY: u8 = 85;

/// Covers made at once.
const AT_ONCE: usize = 2;

/// The covers being made, or waiting their turn, by key, each with where its
/// answer goes. Shared by every copy of a blob store.
#[derive(Debug, Clone)]
pub(crate) struct Making {
    covers: Arc<Mutex<HashMap<String, watch::Sender<Option<Answer>>>>>,
    turns: Arc<Semaphore>,
}

/// The hash of a cover made, none if it can't be; the same for all who asked.
type Answer = Result<Option<String>, Arc<io::Error>>;

impl Default for Making {
    fn default() -> Self {
        Self { covers: Arc::default(), turns: Arc::new(Semaphore::new(AT_ONCE)) }
    }
}

impl Making {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, watch::Sender<Option<Answer>>>> {
        self.covers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `make` answers for the cover `key`, or what's answered the request
    /// already waiting for it. `make` runs in one of [`AT_ONCE`] turns, to its
    /// end even if every request goes away; not at all if they do before its
    /// turn comes. Nothing is remembered once it's answered.
    async fn once<F>(&self, key: &str, make: F) -> io::Result<Option<String>>
    where
        F: Future<Output = io::Result<Option<String>>> + Send + 'static,
    {
        let mut answered = {
            let mut covers = self.lock();
            match covers.get(key) {
                Some(answer) => answer.subscribe(),
                None => {
                    let (answer, answered) = watch::channel(None);
                    covers.insert(key.to_owned(), answer.clone());
                    tokio::spawn(self.clone().make(key.to_owned(), answer, make).in_current_span());
                    answered
                }
            }
        };
        match answered.wait_for(Option::is_some).await.as_deref() {
            Ok(Some(Ok(hash))) => Ok(hash.clone()),
            Ok(Some(Err(err))) => Err(io::Error::new(err.kind(), err.clone())),
            Ok(None) | Err(_) => Err(io::Error::other("the server is stopping")),
        }
    }

    /// Runs `make` in its turn, and gives its answer to all who wait for it.
    /// Only this takes `key` out again.
    async fn make<F>(self, key: String, answer: watch::Sender<Option<Answer>>, make: F)
    where
        F: Future<Output = io::Result<Option<String>>> + Send + 'static,
    {
        let turn = loop {
            tokio::select! {
                biased;
                turn = self.turns.acquire() => break turn,
                () = answer.closed() => {
                    let mut covers = self.lock();
                    // Another may have asked since.
                    if answer.receiver_count() == 0 {
                        covers.remove(&key);
                        return;
                    }
                }
            }
        };
        let made = match turn {
            // A task of its own, so a panic is an answer too.
            Ok(_turn) => tokio::spawn(make.in_current_span()).await.map_err(io::Error::other).flatten(),
            Err(err) => Err(io::Error::other(err)),
        };
        // First, so none asks for it here once it's been answered.
        self.lock().remove(&key);
        answer.send_replace(Some(made.map_err(Arc::new)));
    }
}

/// Makes `cover` from its posters (one to four, in order) and keeps it in
/// `blobs`: its hash. `None` when a poster isn't in the blob store (it's
/// fetched again, for a later request), or can't be read: then the cover isn't
/// tried again until the next start. A library's is made without one that
/// can't be read, while there's another.
async fn compose(blobs: &Blobs, cover: &ComposedCover) -> io::Result<Option<String>> {
    let (shape, hashes) = (cover.shape, &cover.posters);
    if hashes.is_empty() || hashes.len() > AT_MOST || blobs.resizer().has_failed(&cover.key) {
        return Ok(None);
    }
    // A collection's four fill cells as wide as a card's copy, and so do a
    // library's, unless a poster is wider than most; the rest are wider.
    let ask = match shape {
        CoverShape::Wide => Some(Ask { fill_width: Some(CARD_WIDTH), fill_height: Some(WIDE.1), ..Ask::default() }),
        CoverShape::Poster if hashes.len() == AT_MOST => Some(Ask { max_width: Some(CARD_WIDTH), ..Ask::default() }),
        CoverShape::Poster | CoverShape::Square => None,
    };
    let mut posters = Vec::with_capacity(hashes.len());
    for hash in hashes {
        let bytes = match &ask {
            Some(ask) => blobs.made(hash, ask).await?.map(|made| made.bytes),
            None => blobs.read(hash).await?,
        };
        match bytes {
            Some(bytes) => posters.push(bytes),
            // Fetched again, for a later request.
            None => blobs.report_missing(hash).await,
        }
    }
    if posters.len() < hashes.len() {
        return Ok(None);
    }
    #[cfg(test)]
    tests::drawn(&cover.key);
    let Some(made) = blobs.resizer().run(move || caught(|| draw(shape, &posters)).flatten()).await? else {
        blobs.resizer().failed(&cover.key);
        let (key, posters) = (&cover.key, &cover.posters);
        tracing::warn!(key, ?posters, "a cover can't be made: its posters can't be read");
        return Ok(None);
    };
    Ok(Some(blobs.put(made).await?))
}

/// The cover of `posters`, as a JPEG; `None` if one can't be read (for a
/// library's, if none can). Each is
/// decoded as it's laid, so one at a time is held whole.
fn draw(shape: CoverShape, posters: &[Vec<u8>]) -> Option<Vec<u8>> {
    let cover = match shape {
        CoverShape::Poster => poster(posters),
        CoverShape::Square => square(posters),
        CoverShape::Wide => wide(posters),
    }?;
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, QUALITY).encode_image(&cover).ok()?;
    Some(out)
}

/// A playlist's: four in a 2×2, or the one alone.
fn square(posters: &[Vec<u8>]) -> Option<RgbImage> {
    match posters {
        [one] => fit(&decode(one)?, SQUARE, SQUARE, 0.5, fir::FilterType::Lanczos3),
        [_, _, _, _] => {
            let mut cover = RgbImage::from_pixel(SQUARE, SQUARE, SEAM);
            quarters(&mut cover, posters, (SQUARE_CELL, SQUARE_CELL))?;
            Some(cover)
        }
        _ => None,
    }
}

/// Lays four `posters` in `cover`'s corners, each cropped to a `cell`.
fn quarters(cover: &mut RgbImage, posters: &[Vec<u8>], cell: (u32, u32)) -> Option<()> {
    let (x, y) = (cover.width() - cell.0, cover.height() - cell.1);
    for (poster, (x, y)) in posters.iter().zip([(0, 0), (x, 0), (0, y), (x, y)]) {
        place(cover, &fit(&decode(poster)?, cell.0, cell.1, 0.5, fir::FilterType::Lanczos3)?, x, y);
    }
    Some(())
}

/// A collection's or a box set's: a 2×2, three, two, or one on its own field.
fn poster(posters: &[Vec<u8>]) -> Option<RgbImage> {
    if let [one] = posters {
        let one = &decode(one)?;
        let mut cover = field(one, WIDTH, HEIGHT)?;
        let front = fit(one, LONE.0, LONE.1, 0.5, fir::FilterType::Lanczos3)?;
        place(&mut cover, &front, (WIDTH - LONE.0) / 2, (HEIGHT - LONE.1) / 2);
        return Some(cover);
    }
    let mut cover = RgbImage::from_pixel(WIDTH, HEIGHT, SEAM);
    match posters {
        [first, second] => {
            place(&mut cover, &fit(&decode(first)?, CELL.0, HEIGHT, 0.5, fir::FilterType::Lanczos3)?, 0, 0);
            place(&mut cover, &fit(&decode(second)?, CELL.0, HEIGHT, 0.5, fir::FilterType::Lanczos3)?, SECOND.0, 0);
        }
        [first, second, third] => {
            place(&mut cover, &fit(&decode(first)?, CELL.0, CELL.1, 0.5, fir::FilterType::Lanczos3)?, 0, 0);
            place(&mut cover, &fit(&decode(second)?, CELL.0, CELL.1, 0.5, fir::FilterType::Lanczos3)?, SECOND.0, 0);
            place(&mut cover, &fit(&decode(third)?, WIDTH, CELL.1, 0.4, fir::FilterType::Lanczos3)?, 0, SECOND.1);
        }
        [_, _, _, _] => quarters(&mut cover, posters, CELL)?,
        _ => return None,
    }
    Some(cover)
}

/// A library's: three side by side, or fewer whole on the first's field. A
/// poster that can't be read is left out, as nobody can choose another for a
/// library.
fn wide(posters: &[Vec<u8>]) -> Option<RgbImage> {
    let (width, height) = WIDE;
    let (across, down) = STANDING;
    let sized = |poster: &RgbImage, width, height| fit(poster, width, height, 0.5, fir::FilterType::Lanczos3);
    // As large as it can be laid, so only one is held whole.
    let posters: Vec<RgbImage> =
        posters.iter().filter_map(|poster| sized(&decode(poster)?, CARD_WIDTH, height)).collect();
    match &posters[..] {
        [_, _, _] => {
            let mut cover = RgbImage::from_pixel(width, height, SEAM);
            for (poster, (x, across)) in posters.iter().zip(COLUMNS) {
                place(&mut cover, &sized(poster, across, height)?, x, 0);
            }
            Some(cover)
        }
        [first] => {
            let mut cover = field(first, width, height)?;
            place(&mut cover, &sized(first, across, down)?, (width - across) / 2, (height - down) / 2);
            Some(cover)
        }
        [first, second] => {
            let mut cover = field(first, width, height)?;
            let left = (width - BETWEEN) / 2 - across;
            for (poster, x) in [(first, left), (second, left + across + BETWEEN)] {
                place(&mut cover, &sized(poster, across, down)?, x, (height - down) / 2);
            }
            Some(cover)
        }
        _ => None,
    }
}

/// What a poster that doesn't fill a cover stands on: the poster itself,
/// filling `width` by `height`, blurred and darkened.
fn field(poster: &RgbImage, width: u32, height: u32) -> Option<RgbImage> {
    let small = fit(poster, FIELD_WIDTH, FIELD_WIDTH * height / width, 0.5, fir::FilterType::Box)?;
    let mut field = fit(&small, width, height, 0.5, fir::FilterType::Bilinear)?;
    for pixel in field.pixels_mut() {
        for channel in &mut pixel.0 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let darker = (f32::from(*channel) * FIELD_LIGHT).round() as u8;
            *channel = darker;
        }
    }
    Some(field)
}

/// A poster decoded, turned as its EXIF says; `None` if it can't be, or it
/// and its copies would take more than [`MAX_HELD`].
fn decode(bytes: &[u8]) -> Option<RgbImage> {
    let format = Format::of(bytes)?;
    let opened = open(bytes, format, BOUNDS).ok()?;
    if held(&opened) > MAX_HELD {
        return None;
    }
    let orientation = opened.orientation;
    let mut decoded = DynamicImage::ImageRgb8(opened.decode().ok()?.into_rgb8());
    decoded.apply_orientation(orientation);
    Some(decoded.into_rgb8())
}

/// What [`decode`] holds at once at most, in bytes, but for what the
/// decoder makes for itself: a poster as it's decoded and its copy as RGB,
/// then that and its copy turned.
fn held(opened: &Opened<'_, impl ImageDecoder>) -> u64 {
    let (width, height) = opened.dimensions();
    let rgb = u64::from(width) * u64::from(height) * 3;
    let copied = if opened.color_type() == ColorType::Rgb8 { 0 } else { rgb };
    let turned = if on_its_side(opened.orientation) { rgb * 2 } else { 0 };
    opened.total_bytes().saturating_add(copied).max(turned)
}

/// `picture` scaled to cover `width` by `height`, cropped across the middle
/// and `down` the way down (0.5 the middle), as CSS's `object-fit: cover`.
fn fit(picture: &RgbImage, width: u32, height: u32, down: f64, filter: fir::FilterType) -> Option<RgbImage> {
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    if w == 0.0 || h == 0.0 {
        return None;
    }
    let wanted = f64::from(width) / f64::from(height);
    let (cw, ch) = if w / h > wanted { (h * wanted, h) } else { (w, w / wanted) };
    let (left, top) = ((w - cw) / 2.0, (h - ch) * down);
    let pixels = fir::PixelType::U8x3;
    let source = fir::images::ImageRef::new(picture.width(), picture.height(), picture.as_raw(), pixels).ok()?;
    let mut made = DynamicImage::new_rgb8(width, height);
    let options = fir::ResizeOptions::new().crop(left, top, cw, ch).resize_alg(fir::ResizeAlg::Convolution(filter));
    fir::Resizer::new().resize(&source, &mut made, &options).ok()?;
    Some(made.into_rgb8())
}

/// Lays `picture` on `cover` with its top left at `x`, `y`.
fn place(cover: &mut RgbImage, picture: &RgbImage, x: u32, y: u32) {
    image::imageops::replace(cover, picture, i64::from(x), i64::from(y));
}

/// A cover's shape, as a listing gives it: its own or its work's picture,
/// or for a composed one a picture of `kind` the server's size, named by
/// its key.
pub fn shape(cover: &Cover, kind: &str) -> Picture {
    match cover {
        Cover::Own(picture) | Cover::Work(_, picture) => picture.clone(),
        Cover::Composed(composed) => {
            let (width, height) = match composed.shape {
                CoverShape::Poster => (WIDTH, HEIGHT),
                CoverShape::Square => (SQUARE, SQUARE),
                CoverShape::Wide => WIDE,
            };
            Picture {
                kind: kind.to_owned(),
                hash: composed.key.clone(),
                width: Some(i64::from(width)),
                height: Some(i64::from(height)),
                tone: None,
            }
        }
    }
}

/// What a cover's address names it by: its picture's hash, or a composed
/// one's key. Asked for by it, the cover is kept a year.
pub fn key(cover: &Cover) -> &str {
    match cover {
        Cover::Own(picture) | Cover::Work(_, picture) => &picture.hash,
        Cover::Composed(composed) => &composed.key,
    }
}

/// The blob a cover is served from: its picture's, or a composed one's
/// ([`picture`]), made now if it isn't yet; none when a poster can't be
/// read.
pub async fn hash(catalog: &Catalog, blobs: &Blobs, cover: &Cover) -> io::Result<Option<String>> {
    match cover {
        Cover::Own(picture) | Cover::Work(_, picture) => Ok(Some(picture.hash.clone())),
        Cover::Composed(composed) => picture(catalog, blobs, composed).await,
    }
}

/// The picture of the composed `cover`, made from its posters if it isn't
/// yet, or is gone from the blob store: its hash, and none when a
/// poster can't be read. Each cover made is kept as its key, so the next
/// request is served it.
async fn picture(catalog: &Catalog, blobs: &Blobs, cover: &ComposedCover) -> io::Result<Option<String>> {
    if let Some(hash) = kept(catalog, blobs, cover).await? {
        return Ok(Some(hash));
    }
    // Known not to be: no turn is waited for to say so.
    if blobs.resizer().has_failed(&cover.key) {
        return Ok(None);
    }
    let (catalog, store, wanted) = (catalog.clone(), blobs.clone(), cover.clone());
    let make = async move {
        // Another request's may have been finished since this one looked.
        if let Some(hash) = kept(&catalog, &store, &wanted).await? {
            return Ok(Some(hash));
        }
        let Some(hash) = compose(&store, &wanted).await? else { return Ok(None) };
        catalog.cover_made(&wanted, Some(&hash)).await.map_err(io::Error::other)?;
        Ok(Some(hash))
    };
    blobs.covers.once(&cover.key, make).await
}

/// The picture of `cover` made before, if it's still in the blob store.
async fn kept(catalog: &Catalog, blobs: &Blobs, cover: &ComposedCover) -> io::Result<Option<String>> {
    let Some((_, Some(hash))) = catalog.composed_cover(&cover.key).await.map_err(io::Error::other)? else {
        return Ok(None);
    };
    // Served, so seen: kept from being forgotten while it's shown. Only
    // for the cleaning, so a failure to note it serves it all the same.
    if let Err(err) = catalog.remember_covers(&[cover]).await {
        tracing::warn!("a cover served can't be noted as seen: {err}");
    }
    // Looked for after it's noted, so one forgotten meanwhile is made
    // again rather than served gone.
    Ok(blobs.read_exists(&hash).await.then_some(hash))
}

#[cfg(test)]
mod tests {
    use image::metadata::Orientation;

    use super::*;

    fn jpeg(width: u32, height: u32, shade: u8) -> Vec<u8> {
        let picture = RgbImage::from_pixel(width, height, Rgb([shade, 128, 64]));
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90).encode_image(&picture).expect("encoded");
        out
    }

    fn size(bytes: &[u8]) -> (u32, u32) {
        let picture = image::load_from_memory(bytes).expect("a picture");
        (picture.width(), picture.height())
    }

    #[test]
    fn every_count_of_posters_makes_a_whole_cover() {
        for n in 1..=4 {
            let posters: Vec<Vec<u8>> =
                (0..n).map(|i| jpeg(300 + i * 10, 450, u8::try_from(i * 40).unwrap_or(0))).collect();
            let made = draw(CoverShape::Poster, &posters).expect("a cover");
            assert_eq!(size(&made), (WIDTH, HEIGHT), "{n} posters");
        }
        assert!(draw(CoverShape::Poster, &[]).is_none());
        assert!(draw(CoverShape::Poster, &[b"not a picture".to_vec()]).is_none());
    }

    #[test]
    fn a_poster_too_large_to_hold_isnt_decoded() {
        // A grey PNG that says it's 16,000 by 12,000, with a row of pixels:
        // 192 MB, but its copy is 576 MB.
        let mut png = Vec::new();
        let row = image::GrayImage::new(16_000, 1);
        row.write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png).expect("encoded");
        png[20..24].copy_from_slice(&12_000_u32.to_be_bytes());
        let sum = !png[12..29].iter().fold(!0_u32, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| (sum >> 1) ^ (0xEDB8_8320 * (sum & 1)))
        });
        png[29..33].copy_from_slice(&sum.to_be_bytes());
        assert_eq!(open(&png, Format::Png, BOUNDS).map(|opened| held(&opened)).ok(), Some(768_000_000));
        assert!(decode(&png).is_none());
        // Decoded as RGB, it's copied only to turn it on its side.
        let small = jpeg(400, 600, 250);
        let mut opened = open(&small, Format::Jpeg, BOUNDS).expect("its header");
        opened.orientation = Orientation::Rotate180;
        assert_eq!(held(&opened), 720_000);
        opened.orientation = Orientation::Rotate90;
        assert_eq!(held(&opened), 1_440_000);
        assert_eq!(decode(&small).map(|picture| picture.dimensions()), Some((400, 600)));
    }

    /// The covers drawn, by key.
    static DRAWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// `key`'s cover is about to be drawn.
    pub(super) fn drawn(key: &str) {
        DRAWN.lock().expect("no test panics with it").push(key.to_owned());
    }

    fn draws(key: &str) -> usize {
        DRAWN.lock().expect("no test panics with it").iter().filter(|drawn| *drawn == key).count()
    }

    struct Setup {
        _dir: tempfile::TempDir,
        catalog: Catalog,
        blobs: Blobs,
    }

    async fn setup() -> Setup {
        let dir = tempfile::tempdir().expect("a folder");
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let blobs = Blobs::new(dir.path().join("blobs"));
        Setup { catalog: Catalog::new(context::Context::system(), db), blobs, _dir: dir }
    }

    impl Setup {
        /// The cover of one `poster`, stored.
        async fn cover_of(&self, poster: &[u8]) -> ComposedCover {
            let hash = self.blobs.put(poster.to_vec()).await.expect("stored");
            ComposedCover::new(CoverShape::Poster, vec![hash])
        }

        async fn ask(&self, cover: &ComposedCover) -> Option<String> {
            picture(&self.catalog, &self.blobs, cover).await.expect("answered")
        }
    }

    /// Asks `request` on until `done`, or fails if it isn't in a while.
    async fn until(done: impl Fn() -> bool, mut request: std::pin::Pin<Box<impl Future>>) {
        let asked = std::future::poll_fn(|cx| {
            if done() {
                return std::task::Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            let _ = request.as_mut().poll(cx);
            std::task::Poll::Pending
        });
        tokio::time::timeout(std::time::Duration::from_secs(20), asked).await.expect("it wasn't");
    }

    #[tokio::test]
    async fn a_cover_is_drawn_once_however_many_ask() {
        let s = setup().await;
        let cover = s.cover_of(&jpeg(303, 450, 10)).await;
        let asked = futures_util::future::join_all((0..8).map(|_| s.ask(&cover))).await;
        assert!(asked[0].is_some());
        assert!(asked.iter().all(|hash| *hash == asked[0]), "{asked:?}");
        assert_eq!(draws(&cover.key), 1);
        assert!(s.blobs.covers.lock().is_empty(), "nothing is remembered");
        // Gone from the store, it's drawn again.
        let hash = asked[0].as_deref().expect("made");
        std::fs::remove_file(s._dir.path().join("blobs").join(&hash[..2]).join(hash)).expect("there");
        assert_eq!(s.ask(&cover).await, asked[0]);
        assert_eq!(draws(&cover.key), 2);
    }

    #[tokio::test]
    async fn a_cover_is_finished_and_kept_though_its_request_went_away() {
        let s = setup().await;
        let cover = s.cover_of(&jpeg(304, 450, 10)).await;
        until(|| draws(&cover.key) > 0, Box::pin(s.ask(&cover))).await;
        let kept = async {
            loop {
                if let Some(hash) = kept(&s.catalog, &s.blobs, &cover).await.expect("read") {
                    return hash;
                }
                tokio::task::yield_now().await;
            }
        };
        let hash = tokio::time::timeout(std::time::Duration::from_secs(20), kept).await.expect("kept");
        assert_eq!(s.ask(&cover).await, Some(hash));
        assert_eq!(draws(&cover.key), 1);
    }

    #[tokio::test]
    async fn a_cover_nobody_waits_for_any_more_isnt_begun() {
        let making = Making::default();
        // Both turns are taken.
        let turns = making.turns.acquire_many(2).await.expect("they're free");
        let mut given_up = Box::pin(making.once("a", async { panic!("nobody waits for it") }));
        let mut stays = Box::pin(making.once("b", async { Ok(Some("made".to_owned())) }));
        let mut leaves = Box::pin(making.once("b", async { panic!("it's being made") }));
        futures_util::future::poll_fn(|cx| {
            assert!(given_up.as_mut().poll(cx).is_pending());
            assert!(stays.as_mut().poll(cx).is_pending());
            assert!(leaves.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop((given_up, leaves));
        until(|| !making.lock().contains_key("a"), Box::pin(std::future::pending::<()>())).await;
        drop(turns);
        assert_eq!(stays.await.expect("made"), Some("made".to_owned()));
        // Asked for again, it's begun again.
        let again = making.once("a", async { Ok(Some("again".to_owned())) }).await;
        assert_eq!(again.expect("made"), Some("again".to_owned()));
    }

    #[tokio::test]
    async fn a_cover_that_fails_is_told_to_all_who_wait_and_not_remembered() {
        let making = Making::default();
        let fails = || making.once("a", async { Err(io::Error::new(io::ErrorKind::StorageFull, "full")) });
        for failed in futures_util::future::join_all([fails(), fails()]).await {
            assert_eq!(failed.expect_err("it failed").kind(), io::ErrorKind::StorageFull);
        }
        assert!(making.once("a", async { panic!("on purpose") }).await.is_err());
        assert_eq!(making.once("a", async { Ok(None) }).await.expect("made"), None);
    }

    #[tokio::test]
    async fn a_cover_that_cant_be_made_is_remembered_though_its_request_went_away() {
        use crate::resize::tests::{panicking, panics};

        let s = setup().await;
        let poster = panicking(302, 450);
        let cover = s.cover_of(&poster).await;
        until(|| panics(&poster) > 0, Box::pin(s.ask(&cover))).await;
        until(|| s.blobs.resizer().has_failed(&cover.key), Box::pin(std::future::pending::<()>())).await;
    }

    #[tokio::test]
    async fn a_poster_whose_decoder_panics_makes_no_cover_and_isnt_tried_again() {
        use crate::resize::tests::{panicking, panics};

        let s = setup().await;
        let poster = panicking(301, 450);
        let cover = s.cover_of(&poster).await;
        let asked = futures_util::future::join_all((0..6).map(|_| s.ask(&cover))).await;
        assert!(asked.iter().all(Option::is_none), "as a poster that can't be read");
        assert_eq!(panics(&poster), 1);
        assert_eq!(s.ask(&cover).await, None);
        assert_eq!(panics(&poster), 1, "not tried again");
    }

    #[test]
    fn four_posters_meet_at_a_seam_of_night() {
        let posters: Vec<Vec<u8>> = (0..4).map(|_| jpeg(480, 720, 250)).collect();
        let made = image::load_from_memory(&draw(CoverShape::Poster, &posters).expect("a cover"))
            .expect("decoded")
            .into_rgb8();
        let seam = made.get_pixel(CELL.0 + 1, 100);
        assert!(seam.0[0] < 40 && seam.0[1] < 60, "{seam:?}");
        let cell = made.get_pixel(100, 100);
        assert!(cell.0[0] > 200, "{cell:?}");
    }

    #[test]
    fn a_lone_poster_stands_on_its_own_field_darkened() {
        let made = image::load_from_memory(&draw(CoverShape::Poster, &[jpeg(400, 600, 200)]).expect("a cover"))
            .expect("decoded")
            .into_rgb8();
        let field = made.get_pixel(10, 10);
        let front = made.get_pixel(WIDTH / 2, HEIGHT / 2);
        assert!(field.0[0] < front.0[0], "{field:?} {front:?}");
    }
    #[test]
    fn a_square_cover_is_four_posters_or_one() {
        let shades = [10, 90, 170, 250];
        let posters: Vec<Vec<u8>> = shades.iter().map(|shade| jpeg(500, 750, *shade)).collect();
        let read = |posters: &[Vec<u8>]| {
            let made = draw(CoverShape::Square, posters).expect("a cover");
            assert_eq!(size(&made), (SQUARE, SQUARE));
            image::load_from_memory(&made).expect("decoded").into_rgb8()
        };
        let four = read(&posters);
        let near = |picture: &RgbImage, x, y, shade: u8| picture.get_pixel(x, y).0[0].abs_diff(shade) < 6;
        for ((x, y), shade) in [(300, 300), (1100, 300), (300, 1100), (1100, 1100)].into_iter().zip(shades) {
            assert!(near(&four, x, y, shade), "{x}, {y}");
        }
        let seam = four.get_pixel(SQUARE_CELL, 1100);
        assert!(seam.0[1] < 90, "{seam:?}");
        let one = read(&posters[..1]);
        assert!(near(&one, 5, 5, 10) && near(&one, 1435, 1435, 10));
        // Never two or three: with fewer than four, the first stands alone.
        assert!(draw(CoverShape::Square, &posters[..3]).is_none());
        assert!(draw(CoverShape::Square, &[]).is_none());
    }

    #[test]
    fn a_wide_cover_is_three_posters_side_by_side_or_fewer_on_a_field() {
        let shades = [10, 90, 250];
        let posters: Vec<Vec<u8>> = shades.iter().map(|shade| jpeg(480, 720, *shade)).collect();
        let read = |posters: &[Vec<u8>]| {
            let made = draw(CoverShape::Wide, posters).expect("a cover");
            assert_eq!(size(&made), WIDE);
            image::load_from_memory(&made).expect("decoded").into_rgb8()
        };
        let near = |picture: &RgbImage, x, y, shade: u8| picture.get_pixel(x, y).0[0].abs_diff(shade) < 6;
        let three = read(&posters);
        for ((x, y), shade) in [(5, 5), (640, 360), (1275, 715)].into_iter().zip(shades) {
            assert!(near(&three, x, y, shade), "{x}, {y}");
        }
        assert_eq!(COLUMNS.map(|(x, across)| x + across), [425, 853, WIDE.0]);
        assert!(three.get_pixel(854, 360).0[0] < 200, "a seam");
        // Two whole, with the first's field around and between them.
        let two = read(&posters[1..]);
        assert!(near(&two, 455, 360, 90) && near(&two, 825, 360, 250));
        for x in [5, 640, 1275] {
            assert!(near(&two, x, 360, 50), "{x}");
        }
        let one = read(&posters[2..]);
        assert!(near(&one, 640, 90, 250) && near(&one, 440, 360, 138) && near(&one, 640, 80, 138));
        // One that can't be read is left out.
        let without = read(&[posters[0].clone(), b"no picture".to_vec(), posters[2].clone()]);
        assert!(near(&without, 455, 360, 10) && near(&without, 825, 360, 250));
        assert!(draw(CoverShape::Wide, &[b"no picture".to_vec()]).is_none());
        assert!(draw(CoverShape::Wide, &[]).is_none());
        assert!(draw(CoverShape::Wide, &[posters.clone(), posters].concat()).is_none());
    }
}
