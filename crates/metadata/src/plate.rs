//! Which plate a channel's logo sits on (DESIGN.md#live-tv, "The plate
//! follows the logo"): read from the logo's outer edge, the opaque pixels
//! next to see-through ones, where it meets the plate.
//!
//! - **Mostly white or light** (drawn for dark screens): [`Plate::Dark`].
//! - **Mostly dark ink** (drawn for light screens): [`Plate::Light`].
//! - **Light and dark both**, a quarter of the edge or more each:
//!   [`Plate::Mid`], the gray where both still read (#272).
//! - **Colors, or a box of its own** (no see-through edge): [`Plate::Panel`].
//!
//! Logos come from providers, so they're untrusted: the size is read from
//! the header first and one over [`MAX_PIXELS`] or [`MAX_SIDE`] isn't
//! decoded; decoding has its own allocation limit; only the first frame of
//! an animation is read. A logo that can't be read gets [`Plate::Mid`].

use std::io::Cursor;

use image::{ImageDecoder, ImageReader, Limits};

use crate::picture::{self, Format};

/// The most pixels a logo may have to be read: 2048 by 2048, 16 MB as RGBA.
pub const MAX_PIXELS: u64 = 4_194_304;
/// The longest side a logo may have to be read.
const MAX_SIDE: u32 = 4096;
/// The most a decoder may allocate at once.
const MAX_ALLOC: u64 = 32 << 20;
/// What a channel's logo is read within.
const BOUNDS: Bounds = Bounds { max_pixels: MAX_PIXELS, max_side: MAX_SIDE, max_alloc: MAX_ALLOC };

/// How large an untrusted picture may be to be decoded: its pixels, its
/// longest side, and what its decoder may allocate at once.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    pub(crate) max_pixels: u64,
    pub(crate) max_side: u32,
    pub(crate) max_alloc: u64,
}
/// Edge pixels at least, for the edge to say anything; fewer and the logo
/// is as good as a box.
const EDGE_AT_LEAST: usize = 16;
/// An edge pixel is opaque from this alpha; its neighbour see-through
/// under [`CLEAR_UNDER`].
const OPAQUE_FROM: u8 = 160;
const CLEAR_UNDER: u8 = 96;

/// The plate a logo sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plate {
    /// The theme's night surface, for a white or light logo.
    Dark,
    /// The theme's light plate, for dark ink.
    Light,
    /// The theme's panel, for colors or a logo boxed in its own.
    Panel,
    /// The mid gray, for a logo edged in both white and black.
    Mid,
}

impl Plate {
    /// As the API and the database name it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Panel => "panel",
            Self::Mid => "mid",
        }
    }

    /// From [`Plate::as_str`]'s names; `None` for any other.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "dark" => Self::Dark,
            "light" => Self::Light,
            "panel" => Self::Panel,
            "mid" => Self::Mid,
            _ => return None,
        })
    }
}

/// The plate for the logo in `bytes`. Decodes it, within the limits above:
/// call it off the async threads.
pub fn of(bytes: &[u8]) -> Plate {
    rgba(bytes, BOUNDS, false).map_or(Plate::Mid, |(w, h, pixels)| of_pixels(w, h, &pixels))
}

/// The picture decoded as 8-bit RGBA, within `bounds`; `None` when it
/// isn't a picture, is too large, or can't be decoded. Only an animation's
/// first frame is read. One without alpha has no pixels (empty) unless
/// `opaque` asks for them too.
pub(crate) fn rgba(bytes: &[u8], bounds: Bounds, opaque: bool) -> Option<(u32, u32, Vec<u8>)> {
    let Bounds { max_pixels, max_side, max_alloc } = bounds;
    let too_large = |w: u32, h: u32| w > max_side || h > max_side || u64::from(w) * u64::from(h) > max_pixels;
    let (format, width, height) = picture::read(bytes)?;
    if too_large(width, height) {
        return None;
    }
    let mut reader = ImageReader::with_format(
        Cursor::new(bytes),
        match format {
            Format::Jpeg => image::ImageFormat::Jpeg,
            Format::Png => image::ImageFormat::Png,
            Format::Webp => image::ImageFormat::WebP,
            Format::Gif => image::ImageFormat::Gif,
        },
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    // The header read again by the decoder: it's what's decoded.
    if w == 0 || h == 0 || too_large(w, h) {
        return None;
    }
    // A picture without alpha is a box of its own: nothing to decode.
    if !opaque && !decoder.color_type().has_alpha() {
        return Some((w, h, Vec::new()));
    }
    let decoded = image::DynamicImage::from_decoder(decoder).ok()?;
    Some((w, h, decoded.into_rgba8().into_raw()))
}

/// The plate for `width` by `height` RGBA pixels; none (empty) is a picture
/// without see-through parts.
fn of_pixels(width: u32, height: u32, pixels: &[u8]) -> Plate {
    let (w, h) = (width as usize, height as usize);
    if pixels.len() != w * h * 4 {
        return Plate::Panel;
    }
    let alpha = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
    let (mut edge, mut light, mut dark) = (0_usize, 0_usize, 0_usize);
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) < OPAQUE_FROM {
                continue;
            }
            // Next to a see-through pixel; the picture's own border isn't one.
            let clear = (x > 0 && alpha(x - 1, y) < CLEAR_UNDER)
                || (x + 1 < w && alpha(x + 1, y) < CLEAR_UNDER)
                || (y > 0 && alpha(x, y - 1) < CLEAR_UNDER)
                || (y + 1 < h && alpha(x, y + 1) < CLEAR_UNDER);
            if !clear {
                continue;
            }
            edge += 1;
            let at = (y * w + x) * 4;
            let l = luminance(pixels[at], pixels[at + 1], pixels[at + 2]);
            if l >= LIGHT_FROM {
                light += 1;
            } else if l <= DARK_TO {
                dark += 1;
            }
        }
    }
    if edge < EDGE_AT_LEAST {
        return Plate::Panel;
    }
    // In quarters of the edge, without floats: 4 × part against the edge.
    let (light4, dark4) = (light * 4, dark * 4);
    if light4 >= edge && dark4 >= edge {
        Plate::Mid
    } else if light * 5 >= edge * 2 {
        // Two fifths of the edge or more light, under a quarter dark.
        Plate::Dark
    } else if dark * 5 >= edge * 2 {
        Plate::Light
    } else {
        Plate::Panel
    }
}

