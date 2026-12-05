//! How long resizing a large poster and backdrop takes, and (run under
//! `/usr/bin/time -l` or `-v`) the memory it holds at most:
//!
//!   cargo run --release -p metadata --example resize [case]
//!
//! The pictures are made here: a gradient with noise, so they're as large
//! as photographs, resized as apps ask most. The cases, all by default:
//!
//! - `poster`: a 2000 by 3000 poster of about 2 MB, at 300 and 600 wide;
//! - `backdrop`: a 3840 by 2160 backdrop of about 3 MB, at 780 and 1920;
//! - `card`: a w780 poster as TMDB gives it, at the card widths the server
//!   makes as it's fetched (`CARD_WIDTHS`);
//! - `turned`: an 8-bit 6000 by 4000 JPEG stored on its side (its EXIF
//!   turns it), at 480: near the cap, made smaller before it's turned;
//! - `deep`: the same as a 16-bit PNG: near the cap, the unusual picture
//!   whose resize is bounded whole, so it's served as it's stored.
//!
//! The pictures are kept in the system's temporary folder once made, so a
//! second run measures resizing alone: run each case on its own, twice, to
//! read its memory.
#![allow(clippy::disallowed_methods, reason = "measuring the time it takes")]
#![allow(clippy::unwrap_used, reason = "a measurement, not the server")]

use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage};
use metadata::{Ask, Resizer};

fn photo(width: u32, height: u32) -> Vec<u8> {
    let mut seed: u32 = 0x1234_5678;
    let picture = RgbImage::from_fn(width, height, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 24) as u8 / 4;
        Rgb([((x / 8) % 256) as u8 / 2 + noise, ((y / 8) % 256) as u8 / 2 + noise, 100 + noise])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90).encode_image(&picture).unwrap();
    out
}

/// `jpeg` with an EXIF block saying to turn it a quarter clockwise.
fn on_its_side(jpeg: &[u8]) -> Vec<u8> {
    let mut exif = b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01".to_vec();
    exif.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&exif);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// The picture `name` names, made by `make` the first time and kept in the
/// system's temporary folder.
fn kept(name: &str, make: fn() -> Vec<u8>) -> Vec<u8> {
    let path = std::env::temp_dir().join(format!("bosh-resize-example-{name}"));
    if let Ok(bytes) = std::fs::read(&path) {
        return bytes;
    }
    let bytes = make();
    // Written whole or not at all: one cut short isn't measured later.
    let mut file = tempfile::NamedTempFile::new_in(std::env::temp_dir()).unwrap();
    std::io::Write::write_all(&mut file, &bytes).unwrap();
    file.persist(&path).unwrap();
    bytes
}

/// A 16-bit RGB PNG of `width` by `height`, with an `eXIf` chunk saying to
/// turn it a quarter clockwise.
fn deep_on_its_side(width: u32, height: u32) -> Vec<u8> {
    let mut samples = Vec::with_capacity(width as usize * height as usize * 6);
    for y in 0..height {
        for x in 0..width {
            for v in [x * 16, y * 10, 30_000] {
                samples.extend_from_slice(&((v % 65_536) as u16).to_be_bytes());
            }
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&samples, width, height, ExtendedColorType::Rgb16).unwrap();
    drop(samples);
    // After the signature and IHDR (8 + 25 bytes).
    let exif = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
    let mut typed = b"eXIf".to_vec();
    typed.extend_from_slice(exif);
    chunk.extend_from_slice(&typed);
    chunk.extend_from_slice(&crc32(&typed).to_be_bytes());
    png.splice(33..33, chunk);
    png
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A case's name, how its picture is made, and the widths asked for.
type Case = (&'static str, fn() -> Vec<u8>, &'static [u32]);

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let only = std::env::args().nth(1);
    let resizer = Resizer::uncached();
    let cases: [Case; 5] = [
        ("poster", || photo(2000, 3000), &[300, 600]),
        ("backdrop", || photo(3840, 2160), &[780, 1920]),
        ("card", || photo(780, 1170), metadata::CARD_WIDTHS),
        ("turned", || on_its_side(&photo(6000, 4000)), &[480]),
        ("deep", || deep_on_its_side(6000, 4000), &[480]),
    ];
    for (name, make, asks) in cases {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let bytes = kept(name, make);
        let size = metadata::picture::read(&bytes).map(|(_, w, h)| format!("{w}x{h}")).unwrap_or_default();
        println!("{name}: {size} as stored, {} KB", bytes.len() / 1024);
        for max_width in asks {
            let ask = Ask { max_width: Some(*max_width), quality: Some(90), ..Ask::default() };
            let mut times = Vec::new();
            let mut made = None;
            for _ in 0..5 {
                let started = Instant::now();
                made = Some(resizer.bytes(bytes.clone(), &ask).await.unwrap());
                times.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            let made = made.unwrap();
            let what = if made.variant.is_some() { "made" } else { "as stored" };
            println!("  maxWidth={max_width}: median {:.0} ms, {} KB, {what}", times[2], made.bytes.len() / 1024);
        }
    }
}
