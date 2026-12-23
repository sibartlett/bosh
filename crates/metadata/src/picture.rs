//! What a picture is, by its own bytes rather than what its server says:
//! only JPEG, PNG, WebP and GIF are kept and served (api.md#media-addresses),
//! with their width and height read from their headers. Nothing is decoded.

use std::borrow::Cow;

/// The formats a picture may be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    Gif,
}

impl Format {
    /// The format `bytes` start as; `None` for anything else.
    pub fn of(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else {
            None
        }
    }

    /// Its media type.
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

/// A picture's format, width and height, as its header says; `None` when
/// it isn't one of the [`Format`]s, or its header can't be read.
pub fn read(bytes: &[u8]) -> Option<(Format, u32, u32)> {
    let format = Format::of(bytes)?;
    let (width, height) = match format {
        Format::Jpeg => jpeg(bytes)?,
        Format::Png => png(bytes)?,
        Format::Webp => webp(bytes)?,
        Format::Gif => (u32::from(le16(bytes, 6)?), u32::from(le16(bytes, 8)?)),
    };
    (width > 0 && height > 0).then_some((format, width, height))
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 3)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The first chunk is `IHDR`, with the width and height.
fn png(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// The first frame's header (`SOFn`), found by walking the segments.
fn jpeg(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        // Any number of 0xFF may pad before a marker.
        while *bytes.get(at + 1)? == 0xFF {
            at += 1;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            // Markers without a length.
            0x01 | 0xD0..=0xD7 => at += 2,
            // The image's data, or its end, before any frame header.
            0xD8..=0xDA => return None,
            // Frame headers; C4 (Huffman tables), C8 and CC aren't.
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let height = be16(bytes, at + 5)?;
                let width = be16(bytes, at + 7)?;
                return Some((u32::from(width), u32::from(height)));
            }
            _ => {
                let length = usize::from(be16(bytes, at + 2)?);
                if length < 2 {
                    return None;
                }
                at = at.checked_add(2 + length)?;
            }
        }
    }
}

