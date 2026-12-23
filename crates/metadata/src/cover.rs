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
//! Made on the processor pool, at most two at once, beside resizes, with
//! the crates resizing uses (`image` to decode, place and encode;
//! `fast_image_resize` to scale). A collection's four works are read from
//! their posters' 480-pixel card copies (each cell is 479 wide); the wider
//! places from the posters as stored. A cover is stored in the blob store
//! like any picture, under a key ([`catalog::CoverShape::key`]: the shape,
//! the layout's version and the posters' hashes in order), so it's remade only when one of them or
//! the layout changes.

use std::io;
use std::sync::LazyLock;

use fast_image_resize as fir;
use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, Rgb, RgbImage};
use tokio::sync::Semaphore;

use catalog::{Catalog, ComposedCover, Cover, CoverShape, Picture};

use crate::blobs::Blobs;
use crate::picture::Format;
use crate::resize::{Ask, BOUNDS, MAX_HELD, caught, on_its_side, open};

/// A cover's size.
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 1440;
/// A square cover's width and height.
pub const SQUARE: u32 = 1440;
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
static MAKING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(2));

/// Makes `cover` from its posters (one to four, in order) and keeps it in
/// `blobs`: its hash. `None` when a poster isn't in the blob store, or can't
/// be read: then the cover isn't tried again until the next start.
async fn compose(blobs: &Blobs, cover: &ComposedCover) -> io::Result<Option<String>> {
    let (shape, hashes) = (cover.shape, &cover.posters);
    if hashes.is_empty() || hashes.len() > AT_MOST || blobs.resizer().has_failed(&cover.key) {
        return Ok(None);
    }
    let turn = MAKING.acquire().await.map_err(io::Error::other)?;
    // Tried by another request while this one waited.
    if blobs.resizer().has_failed(&cover.key) {
        return Ok(None);
    }
    // A collection's four fill cells as wide as a card's copy; the rest are
    // wider.
    let mut posters = Vec::with_capacity(hashes.len());
    for hash in hashes {
        let bytes = if shape == CoverShape::Poster && hashes.len() == AT_MOST {
            let ask = Ask { max_width: Some(CARD_WIDTH), ..Ask::default() };
            blobs.made(hash, &ask).await?.map(|made| made.bytes)
        } else {
            blobs.read(hash).await?
        };
        let Some(bytes) = bytes else { return Ok(None) };
        posters.push(bytes);
    }
    // It holds its turn to the end, and is remembered if it can't be made,
    // even if the request goes away.
    let (resizer, wanted) = (blobs.resizer().clone(), cover.clone());
    let made = blobs.resizer().run(move || {
        let _turn = turn;
        let made = caught(|| draw(shape, &posters)).flatten();
        if made.is_none() {
            resizer.failed(&wanted.key);
            let posters = &wanted.posters;
            tracing::warn!(key = wanted.key, ?posters, "a cover can't be made: one of its posters can't be read");
        }
        made
    });
    match made.await? {
        Some(made) => Ok(Some(blobs.put(made).await?)),
        None => Ok(None),
    }
}

