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
//! Made on the processor pool, at most two at once, beside resizes, with
//! the crates resizing uses (`image` to decode, place and encode;
//! `fast_image_resize` to scale). Four works are read from their posters'
//! 480-pixel card copies (each cell is 479 wide); the wider places from the
//! posters as stored. A cover is stored in the blob store like any
//! picture, under a key ([`catalog::cover_key`]: the layout's version and
//! the posters' hashes in order), so it's remade only when one of them or
//! the layout changes.

use std::io;
use std::sync::LazyLock;

use fast_image_resize as fir;
use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, Rgb, RgbImage};
use tokio::sync::Semaphore;

use catalog::{Catalog, Cover, Picture};

use crate::blobs::Blobs;
use crate::picture::Format;
use crate::resize::{Ask, reader};

/// A cover's size.
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 1440;
/// The most posters a cover is made from.
pub const AT_MOST: usize = catalog::COVER_WORKS;

/// The seam between cells: the theme's `night`.
const SEAM: Rgb<u8> = Rgb([0x0c, 0x1f, 0x19]);
/// A cell of the 2×2: half the cover less the seam.
const CELL: (u32, u32) = (479, 719);
/// Where the second column and row start.
const SECOND: (u32, u32) = (WIDTH - CELL.0, HEIGHT - CELL.1);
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

/// Makes the cover of the posters `hashes` (one to four, in order) and
/// keeps it in `blobs`: its hash. `None` when a poster isn't in the blob
/// store or can't be read.
pub async fn compose(blobs: &Blobs, hashes: &[String]) -> io::Result<Option<String>> {
    if hashes.is_empty() || hashes.len() > AT_MOST {
        return Ok(None);
    }
    let _turn = MAKING.acquire().await.map_err(io::Error::other)?;
    // Four fill cells as wide as a card's copy; the rest are wider.
    let mut posters = Vec::with_capacity(hashes.len());
    for hash in hashes {
        let bytes = if hashes.len() == AT_MOST {
            let ask = Ask { max_width: Some(CARD_WIDTH), ..Ask::default() };
            blobs.made(hash, &ask).await?.map(|made| made.bytes)
        } else {
            blobs.read(hash).await?
        };
        let Some(bytes) = bytes else { return Ok(None) };
        posters.push(bytes);
    }
    let made = blobs.resizer().run(move || draw(&posters)).await?;
    match made {
        Some(bytes) => Ok(Some(blobs.put(bytes).await?)),
        None => Ok(None),
    }
}

/// The cover of `posters`, as a JPEG; `None` if one can't be read.
pub fn draw(posters: &[Vec<u8>]) -> Option<Vec<u8>> {
    let pictures: Vec<RgbImage> = posters.iter().map(|bytes| decode(bytes)).collect::<Option<_>>()?;
    let mut cover = RgbImage::from_pixel(WIDTH, HEIGHT, SEAM);
    match pictures.as_slice() {
        [one] => {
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
            place(&mut cover, &fit(first, CELL.0, HEIGHT, 0.5, fir::FilterType::Lanczos3)?, 0, 0);
            place(&mut cover, &fit(second, CELL.0, HEIGHT, 0.5, fir::FilterType::Lanczos3)?, SECOND.0, 0);
        }
        [first, second, third] => {
            place(&mut cover, &fit(first, CELL.0, CELL.1, 0.5, fir::FilterType::Lanczos3)?, 0, 0);
            place(&mut cover, &fit(second, CELL.0, CELL.1, 0.5, fir::FilterType::Lanczos3)?, SECOND.0, 0);
            place(&mut cover, &fit(third, WIDTH, CELL.1, 0.4, fir::FilterType::Lanczos3)?, 0, SECOND.1);
        }
        [a, b, c, d] => {
            for (picture, (x, y)) in [a, b, c, d].into_iter().zip([(0, 0), (SECOND.0, 0), (0, SECOND.1), SECOND]) {
                place(&mut cover, &fit(picture, CELL.0, CELL.1, 0.5, fir::FilterType::Lanczos3)?, x, y);
            }
        }
        _ => return None,
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, QUALITY).encode_image(&cover).ok()?;
    Some(out)
}