/// The first chunk says: lossy (`VP8 `), lossless (`VP8L`) or extended
/// (`VP8X`, with the canvas's size).
fn webp(bytes: &[u8]) -> Option<(u32, u32)> {
    let data = 20;
    match bytes.get(12..16)? {
        b"VP8 " => {
            if bytes.get(data + 3..data + 6)? != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let width = le16(bytes, data + 6)? & 0x3FFF;
            let height = le16(bytes, data + 8)? & 0x3FFF;
            Some((u32::from(width), u32::from(height)))
        }
        b"VP8L" => {
            if *bytes.get(data)? != 0x2F {
                return None;
            }
            let bits = le32(bytes, data + 1)?;
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        b"VP8X" => Some((le24(bytes, data + 4)? + 1, le24(bytes, data + 7)? + 1)),
        _ => None,
    }
}

/// The EXIF of a WebP with a header of its own (`VP8X`): its first `EXIF`
/// chunk, if all of it is there.
pub(crate) fn webp_exif(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.get(12..16)? != b"VP8X" {
        return None;
    }
    let size = |at: usize| usize::try_from(le32(bytes, at)?).ok();
    // The file as it says how long it is: what's after isn't the picture's.
    let bytes = &bytes[..bytes.len().min(size(4)?.checked_add(8)?)];
    let mut at = 12;
    loop {
        let (data, length) = (at + 8, size(at + 4)?);
        let end = data.checked_add(length)?;
        if bytes.get(at..at + 4)? == b"EXIF" {
            return bytes.get(data..end);
        }
        // Chunks are padded to an even length.
        at = end.checked_add(length % 2)?;
    }
}

/// Whether a WebP with a header of its own (`VP8X`) has a lossy picture in
/// it larger than that header says, which its decoder would make room for,
/// some 400 MB at most, before it refuses it. Looked for wherever its
/// decoder does: among its chunks, and in the first two of each frame of an
/// animation; a chunk cut short is looked at too.
pub(crate) fn webp_overflows(bytes: &[u8]) -> bool {
    let Some((Format::Webp, width, height)) = read(bytes).filter(|_| bytes.get(12..16) == Some(b"VP8X")) else {
        return false;
    };
    let size = |at: usize| usize::try_from(le32(bytes, at)?).ok();
    // Where the chunk after the one at `at` starts, padded to an even length.
    let next = |at: usize| at.checked_add(8)?.checked_add(size(at + 4)?)?.checked_next_multiple_of(2);
    let larger = |at: usize| {
        let side = |at: usize| Some(u32::from(le16(bytes, at)? & 0x3FFF));
        bytes.get(at..at + 4) == Some(b"VP8 ")
            && (side(at + 14).is_some_and(|w| w > width) || side(at + 16).is_some_and(|h| h > height))
    };
    let mut at = 12;
    while let Some(name) = bytes.get(at..).and_then(|chunk| chunk.get(..4)) {
        if larger(at) {
            return true;
        }
        if name == b"ANMF" {
            let first = at + 24;
            if larger(first) || next(first).is_some_and(larger) {
                return true;
            }
        }
        let Some(after) = next(at) else { break };
        at = after;
    }
    false
}

/// A PNG without its color profile and text, which aren't used, and whose
/// decoder would unpack the one and keep each of the others apart: for a
/// file made for it, hundreds of MB. The rest is as it was, byte for byte.
pub(crate) fn png_without_extras(bytes: &[u8]) -> Cow<'_, [u8]> {
    const EXTRAS: [&[u8]; 4] = [b"iCCP", b"tEXt", b"zTXt", b"iTXt"];
    let mut kept = Vec::new();
    // Up to `from`, it's kept or left out already.
    let (mut from, mut at) = (0, 8);
    while let Some(kind) = bytes.get(at..).and_then(|chunk| chunk.get(4..8)) {
        // Its length, name and checksum aren't counted in its length. One
        // cut short ends the file.
        let end = be32(bytes, at).and_then(|length| at.checked_add(usize::try_from(length).ok()?)?.checked_add(12));
        let Some(end) = end.filter(|end| *end <= bytes.len()) else { break };
        if EXTRAS.contains(&kind) {
            kept.extend_from_slice(&bytes[from..at]);
            from = end;
        }
        at = end;
    }
    if from == 0 {
        return Cow::Borrowed(bytes);
    }
    kept.extend_from_slice(&bytes[from..]);
    Cow::Owned(kept)
}

/// How an extended XMP segment starts, after its marker and length.
pub(crate) const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
/// The most work reading a JPEG's extended XMP may be, as [`slow_jpeg`]
/// counts it: some 50 ms on a desktop. A phone's photo with a depth map in
/// it comes to a hundredth of this.
const XMP_WORK: u64 = 10_000_000;

