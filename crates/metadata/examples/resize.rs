//! How long resizing a large poster and backdrop takes, and (run under
//! `/usr/bin/time -l` or `-v`) the memory it holds at most:
//!
//!   cargo run --release -p metadata --example resize
//!
//! The pictures are made here: a gradient with noise, so they're as large
//! as photographs (a 2000 by 3000 poster of about 2 MB; a 3840 by 2160
//! backdrop of about 3 MB), resized as apps ask most.
#![allow(clippy::disallowed_methods, reason = "measuring the time it takes")]
#![allow(clippy::unwrap_used, reason = "a measurement, not the server")]

use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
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

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let resizer = Resizer::uncached();
    for (name, width, height, asks) in
        [("poster", 2000, 3000, &[300_u32, 600][..]), ("backdrop", 3840, 2160, &[780, 1920][..])]
    {
        let bytes = photo(width, height);
        println!("{name}: {width}x{height}, {} KB", bytes.len() / 1024);
        for max_width in asks {
            let ask = Ask { max_width: Some(*max_width), quality: Some(90), ..Ask::default() };
            let mut times = Vec::new();
            let mut size = 0;
            for _ in 0..5 {
                let started = Instant::now();
                let made = resizer.bytes(bytes.clone(), &ask).await.unwrap();
                times.push(started.elapsed().as_secs_f64() * 1000.0);
                size = made.bytes.len();
            }
            times.sort_by(f64::total_cmp);
            println!("  maxWidth={max_width}: median {:.0} ms, {} KB", times[2], size / 1024);
        }
    }
}