/// The cover of `posters`, as a JPEG; `None` if one can't be read. Each is
/// decoded as it's laid, so one at a time is held whole.
fn draw(shape: CoverShape, posters: &[Vec<u8>]) -> Option<Vec<u8>> {
    let cover = match shape {
        CoverShape::Poster => poster(posters),
        CoverShape::Square => square(posters),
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
    let mut cover = RgbImage::from_pixel(WIDTH, HEIGHT, SEAM);
    match posters {
        [one] => {
            let one = &decode(one)?;
            let small = fit(one, FIELD_WIDTH, FIELD_WIDTH * 3 / 2, 0.5, fir::FilterType::Box)?;
            let mut field = fit(&small, WIDTH, HEIGHT, 0.5, fir::FilterType::Bilinear)?;
            for pixel in field.pixels_mut() {
                for channel in &mut pixel.0 {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let darker = (f32::from(*channel) * FIELD_LIGHT).round() as u8;
                    *channel = darker;
                }
            }
            place(&mut cover, &field, 0, 0);
            let front = fit(one, LONE.0, LONE.1, 0.5, fir::FilterType::Lanczos3)?;
            place(&mut cover, &front, (WIDTH - LONE.0) / 2, (HEIGHT - LONE.1) / 2);
        }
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

/// A poster decoded, turned as its EXIF says; `None` if it can't be, or it
/// and its copies would take more than [`MAX_HELD`].
fn decode(bytes: &[u8]) -> Option<RgbImage> {
    let format = Format::of(bytes)?;
    let (decoder, orientation) = open(bytes, format, BOUNDS).ok()?;
    if held(&decoder, orientation) > MAX_HELD {
        return None;
    }
    let mut decoded = DynamicImage::ImageRgb8(DynamicImage::from_decoder(decoder).ok()?.into_rgb8());
    decoded.apply_orientation(orientation);
    Some(decoded.into_rgb8())
}

/// What [`decode`] holds at once at most, in bytes, but for what the
/// decoder makes for itself: a poster as it's decoded and its copy as RGB,
/// then that and its copy turned.
fn held(decoder: &impl ImageDecoder, orientation: Orientation) -> u64 {
    let (width, height) = decoder.dimensions();
    let rgb = u64::from(width) * u64::from(height) * 3;
    let copied = if decoder.color_type() == ColorType::Rgb8 { 0 } else { rgb };
    let turned = if on_its_side(orientation) { rgb * 2 } else { 0 };
    decoder.total_bytes().saturating_add(copied).max(turned)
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
    let kept = catalog.composed_cover(&cover.key).await.map_err(io::Error::other)?;
    if let Some((_, Some(hash))) = &kept {
        // Served, so seen: kept from being forgotten while it's shown. Only
        // for the cleaning, so a failure to note it serves it all the same.
        if let Err(err) = catalog.remember_covers(&[cover]).await {
            tracing::warn!("a cover served can't be noted as seen: {err}");
        }
        // Looked for after it's noted, so one forgotten meanwhile is made
        // again rather than served gone.
        if blobs.read_exists(hash).await {
            return Ok(Some(hash.clone()));
        }
    }
    let Some(hash) = compose(blobs, cover).await? else { return Ok(None) };
    catalog.cover_made(cover, Some(&hash)).await.map_err(io::Error::other)?;
    Ok(Some(hash))
}

#[cfg(test)]
mod tests {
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
        let (decoder, _) = open(&png, Format::Png, BOUNDS).expect("its header is right");
        assert_eq!(held(&decoder, Orientation::NoTransforms), 768_000_000);
        assert!(decode(&png).is_none());
        // Decoded as RGB, it's copied only to turn it on its side.
        let small = jpeg(400, 600, 250);
        let (decoder, _) = open(&small, Format::Jpeg, BOUNDS).expect("its header");
        assert_eq!(held(&decoder, Orientation::Rotate180), 720_000);
        assert_eq!(held(&decoder, Orientation::Rotate90), 1_440_000);
        assert_eq!(decode(&small).map(|picture| picture.dimensions()), Some((400, 600)));
    }

    #[tokio::test]
    async fn a_cover_that_cant_be_made_is_remembered_though_its_request_went_away() {
        use crate::resize::tests::{panicking, panics};

        let dir = tempfile::tempdir().expect("a folder");
        let blobs = Blobs::new(dir.path());
        let poster = panicking(302, 450);
        let hash = blobs.put(poster.clone()).await.expect("stored");
        let cover = ComposedCover { shape: CoverShape::Poster, key: "gone".to_owned(), posters: vec![hash] };
        let mut request = Box::pin(compose(&blobs, &cover));
        let begun = std::future::poll_fn(|cx| {
            if panics(&poster) > 0 {
                return std::task::Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            request.as_mut().poll(cx).map(|_| ())
        });
        tokio::time::timeout(std::time::Duration::from_secs(20), begun).await.expect("it's drawn");
        drop(request);
        let remembered = async {
            while !blobs.resizer().has_failed(&cover.key) {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), remembered).await.expect("remembered");
    }

    #[tokio::test]
    async fn a_poster_whose_decoder_panics_makes_no_cover_and_isnt_tried_again() {
        use crate::resize::tests::{panicking, panics};

        let dir = tempfile::tempdir().expect("a folder");
        let blobs = Blobs::new(dir.path());
        let poster = panicking(301, 450);
        let hash = blobs.put(poster.clone()).await.expect("stored");
        let cover = ComposedCover { shape: CoverShape::Poster, key: "key".to_owned(), posters: vec![hash] };
        let asked = futures_util::future::join_all((0..6).map(|_| compose(&blobs, &cover))).await;
        for made in asked {
            assert_eq!(made.expect("as a poster that can't be read"), None);
        }
        let tried = panics(&poster);
        assert!((1..=2).contains(&tried), "{tried}: once for each cover made at once");
        assert_eq!(compose(&blobs, &cover).await.expect("as before"), None);
        assert_eq!(panics(&poster), tried, "not tried again");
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
}