/// A poster decoded, turned as its EXIF says, within the bounds resizing
/// keeps.
fn decode(bytes: &[u8]) -> Option<RgbImage> {
    let format = Format::of(bytes)?;
    let mut decoder = reader(bytes, format).into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut decoded = DynamicImage::from_decoder(decoder).ok()?;
    decoded.apply_orientation(orientation);
    Some(decoded.into_rgb8())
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
    let source = DynamicImage::ImageRgb8(picture.clone());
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
        Cover::Composed(composed) => Picture {
            kind: kind.to_owned(),
            hash: composed.key.clone(),
            width: Some(i64::from(WIDTH)),
            height: Some(i64::from(HEIGHT)),
            tone: None,
        },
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
        Cover::Composed(composed) => picture(catalog, blobs, &composed.key, &composed.posters).await,
    }
}

/// The picture of the composed cover `key`, made from `posters` if it
/// isn't yet, or is gone from the blob store: its hash, and none when a
/// poster can't be read. Each cover made is kept as its key, so the next
/// request is served it.
async fn picture(catalog: &Catalog, blobs: &Blobs, key: &str, posters: &[String]) -> io::Result<Option<String>> {
    let kept = catalog.composed_cover(key).await.map_err(io::Error::other)?;
    if let Some((_, Some(hash))) = &kept {
        // Served, so seen: kept from being forgotten while it's shown. Only
        // for the cleaning, so a failure to note it serves it all the same.
        let cover = catalog::ComposedCover { key: key.to_owned(), posters: posters.to_vec(), works: Vec::new() };
        if let Err(err) = catalog.remember_covers(&[&cover]).await {
            tracing::warn!("a cover served can't be noted as seen: {err}");
        }
        // Looked for after it's noted, so one forgotten meanwhile is made
        // again rather than served gone.
        if blobs.read_exists(hash).await {
            return Ok(Some(hash.clone()));
        }
    }
    let Some(hash) = compose(blobs, posters).await? else { return Ok(None) };
    catalog.cover_made(key, posters, Some(&hash)).await.map_err(io::Error::other)?;
    // A new cover is when old ones pile up: those no listing has named for
    // a month go, pictures and all.
    match catalog.forget_unseen_covers().await {
        Ok(gone) => {
            for old in gone {
                if let Err(err) = blobs.remove(&old).await {
                    tracing::warn!("an old cover's picture can't be removed: {err}");
                }
            }
        }
        Err(err) => tracing::warn!("old covers can't be forgotten: {err}"),
    }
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
            let made = draw(&posters).expect("a cover");
            assert_eq!(size(&made), (WIDTH, HEIGHT), "{n} posters");
        }
        assert!(draw(&[]).is_none());
        assert!(draw(&[b"not a picture".to_vec()]).is_none());
    }

    #[test]
    fn four_posters_meet_at_a_seam_of_night() {
        let posters: Vec<Vec<u8>> = (0..4).map(|_| jpeg(480, 720, 250)).collect();
        let made = image::load_from_memory(&draw(&posters).expect("a cover")).expect("decoded").into_rgb8();
        let seam = made.get_pixel(CELL.0 + 1, 100);
        assert!(seam.0[0] < 40 && seam.0[1] < 60, "{seam:?}");
        let cell = made.get_pixel(100, 100);
        assert!(cell.0[0] > 200, "{cell:?}");
    }

    #[test]
    fn a_lone_poster_stands_on_its_own_field_darkened() {
        let made =
            image::load_from_memory(&draw(&[jpeg(400, 600, 200)]).expect("a cover")).expect("decoded").into_rgb8();
        let field = made.get_pixel(10, 10);
        let front = made.get_pixel(WIDTH / 2, HEIGHT / 2);
        assert!(field.0[0] < front.0[0], "{field:?} {front:?}");
    }
}