/// Whether a JPEG's header would hold its decoder for long: it goes through
/// every segment of extended XMP it has read again at each marker after
/// them, minutes in all for a file of 20 MB made for it. Counted over the
/// whole file rather than by walking its segments, so there's no walking
/// them otherwise than the decoder does.
pub(crate) fn slow_jpeg(bytes: &[u8]) -> bool {
    let (mut extended, mut markers) = (0_u64, 0_u64);
    for (at, pair) in bytes.windows(2).enumerate() {
        if pair[0] != 0xFF || matches!(pair[1], 0 | 0xFF) {
            continue;
        }
        markers += 1;
        if pair[1] == 0xE1 && bytes.get(at + 4..).is_some_and(|data| data.starts_with(EXTENDED_XMP)) {
            extended += 1;
        }
    }
    extended.saturating_mul(markers) > XMP_WORK
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A whole RGBA PNG of `w` by `h` `pixels`.
    pub(crate) fn rgba_png(w: u32, h: u32, pixels: &[u8]) -> Vec<u8> {
        use image::ImageEncoder;
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(pixels, w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    /// A PNG header of `width` by `height`.
    pub(crate) fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        png
    }

    /// A JPEG's start: an APP0 segment, then a baseline frame header.
    fn jpeg_of(width: u16, height: u16) -> Vec<u8> {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        jpeg.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        jpeg.extend_from_slice(&[0xFF, 0xFF, 0xC0, 0, 17, 8]);
        jpeg.extend_from_slice(&height.to_be_bytes());
        jpeg.extend_from_slice(&width.to_be_bytes());
        jpeg.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        jpeg
    }

    fn webp_of(chunk: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(chunk);
        webp.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        webp.extend_from_slice(data);
        webp
    }

    #[test]
    fn each_format_is_read_with_its_size() {
        assert_eq!(read(&png_of(780, 1170)), Some((Format::Png, 780, 1170)));
        assert_eq!(read(&jpeg_of(1280, 720)), Some((Format::Jpeg, 1280, 720)));
        assert_eq!(read(b"GIF89a\x10\x00\x20\x00\0\0\0"), Some((Format::Gif, 16, 32)));
        let lossy = [0, 0, 0, 0x9D, 0x01, 0x2A, 0x00, 0x05, 0xD0, 0x02];
        assert_eq!(read(&webp_of(b"VP8 ", &lossy)), Some((Format::Webp, 1280, 720)));
        // 1280 and 720, each less one, in 14 bits.
        let bits: u32 = 1279 | (719 << 14);
        let mut lossless = vec![0x2F];
        lossless.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(read(&webp_of(b"VP8L", &lossless)), Some((Format::Webp, 1280, 720)));
        let extended = [0, 0, 0, 0, 0xFF, 0x04, 0x00, 0xCF, 0x02, 0x00];
        assert_eq!(read(&webp_of(b"VP8X", &extended)), Some((Format::Webp, 1280, 720)));
    }

    #[test]
    fn anything_else_isnt_a_picture() {
        for bad in [
            &b""[..],
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"<html>",
            b"\x89PNG\r\n\x1a\n",
            &[0xFF, 0xD8, 0xFF],
            &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0],
            &[0xFF, 0xD8, 0xFF, 0xDA, 0, 2],
            b"RIFF\0\0\0\0WEBPVP8 ",
            b"GIF89a\0\0",
        ] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        assert_eq!(read(&png_of(0, 10)), None, "no width");
        assert_eq!(Format::of(b"BM\0\0"), None, "a bitmap isn't served");
    }

    #[test]
    fn a_webps_exif_is_its_first_whole_one() {
        let with = |chunks: &[(&[u8; 4], u32, &[u8])]| {
            let mut webp = webp_of(b"VP8X", &[8, 0, 0, 0, 15, 0, 0, 7, 0, 0]);
            for (name, says, data) in chunks {
                webp.extend_from_slice(*name);
                webp.extend_from_slice(&says.to_le_bytes());
                webp.extend_from_slice(data);
            }
            let length = u32::try_from(webp.len() - 8).unwrap();
            webp[4..8].copy_from_slice(&length.to_le_bytes());
            webp
        };
        // The odd chunk before it is padded.
        let mut webp = with(&[(b"ICCP", 3, b"abc\0"), (b"EXIF", 4, b"exif"), (b"EXIF", 5, b"other\0")]);
        assert_eq!(webp_exif(&webp), Some(&b"exif"[..]));
        assert_eq!(webp_exif(&with(&[(b"EXIF", u32::MAX, b"exif")])), None, "it says there's more");
        assert_eq!(webp_exif(&with(&[(b"ICCP", u32::MAX, b"abc"), (b"EXIF", 4, b"exif")])), None);
        assert_eq!(webp_exif(&with(&[])), None);
        // Past where the file says it ends.
        webp[4..8].copy_from_slice(&34_u32.to_le_bytes());
        assert_eq!(webp_exif(&webp), None);
        assert_eq!(webp_exif(&webp_of(b"VP8L", &[0x2F, 0, 0, 0, 0])), None, "no header of its own");
    }

    #[test]
    fn a_webp_whose_picture_is_larger_than_it_says_is_told() {
        let chunk = |name: &[u8; 4], data: &[u8]| {
            let length = u32::try_from(data.len()).unwrap().to_le_bytes();
            [&name[..], &length, data, &[0][..data.len() % 2]].concat()
        };
        let webp = |chunks: &[Vec<u8>]| {
            // 500 by 750.
            [webp_of(b"VP8X", &[0, 0, 0, 0, 0xF3, 1, 0, 0xED, 2, 0]), chunks.concat()].concat()
        };
        let lossy = |width: u16, height: u16| {
            let sides = [width.to_le_bytes(), height.to_le_bytes()].concat();
            chunk(b"VP8 ", &[&[0, 0, 0, 0x9D, 1, 0x2A], &sides[..], &[0; 3]].concat())
        };
        let frame = |chunks: &[Vec<u8>]| chunk(b"ANMF", &[vec![0; 16], chunks.concat()].concat());
        let alpha = chunk(b"ALPH", b"see");
        for (right, wrong) in [(lossy(500, 750), lossy(501, 750)), (lossy(1, 1), lossy(500, 16383))] {
            for [before, after] in [[vec![], vec![]], [alpha.clone(), alpha.clone()]] {
                let of = |picture: &Vec<u8>| [before.clone(), picture.clone(), after.clone()];
                assert!(!webp_overflows(&webp(&of(&right))));
                assert!(webp_overflows(&webp(&of(&wrong))));
                assert!(!webp_overflows(&webp(&[frame(&of(&right)[..2])])));
                assert!(webp_overflows(&webp(&[frame(&of(&wrong)[..2])])));
            }
            // After a frame whose own chunks don't fill it, and cut short.
            let after = webp(&[frame(&[vec![1; 9]]), wrong.clone()]);
            assert!(webp_overflows(&after));
            assert!(webp_overflows(&after[..after.len() - 4]));
        }
        assert!(!webp_overflows(&webp(&[chunk(b"ICCP", &lossy(501, 750))])), "in another chunk");
        assert!(!webp_overflows(&webp_of(b"VP8 ", &lossy(501, 750)[8..])), "no header of its own");
    }

    #[test]
    fn a_png_loses_its_profile_and_text_alone() {
        let png = |chunks: &[(&[u8; 4], &[u8])]| {
            let mut png = b"\x89PNG\r\n\x1A\n".to_vec();
            for (kind, data) in chunks {
                png.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
                png.extend_from_slice(*kind);
                png.extend_from_slice(data);
                png.extend_from_slice(b"sums");
            }
            png
        };
        let plain = png(&[(b"IHDR", &[0; 13]), (b"eXIf", b"exif"), (b"IDAT", b"tEXt iCCP"), (b"IEND", b"")]);
        assert!(matches!(png_without_extras(&plain), Cow::Borrowed(same) if same == plain));
        let extras = png(&[
            (b"IHDR", &[0; 13]),
            (b"iCCP", b"profile"),
            (b"tEXt", b""),
            (b"eXIf", b"exif"),
            (b"IDAT", b"tEXt iCCP"),
            (b"zTXt", b"text"),
            (b"IEND", b""),
            (b"iTXt", b"text"),
        ]);
        assert_eq!(png_without_extras(&extras), plain);
        // One cut short, or that says it's longer than the file, stays.
        for short in [&extras[..extras.len() - 1], &[&plain[..], b"\xFF\xFF\xFF\xFFtEXt"].concat()] {
            let ends = png_without_extras(short);
            assert_eq!(ends[..plain.len()], plain);
            assert!(ends.len() > plain.len());
        }
        assert_eq!(png_without_extras(b"\x89PNG"), &b"\x89PNG"[..]);
    }

    #[test]
    fn a_jpeg_with_a_huge_segment_length_ends_safely() {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF];
        jpeg.extend_from_slice(&[0; 32]);
        assert_eq!(read(&jpeg), None);
    }
}
