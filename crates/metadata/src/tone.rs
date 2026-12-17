//! A title logo's tone (catalog.md#artwork): `light` or `dark`, from the
//! average relative luminance of its visible pixels, each weighted by its
//! alpha. A light logo reads over dark art; a client shows the title as
//! text in place of a dark one. Channels' logos have a plate of their own,
//! read from their edge ([`crate::plate`]); this reads the same way, within
//! its own bounds.
//!
//! It's read once, when a logo is kept: a provider's as it's fetched, and
//! the others (beside the files, an owner's, those kept before tones were)
//! by the artwork job from their copies in `blobs/` ([`read_kept`]), never
//! fetched again for it. Logos are untrusted pictures: one is decoded only
//! within [`BOUNDS`] (a 2000 by 4000 logo fits, as does a 5000 by 1400 one), [`TONES_AT_ONCE`] at a
//! time, on the processor pool pictures are made on. One that can't be
//! read, or shows nothing, is dark, so a client shows the title.

use catalog::{Catalog, CatalogError};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::blobs::Blobs;
use crate::plate::{Bounds, linear, rgba};

/// What a logo is read within: 8 million pixels (2000 by 4000, 32 MB as
/// RGBA), 8192 a side, its decoder allocating 48 MB at most.
pub(crate) const BOUNDS: Bounds = Bounds { max_pixels: 8_388_608, max_side: 8192, max_alloc: 48 << 20 };
/// Logos read at once: each up to 32 MB or so decoded.
pub const TONES_AT_ONCE: usize = 1;
static TONES: Semaphore = Semaphore::const_new(TONES_AT_ONCE);
/// Light from this average relative luminance: 3:1 against `night`
/// (DESIGN.md), the dark a logo sits on, in every theme (their `night`s
/// are 0.010 to 0.011), the contrast large text and graphics need.
const LIGHT_FROM: f32 = 0.134;
/// Logos without a tone read from the catalog at a time.
const PAGE: u32 = 32;

/// A logo's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Reads over dark art.
    Light,
    /// Doesn't: a client shows the title as text over dark art.
    Dark,
}

impl Tone {
    /// As the API and the database name it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// From [`Tone::as_str`]'s names; `None` for any other.
    pub fn named(name: &str) -> Option<Self> {
        [Self::Light, Self::Dark].into_iter().find(|tone| tone.as_str() == name)
    }
}

/// The tone of the logo in `bytes`. Decodes it, within [`BOUNDS`]: call
/// it off the async threads.
pub fn of(bytes: &[u8]) -> Tone {
    rgba(bytes, BOUNDS, true).and_then(|(_, _, pixels)| of_pixels(&pixels)).unwrap_or(Tone::Dark)
}

/// The tone of RGBA `pixels`; `None` when none is visible.
fn of_pixels(pixels: &[u8]) -> Option<Tone> {
    // Linear light by channel value, worked out once.
    let mut table = [0_f32; 256];
    for (c, value) in (0_u8..=255).zip(table.iter_mut()) {
        *value = linear(c);
    }
    let (mut weighted, mut weight) = (0_f64, 0_f64);
    for &[r, g, b, a] in pixels.as_chunks::<4>().0 {
        let lum = 0.2126 * table[usize::from(r)] + 0.7152 * table[usize::from(g)] + 0.0722 * table[usize::from(b)];
        let alpha = f64::from(a);
        weighted += f64::from(lum) * alpha;
        weight += alpha;
    }
    (weight > 0.0).then(|| if weighted / weight >= f64::from(LIGHT_FROM) { Tone::Light } else { Tone::Dark })
}

/// The tone of the logo kept as `hash`: its bytes read from `blobs/` only
/// once its turn comes ([`TONES_AT_ONCE`]), so those waiting hold none,
/// then read on the processor pool. One whose reading panics is dark;
/// `None` when it can't be read now (its copy is gone, reported to be
/// fetched or read again; the store failed; or the pool is stopping).
pub(crate) async fn read(blobs: &Blobs, hash: &str) -> Option<Tone> {
    let read = {
        let _permit = TONES.acquire().await.ok()?;
        match blobs.read(hash).await {
            Ok(Some(bytes)) => {
                let tone = blobs.resizer().run(move || std::panic::catch_unwind(|| of(&bytes)).unwrap_or(Tone::Dark));
                return tone.await.ok();
            }
            read => read,
        }
    };
    // Reported once the turn is given up: the report writes to the catalog.
    match read {
        Ok(_) => blobs.report_missing(hash).await,
        Err(err) => tracing::warn!("a logo's tone can't be read yet: {err}"),
    }
    None
}