/// Light from this relative luminance: white, pale tints, light grays.
const LIGHT_FROM: f32 = 0.55;
/// Dark ink up to this: black, near-black navies and grays.
const DARK_TO: f32 = 0.05;

/// Relative luminance (WCAG) of an sRGB color.
pub(crate) fn luminance(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// An sRGB channel as linear light, 0 to 1.
pub(crate) fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w` by `h` see-through picture with a box of `color` inside, and
    /// `other` filling its right half when given.
    fn drawn(w: u32, h: u32, color: [u8; 3], other: Option<[u8; 3]>) -> Vec<u8> {
        let mut pixels = vec![0_u8; (w * h * 4) as usize];
        for y in h / 4..h * 3 / 4 {
            for x in w / 8..w * 7 / 8 {
                let c = match other {
                    Some(o) if x >= w / 2 => o,
                    _ => color,
                };
                let at = ((y * w + x) * 4) as usize;
                pixels[at..at + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        pixels
    }

    fn png(w: u32, h: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(pixels, w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }
    use image::ImageEncoder;

    #[test]
    fn the_edge_picks_the_plate() {
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [255, 255, 255], None)), Plate::Dark);
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [240, 253, 244], None)), Plate::Dark, "pale");
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [20, 32, 43], None)), Plate::Light, "navy ink");
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [200, 16, 46], None)), Plate::Panel, "red");
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [255, 255, 255], Some([17, 17, 17]))), Plate::Mid);
        assert_eq!(
            of_pixels(64, 40, &drawn(64, 40, [255, 255, 255], Some([29, 78, 216]))),
            Plate::Dark,
            "white and blue"
        );
        assert_eq!(of_pixels(64, 40, &drawn(64, 40, [29, 78, 216], Some([0, 0, 0]))), Plate::Light, "blue and black");
    }

    #[test]
    fn a_box_of_its_own_takes_the_panel() {
        // Opaque all over: no see-through edge.
        assert_eq!(of_pixels(8, 8, &[255; 8 * 8 * 4]), Plate::Panel);
        assert_eq!(of_pixels(8, 8, &[]), Plate::Panel, "no alpha");
        // A JPEG has no alpha at all.
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .write_image(&[255; 16 * 16 * 3], 16, 16, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(of(&jpeg), Plate::Panel);
    }

    #[test]
    fn a_png_is_read_whole() {
        assert_eq!(of(&png(64, 40, &drawn(64, 40, [255, 255, 255], None))), Plate::Dark);
        assert_eq!(of(&png(64, 40, &drawn(64, 40, [0, 0, 0], None))), Plate::Light);
    }

    #[test]
    fn what_cant_be_read_takes_the_mid_plate() {
        assert_eq!(of(b"<svg/>"), Plate::Mid);
        assert_eq!(of(&crate::picture::tests::png_of(64, 40)), Plate::Mid, "cut short");
        // A header saying it's huge: never decoded.
        assert_eq!(of(&crate::picture::tests::png_of(5000, 5000)), Plate::Mid);
        assert_eq!(of(&crate::picture::tests::png_of(4096, 4096)), Plate::Mid, "over the pixels");
    }

    #[test]
    fn names_go_both_ways() {
        for plate in [Plate::Dark, Plate::Light, Plate::Panel, Plate::Mid] {
            assert_eq!(Plate::named(plate.as_str()), Some(plate));
        }
        assert_eq!(Plate::named("grey"), None);
    }
}