/// What [`read_kept`] read.
#[derive(Debug, Default)]
pub struct Toned {
    /// Logos whose tone was read.
    pub logos: usize,
    /// The works they're of, for pages showing them to refresh.
    pub works: Vec<Uuid>,
}

/// Reads the tone of every logo kept without one, from its copy in
/// `blobs/`, into `toned`, which keeps what was read though it ends in
/// failure. One whose copy is gone is reported missing, so it's fetched or
/// read again.
pub async fn read_kept(
    catalog: &Catalog,
    blobs: &Blobs,
    stop: impl Fn() -> bool,
    toned: &mut Toned,
) -> Result<(), CatalogError> {
    let mut after: Option<Uuid> = None;
    loop {
        let page = catalog.logos_without_tone(after, PAGE).await?;
        let Some(last) = page.last() else { return Ok(()) };
        after = Some(last.id);
        for logo in &page {
            if stop() {
                return Ok(());
            }
            if let Some(tone) = read(blobs, &logo.hash).await
                && catalog.logo_toned(logo, tone.as_str()).await?
            {
                toned.logos += 1;
                toned.works.extend(logo.work);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use image::ImageEncoder;

    use super::*;

    /// `w` by `h` RGBA pixels of `color`, all at `alpha`.
    fn filled(w: usize, h: usize, color: [u8; 3], alpha: u8) -> Vec<u8> {
        [color[0], color[1], color[2], alpha].repeat(w * h)
    }

    use crate::picture::tests::rgba_png as png;

    #[test]
    fn names_go_both_ways() {
        for tone in [Tone::Light, Tone::Dark] {
            assert_eq!(Tone::named(tone.as_str()), Some(tone));
        }
        assert_eq!(Tone::named("grey"), None);
    }

    #[test]
    fn white_is_light_and_black_is_dark() {
        assert_eq!(of(&png(40, 20, &filled(40, 20, [255, 255, 255], 255))), Tone::Light);
        assert_eq!(of(&png(40, 20, &filled(40, 20, [0, 0, 0], 255))), Tone::Dark);
    }

    #[test]
    fn colors_go_by_their_luminance() {
        assert_eq!(of_pixels(&filled(8, 8, [240, 200, 40], 255)), Some(Tone::Light), "gold");
        assert_eq!(of_pixels(&filled(8, 8, [229, 9, 20], 255)), Some(Tone::Light), "bright red: 4.3:1 on night");
        assert_eq!(of_pixels(&filled(8, 8, [200, 16, 46], 255)), Some(Tone::Dark), "deep red: under 3:1");
        assert_eq!(of_pixels(&filled(8, 8, [29, 78, 216], 255)), Some(Tone::Dark), "royal blue");
        assert_eq!(of_pixels(&filled(8, 8, [140, 140, 140], 255)), Some(Tone::Light), "mid gray");
    }

    #[test]
    fn only_what_shows_counts() {
        // White everywhere but see-through, with a few black pixels shown.
        let mut pixels = filled(40, 20, [255, 255, 255], 0);
        for at in (0..pixels.len()).step_by(4).take(12) {
            pixels[at..at + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
        assert_eq!(of(&png(40, 20, &pixels)), Tone::Dark);
        // Half shown: weighted by alpha, white faint, black opaque.
        let mut pixels = filled(10, 10, [255, 255, 255], 20);
        pixels.extend(filled(10, 10, [0, 0, 0], 255));
        assert_eq!(of_pixels(&pixels), Some(Tone::Dark));
        assert_eq!(of_pixels(&filled(4, 4, [255, 255, 255], 0)), None, "nothing shows");
    }

    #[test]
    fn what_cant_be_read_is_dark() {
        assert_eq!(of(b"<svg/>"), Tone::Dark);
        assert_eq!(of(&png(8, 8, &filled(8, 8, [255, 255, 255], 0))), Tone::Dark, "nothing shows");
        // A header saying it's larger than may be read: never decoded.
        assert_eq!(of(&crate::picture::tests::png_of(4096, 4096)), Tone::Dark);
        assert_eq!(of(&crate::picture::tests::png_of(9000, 100)), Tone::Dark, "over the side");
    }

    #[test]
    fn a_tall_full_size_logo_is_read() {
        // As large as TMDB makes an SVG asked for as a PNG, and taller.
        let (w, h) = (2000, 3500);
        assert_eq!(of(&png(w, h, &filled(w as usize, h as usize, [250, 250, 250], 255))), Tone::Light);
        let (w, h) = (5000, 1400);
        assert_eq!(of(&png(w, h, &filled(w as usize, h as usize, [250, 250, 250], 255))), Tone::Light, "wide");
    }

    #[test]
    fn an_opaque_picture_is_read_whole() {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .write_image(&[250; 16 * 16 * 3], 16, 16, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(of(&jpeg), Tone::Light);
    }
}
