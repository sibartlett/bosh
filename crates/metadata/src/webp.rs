//! What a lossless WebP's decoder would hold for its code tables.
//!
//! A lossless WebP has five tables for each of up to 65,536 groups. A few
//! bytes of the file can make a table of up to 70 KB, and a single pixel says
//! how many groups there are, so a file of 4 MB can make its decoder hold
//! 1.7 GB. Nothing before the tables says how many there are, or how large.
//! So they're counted first, without being kept: the small pictures before
//! them (transforms, and which group each block uses) are read, and then
//! each table's code lengths. The picture itself isn't.
//!
//! Follows the [lossless
//! format](https://developers.google.com/speed/webp/docs/webp_lossless_bitstream_specification)
//! as `image-webp` reads it, whose tables these are.

use std::sync::LazyLock;

use crate::picture::{le24, le32};

/// The most a decoder may hold for its tables, beside the picture. An
/// ordinary picture's take a few MiB.
pub(crate) const MAX_TABLES: u64 = 64 << 20;
/// The longest side a WebP may have.
const MAX_SIDE: u32 = 16_384;
/// The longest a code may be, in bits.
const LONGEST: usize = 15;
/// Codes up to this long are looked up in one table; longer ones in a tree
/// after it.
const LOOKED_UP: usize = 10;
/// The symbols of a group's first code: greens, then lengths, then the
/// color cache's.
const GREENS: usize = 256;
const LENGTHS: usize = 24;
/// The order the lengths of the code lengths' own code come in.
const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// What the decoder holds for a group beside its tables: five of 56 bytes,
/// in a list that takes three times its size as it grows.
const GROUP: u64 = 5 * 56 * 3;

/// The most bytes the decoder of the WebP `bytes` would hold for code tables,
/// 0 for a lossy one; `None` if they can't be read: nor can the decoder, but
/// for some broken codes it lets by. Past [`MAX_TABLES`] it stops counting.
/// Takes time in step with the file's length and a sixteenth of its pixels,
/// and holds 4 bytes for each of those.
pub(crate) fn tables(bytes: &[u8]) -> Option<u64> {
    if bytes.get(12..16)? != b"VP8X" {
        let first = chunks(bytes, 12).next()?;
        return if first.name == b"VP8L" { lossless(first.data, None) } else { Some(0) };
    }
    // Which chunk is decoded, and at what size, must be found just as the
    // decoder finds it: one it reads and this doesn't is one not counted.
    let side = |at: usize| Some(1 + le24(bytes, at)?);
    let (flags, canvas) = (*bytes.get(20)?, (side(24)?, side(27)?));
    let (animated, alpha) = (flags & 0x02 != 0, flags & 0x10 != 0);
    // The chunks after the header, as far as the file says it goes.
    let start = chunks(bytes, 12).nth(1).map_or(bytes.len(), |chunk| chunk.at);
    let end = start.checked_add(usize::try_from(le32(bytes, 4)?.saturating_sub(12)).ok()?)?;
    let written = || chunks(bytes, start).take_while(|chunk| chunk.at < end);
    let frame = written().find(|chunk| chunk.name == b"ANMF");
    if animated {
        // Its first frame, whose first chunk is its picture or its alpha.
        let at = frame?.at;
        let size = (side(at + 14)?, side(at + 17)?);
        if size.0 > canvas.0 || size.1 > canvas.1 {
            return None;
        }
        let first = chunks(bytes, at + 24).next()?;
        return either(&first, size);
    }
    // A still picture with a frame isn't one anything writes. Its decoder
    // takes chunks from the frame, and not where they are, so what it would
    // hold isn't counted: it's refused.
    if frame.is_some() {
        return Some(u64::MAX);
    }
    let first = |name: &[u8]| written().find(|chunk| chunk.name == name);
    match (first(b"VP8L"), first(b"ALPH")) {
        // Its alpha channel is its own.
        (Some(picture), _) => either(&picture, canvas),
        (None, Some(channel)) if alpha => either(&channel, canvas),
        _ => Some(0),
    }
}

/// A chunk of a WebP.
struct Chunk<'a> {
    /// Where it starts.
    at: usize,
    name: &'a [u8],
    /// Cut short if the file is.
    data: &'a [u8],
}

/// A WebP's chunks from `at`.
fn chunks(bytes: &[u8], mut at: usize) -> impl Iterator<Item = Chunk<'_>> {
    std::iter::from_fn(move || {
        let start = at;
        let data = bytes.get(start.checked_add(8)?..)?;
        let length = usize::try_from(le32(bytes, start + 4)?).ok()?;
        // Padded to an even length.
        at = (start + 8).checked_add(length)?.checked_next_multiple_of(2)?;
        Some(Chunk { at: start, name: &bytes[start..start + 4], data: &data[..length.min(data.len())] })
    })
}

/// The tables of a chunk that may hold a lossless picture, or an alpha
/// channel written as one, of `size`.
fn either(chunk: &Chunk<'_>, size: (u32, u32)) -> Option<u64> {
    match chunk.name {
        b"VP8L" => lossless(chunk.data, Some(size)),
        // Its first byte says how it's written: 1 is as a lossless picture.
        b"ALPH" if chunk.data.first()? & 3 == 1 => Bits { bytes: &chunk.data[1..], at: 0 }.tables(size),
        _ => Some(0),
    }
}

/// The tables of a lossless picture, which must be of `expected`, if that's
/// said: the decoder refuses another before it reads them.
fn lossless(data: &[u8], expected: Option<(u32, u32)>) -> Option<u64> {
    let mut bits = Bits { bytes: data, at: 0 };
    if bits.take(8)? != 0x2F {
        return None;
    }
    let size = (bits.take(14)? + 1, bits.take(14)? + 1);
    if expected.is_some_and(|expected| expected != size) {
        return None;
    }
    // Whether it has an alpha channel, and its version.
    bits.take(4)?;
    bits.tables(size)
}

/// How many blocks of `1 << bits` cover `side`.
fn blocks(side: u32, bits: u32) -> u32 {
    side.div_ceil(1 << bits)
}

/// Reads bits from the lowest of each byte.
struct Bits<'a> {
    bytes: &'a [u8],
    /// How many have been read.
    at: usize,
}

impl Bits<'_> {
    /// The next 25 bits at least; zeros past the end.
    fn peek(&self) -> u32 {
        let from = self.at / 8;
        let next = [0, 1, 2, 3].map(|n| self.bytes.get(from + n).copied().unwrap_or(0));
        u32::from_le_bytes(next) >> (self.at % 8)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.at += count;
        (self.at <= self.bytes.len() * 8).then_some(())
    }

    /// The next `count` bits, at most 25.
    fn take(&mut self, count: usize) -> Option<u32> {
        let value = self.peek() & ((1 << count) - 1);
        self.skip(count)?;
        Some(value)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? == 1)
    }

    /// The tables of the picture of `size` that starts here.
    fn tables(&mut self, (mut width, height): (u32, u32)) -> Option<u64> {
        if width > MAX_SIDE || height > MAX_SIDE {
            return None;
        }
        let mut done = [false; 4];
        while self.flag()? {
            let transform = self.take(2)?;
            if std::mem::replace(done.get_mut(transform as usize)?, true) {
                return None;
            }
            match transform {
                // Predicted, or its colors made alike, by blocks.
                0 | 1 => {
                    let bits = self.take(3)? + 2;
                    self.small(blocks(width, bits), blocks(height, bits))?;
                }
                // Green taken from red and blue: nothing more is written.
                2 => {}
                // A palette. With few colors, a byte holds several pixels.
                _ => {
                    let colors = self.take(8)? + 1;
                    self.small(colors, 1)?;
                    let bits = match colors {
                        ..=2 => 3,
                        3..=4 => 2,
                        5..=16 => 1,
                        _ => 0,
                    };
                    width = blocks(width, bits);
                }
            }
        }
        let cache = self.cache()?;
        let mut groups = 1;
        if self.flag()? {
            let bits = self.take(3)? + 2;
            // Each pixel's red and green name its block's group.
            let named = self.small(blocks(width, bits), blocks(height, bits))?;
            groups += named.into_iter().map(|color| (color >> 8) & 0xFFFF).max()?;
        }
        let mut held = 0;
        for _ in 0..groups {
            held += GROUP + self.group(cache)?.iter().map(Code::held).sum::<u64>();
            if held > MAX_TABLES {
                break;
            }
        }
        Some(held)
    }

    /// The bits of the color cache's index, if there's one.
    fn cache(&mut self) -> Option<Option<u32>> {
        if !self.flag()? {
            return Some(None);
        }
        let bits = self.take(4)?;
        (1..=11).contains(&bits).then_some(Some(bits))
    }

    /// A group's five codes: green (with lengths and the color cache), red,
    /// blue, alpha and distances.
    fn group(&mut self, cache: Option<u32>) -> Option<[Code; 5]> {
        let cached = cache.map_or(0, |bits| 1 << bits);
        let green = self.code(GREENS + LENGTHS + cached)?;
        Some([green, self.code(256)?, self.code(256)?, self.code(256)?, self.code(40)?])
    }

    /// A code of `alphabet` symbols.
    fn code(&mut self, alphabet: usize) -> Option<Code> {
        if self.flag()? {
            // One or two symbols, written as they are.
            let two = self.flag()?;
            let bits = if self.flag()? { 8 } else { 1 };
            let mut symbols = vec![self.symbol(bits, alphabet)?];
            if two {
                symbols.push(self.symbol(8, alphabet)?);
            }
            return Some(Code::of_equals(symbols));
        }
        let mut lengths = [0; ORDER.len()];
        let written = 4 + self.take(4)? as usize;
        for at in ORDER.iter().take(written) {
            lengths[*at] = u8::try_from(self.take(3)?).ok()?;
        }
        let code = Code::new(&lengths)?;
        let mut left = alphabet;
        if self.flag()? {
            let bits = 2 + 2 * self.take(3)? as usize;
            left = 2 + self.take(bits)? as usize;
            if left > alphabet {
                return None;
            }
        }
        let mut lengths = vec![0; alphabet];
        let (mut at, mut last) = (0, 8);
        while at < alphabet && left > 0 {
            left -= 1;
            // A length, or the last one but zero repeated, or zeros.
            let (length, times) = match code.read(self)? {
                16 => (last, 3 + self.take(2)?),
                17 => (0, 3 + self.take(3)?),
                18 => (0, 11 + self.take(7)?),
                length => (u8::try_from(length).ok()?, 1),
            };
            let end = at + times as usize;
            lengths.get_mut(at..end)?.fill(length);
            at = end;
            if length != 0 {
                last = length;
            }
        }
        Code::new(&lengths)
    }

    fn symbol(&mut self, bits: usize, alphabet: usize) -> Option<u16> {
        let symbol = self.take(bits)?;
        ((symbol as usize) < alphabet).then_some(u16::try_from(symbol).ok()?)
    }

    /// One of the small pictures before the tables, as ARGB: written as the
    /// picture itself is, but with one group.
    fn small(&mut self, width: u32, height: u32) -> Option<Vec<u32>> {
        let bits = self.cache()?;
        let [green, red, blue, alpha, distance] = self.group(bits)?;
        let mut cache = vec![0; bits.map_or(0, |bits| 1 << bits)];
        // Where the cache keeps a color.
        let place = |color: u32| bits.map(|bits| (color.wrapping_mul(0x1E35_A7BD) >> (32 - bits)) as usize);
        let all = width as usize * height as usize;
        let mut pixels = Vec::with_capacity(all);
        while pixels.len() < all {
            let symbol = usize::from(green.read(self)?);
            if symbol < GREENS {
                let [r, b, a] = [red.read(self)?, blue.read(self)?, alpha.read(self)?].map(u32::from);
                let color = (a << 24) | (r << 16) | ((symbol as u32) << 8) | b;
                pixels.push(color);
                if let Some(at) = place(color) {
                    *cache.get_mut(at)? = color;
                }
            } else if let Some(cached) = symbol.checked_sub(GREENS + LENGTHS) {
                pixels.push(*cache.get(cached)?);
            } else {
                // Pixels before, copied.
                let length = self.number(symbol - GREENS)?;
                let distance = distance.read(self)?;
                let back = back(self.number(usize::from(distance))?, width);
                let from = pixels.len().checked_sub(back)?;
                if length > all - pixels.len() {
                    return None;
                }
                for at in from..from + length {
                    let color = *pixels.get(at)?;
                    pixels.push(color);
                    // As the decoder does: one repeated isn't cached again.
                    if let Some(at) = place(color).filter(|_| back != 1) {
                        *cache.get_mut(at)? = color;
                    }
                }
            }
        }
        Some(pixels)
    }

    /// A length or a distance, from its symbol and the bits after it.
    fn number(&mut self, symbol: usize) -> Option<usize> {
        if symbol < 4 {
            return Some(symbol + 1);
        }
        let bits = (symbol - 2) / 2;
        Some(((2 + symbol % 2) << bits) + self.take(bits)? as usize + 1)
    }
}

/// How many pixels back a distance is: the first 120 are places near the
/// pixel, the nearest first, in the rows above it and to its left.
fn back(distance: usize, width: u32) -> usize {
    if let Some(far) = distance.checked_sub(NEAR.len()).filter(|far| *far > 0) {
        return far;
    }
    let (left, up) = NEAR[distance - 1];
    usize::try_from(left + up * i64::from(width)).map_or(1, |back| back.max(1))
}

/// The places near a pixel, as how far left and up: up to 7 rows up, 8 to
/// the left and 7 to the right, by distance, then the furthest up, then
/// those to the left.
static NEAR: LazyLock<Vec<(i64, i64)>> = LazyLock::new(|| {
    let mut near: Vec<(i64, i64)> =
        (0..8).flat_map(|up| (-7..=8).map(move |left| (left, up))).filter(|(left, up)| *up > 0 || *left > 0).collect();
    near.sort_by_key(|(left, up)| (left * left + up * up, -up, -left));
    near
});

/// A prefix code: how many symbols have each length, and the symbols by
/// length. One of a single symbol takes no bits, and has no lengths.
struct Code {
    counts: [u32; LONGEST + 1],
    symbols: Vec<u16>,
}

impl Code {
    /// The code whose symbols have these `lengths`, 0 for one not used; `None`
    /// if they leave bits that mean nothing, or two things.
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut counts = [0; LONGEST + 1];
        for length in lengths {
            *counts.get_mut(usize::from(*length))? += 1;
        }
        counts[0] = 0;
        // Where the symbols of each length go.
        let (mut places, mut all) = ([0; LONGEST + 1], 0);
        for (place, count) in places.iter_mut().zip(counts) {
            *place = all;
            all += count as usize;
        }
        let mut symbols = vec![0; all];
        for (symbol, length) in (0..).zip(lengths).filter(|(_, length)| **length > 0) {
            let place = places.get_mut(usize::from(*length))?;
            *symbols.get_mut(*place)? = symbol;
            *place += 1;
        }
        if symbols.len() < 2 {
            return (!symbols.is_empty()).then(|| Self::of_equals(symbols));
        }
        let used = counts.iter().fold(0_u64, |used, count| used * 2 + u64::from(*count));
        (used == 1 << LONGEST).then_some(Self { counts, symbols })
    }

    /// One symbol, or two of a bit each.
    fn of_equals(symbols: Vec<u16>) -> Self {
        let mut counts = [0; LONGEST + 1];
        if symbols.len() == 2 {
            counts[1] = 2;
        }
        Self { counts, symbols }
    }

    /// The symbol `bits` are at.
    fn read(&self, bits: &mut Bits<'_>) -> Option<u16> {
        if let [one] = self.symbols.as_slice() {
            return Some(*one);
        }
        let next = bits.peek();
        // The codes of a length are numbers in a row, after twice the last
        // of those a bit shorter.
        let (mut code, mut first, mut before) = (0, 0, 0);
        for (length, count) in self.counts.iter().enumerate().skip(1) {
            code = code * 2 + ((next >> (length - 1)) & 1);
            first *= 2;
            if code < first + count {
                bits.skip(length)?;
                return self.symbols.get((before + code - first) as usize).copied();
            }
            first += count;
            before += count;
        }
        None
    }

    /// The bytes the decoder holds for it.
    fn held(&self) -> u64 {
        if self.symbols.len() < 2 {
            return 0;
        }
        let longest = self.counts.iter().rposition(|count| *count > 0).unwrap_or(0);
        let in_tree: u32 = self.counts[LOOKED_UP + 1..].iter().sum();
        // 4 bytes for each it looks up, and room for two nodes of 16 for
        // each in the tree. One written as its symbols has three nodes.
        (4 << longest.min(LOOKED_UP)) + 32 * u64::from(in_tree) + 48
    }
}

/// Writes lossless WebPs bit by bit, for tests.
#[cfg(any(test, feature = "test-util"))]
pub(crate) mod written {
    use super::ORDER;

    #[derive(Default)]
    pub(crate) struct Written {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Written {
        /// The start of a picture of `width` by `height`.
        pub(crate) fn picture(width: u32, height: u32) -> Self {
            let mut written = Self::default();
            for (value, bits) in [(0x2F, 8), (width - 1, 14), (height - 1, 14), (0, 4)] {
                written.put(value, bits);
            }
            written
        }

        pub(crate) fn put(&mut self, value: u32, bits: u32) -> &mut Self {
            for bit in 0..bits {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                if let Some(last) = self.bytes.last_mut() {
                    *last |= u8::from((value >> bit) & 1 == 1) << (self.bits % 8);
                }
                self.bits += 1;
            }
            self
        }

        /// A code of one symbol.
        pub(crate) fn one(&mut self, symbol: u32) -> &mut Self {
            self.put(0b101, 3).put(symbol, 8)
        }

        /// The lengths of the code that code lengths are written in: `length`
        /// of each.
        pub(crate) fn lengths(&mut self, length: impl Fn(usize) -> u32) -> &mut Self {
            self.put(0, 1).put(15, 4);
            for symbol in ORDER {
                self.put(length(symbol), 3);
            }
            self
        }

        /// A code of 16 symbols, of lengths 1 to 14 and two of 15: 17 bytes
        /// that make its decoder hold 4 KB.
        pub(crate) fn long(&mut self) -> &mut Self {
            self.lengths(|symbol| if symbol == 1 { 3 } else { u32::from((2..=15).contains(&symbol)) * 4 });
            // 16 lengths follow.
            self.put(1, 1).put(1, 3).put(14, 4);
            self.put(0, 3);
            for length in (2_u32..=15).chain([15]) {
                // A code's bits come highest first.
                self.put((length << 28).reverse_bits(), 4);
            }
            self
        }

        /// A code of 2,048 symbols of 11 bits each: 138 bytes that make its
        /// decoder hold 70 KB. For green, beside a color cache of 11 bits.
        pub(crate) fn wide(&mut self) -> &mut Self {
            self.lengths(|symbol| u32::from(symbol == 11 || symbol == 16));
            // 343 lengths follow: 11 twice, then the last repeated 6 times.
            self.put(1, 1).put(4, 3).put(341, 10).put(0, 2);
            for _ in 0..341 {
                self.put(0b111, 3);
            }
            self
        }

        /// The chunk `name` of what's written.
        pub(crate) fn chunk(&self, name: &[u8; 4]) -> Vec<u8> {
            chunk(name, &self.bytes)
        }
    }

    pub(crate) fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let length = u32::try_from(data.len()).unwrap_or(u32::MAX).to_le_bytes();
        [&name[..], &length, data, &[0][..data.len() % 2]].concat()
    }

    /// A WebP of `chunks`.
    pub(crate) fn webp(chunks: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"RIFF", &[b"WEBP".to_vec(), chunks.concat()].concat())
    }

    /// What follows a lossless picture's size, whose decoder would hold
    /// `groups` times 87 KB. Cut short after its tables.
    pub(crate) fn tables(mut picture: Written, groups: u32) -> Written {
        // No transforms, a color cache of 11 bits, and groups for blocks of
        // 512, each naming the last.
        picture.put(0, 1).put(1, 1).put(11, 4).put(1, 1).put(7, 3).put(0, 1);
        picture.one((groups - 1) & 0xFF).one((groups - 1) >> 8).one(0).one(0).one(0);
        for _ in 0..groups {
            picture.wide().long().long().long().long();
        }
        picture
    }

    /// A lossless WebP of 500 by 750 with [`tables`].
    pub(crate) fn with_tables(groups: u32) -> Vec<u8> {
        webp(&[tables(Written::picture(500, 750), groups).chunk(b"VP8L")])
    }
}

#[cfg(test)]
mod tests {
    use super::written::{Written, chunk, tables as put_tables, webp, with_tables};
    use super::*;

    /// Written by `cwebp`: with blocks predicted, colors made alike and
    /// several groups; and with a palette of 25 colors.
    const REAL: [&[u8]; 2] =
        [include_bytes!("../tests/fixtures/lossless.webp"), include_bytes!("../tests/fixtures/lossless-palette.webp")];

    /// A VP8X header for `width` by `height`, with an alpha channel.
    fn header(flags: u8, width: u32, height: u32) -> Vec<u8> {
        let side = |side: u32| (side - 1).to_le_bytes()[..3].to_vec();
        chunk(b"VP8X", &[vec![flags, 0, 0, 0], side(width), side(height)].concat())
    }

    /// Numbers below the one given, the same each time.
    fn random() -> impl FnMut(usize) -> usize {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
        }
    }

    #[test]
    fn ordinary_pictures_have_few_tables() {
        for real in REAL {
            let held = tables(real).expect("it's read");
            assert!((GROUP..100_000).contains(&held), "{held}");
            assert!(image::load_from_memory(real).is_ok());
        }
        assert_eq!(tables(&webp(&[chunk(b"VP8 ", &[0; 30])])), Some(0), "lossy");
    }

    #[test]
    fn tables_are_counted_as_their_decoder_makes_them() {
        // 4 KB and a tree for 2,048 symbols; four of 4 KB with one for 5.
        let group = GROUP + (4096 + 2048 * 32 + 48) + 4 * (4096 + 6 * 32 + 48);
        assert_eq!(tables(&with_tables(3)), Some(3 * group));
        // No further than it needs to.
        assert_eq!(tables(&with_tables(1000)), Some((MAX_TABLES / group + 1) * group));
    }

    #[test]
    fn a_picture_is_read_up_to_its_tables() {
        // Which of three groups each block of 4 pixels uses: 6 by 1.
        let mut picture = Written::picture(24, 4);
        picture.put(0, 1).put(0, 1).put(1, 1).put(0, 3);
        // A color cache of 2, and green's code: 1, 2, 256 (a length of 1)
        // and 280 (the cache's first), of 2 bits each. As 8 lengths, with
        // the zeros between them in runs.
        picture.put(1, 1).put(1, 4);
        picture.lengths(|symbol| [(2, 1), (0, 2), (18, 2)].iter().find(|(s, _)| *s == symbol).map_or(0, |s| s.1));
        picture.put(1, 1).put(1, 3).put(6, 4);
        let (two, zero, zeros) = ((0, 1), (0b01, 2), (0b11, 2));
        for (code, bits) in [zero, two, two, zeros, (127, 7), zeros, (104, 7), two, zeros, (12, 7), two] {
            picture.put(code, bits);
        }
        // Red, blue and alpha 0, and distances from 97, with 5 bits more.
        picture.one(0).one(0).one(0).one(13);
        // Group 1, it again from the cache, 2, 1 copied from two back (122),
        // it again from the cache, and 2.
        for (code, bits) in [(0b00, 2), (0b11, 2), (0b10, 2), (0b01, 2), (25, 5), (0b11, 2), (0b10, 2)] {
            picture.put(code, bits);
        }
        for green in [10, 20, 30] {
            picture.one(green).one(0).one(0).one(255).one(0);
        }
        let picture = webp(&[picture.chunk(b"VP8L")]);
        assert_eq!(tables(&picture), Some(3 * GROUP));
        let decoded = image::load_from_memory(&picture).expect("as its decoder reads it").into_rgb8();
        let greens: Vec<u8> = (0..6).filter_map(|block| decoded.get_pixel(block * 4, 0).0.get(1).copied()).collect();
        assert_eq!(greens, [20, 20, 30, 20, 20, 30]);
    }

    #[test]
    fn a_lossless_picture_is_found_wherever_its_decoder_looks() {
        let picture = || Written::picture(500, 750);
        let held = tables(&with_tables(3)).expect("it's read");
        let lossless = put_tables(picture(), 3).chunk(b"VP8L");
        let mut alpha = Written::default();
        alpha.put(1, 8);
        let alpha = put_tables(alpha, 3).chunk(b"ALPH");
        let lossy = chunk(b"VP8 ", &[0; 11]);
        let frame = |chunks: &[&[u8]]| {
            let sizes = [&[0; 6][..], &499_u32.to_le_bytes()[..3], &749_u32.to_le_bytes()[..3], &[0; 4]].concat();
            chunk(b"ANMF", &[sizes, chunks.concat()].concat())
        };
        let still = header(0x10, 500, 750);
        let animated = header(0x12, 500, 750);
        for (chunks, why) in [
            (vec![still.clone(), lossless.clone()], "still"),
            (vec![still.clone(), chunk(b"ICCP", b"odd"), alpha.clone(), lossy.clone()], "its alpha"),
            (vec![animated.clone(), chunk(b"ANIM", &[0; 6]), frame(&[&lossless])], "a frame"),
            (vec![animated.clone(), frame(&[&alpha, &lossy])], "a frame's alpha"),
            (vec![still.clone(), lossless.clone(), chunk(b"ALPH", &[1])], "a picture beside alpha that isn't read"),
        ] {
            assert_eq!(tables(&webp(&chunks)), Some(held), "{why}");
        }
        for (chunks, why) in [
            (vec![still.clone(), lossy.clone()], "lossy"),
            (vec![header(0, 500, 750), alpha, lossy.clone()], "alpha the header says isn't there"),
            (vec![still.clone(), chunk(b"ALPH", &[0; 9]), lossy.clone()], "alpha written as it is"),
            (vec![animated, frame(&[&lossy]), frame(&[&lossless])], "only the first frame is decoded"),
        ] {
            assert_eq!(tables(&webp(&chunks)), Some(0), "{why}");
        }
        assert_eq!(tables(&webp(&[header(0, 499, 750), lossless.clone()])), None, "larger than it says");
        assert_eq!(tables(&webp(&[header(2, 499, 750), frame(&[&lossless])])), None, "a frame larger than all of it");
        assert_eq!(tables(&webp(&[still, lossy.clone(), frame(&[&lossy])])), Some(u64::MAX), "still, with a frame");
    }

    /// 8 by 8, of `groups` groups, all of one color: `value` its green.
    fn plain(mut picture: Written, groups: u32, value: u32) -> Written {
        picture.put(0, 1).put(0, 1).put(1, 1).put(0, 3).put(0, 1);
        picture.one(groups - 1).one(0).one(0).one(0).one(0);
        for _ in 0..groups {
            picture.one(value).one(0).one(0).one(255).one(0);
        }
        picture
    }

    #[test]
    fn the_picture_counted_is_the_one_its_decoder_reads() {
        // Written by `cwebp`: 8 by 8, gray.
        const LOSSY: [u8; 24] = [
            0x50, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x08, 0x00, 0x08, 0x00, 0x07, 0x40, 0x96, 0x25, 0xa4, 0x00, 0x04, 0x74,
            0x00, 0x00, 0xe4, 0x40, 0x00, 0x00,
        ];
        let lossy = chunk(b"VP8 ", &LOSSY);
        let picture = |groups| plain(Written::picture(8, 8), groups, groups).chunk(b"VP8L");
        let channel = |groups| {
            let mut alpha = Written::default();
            alpha.put(1, 8);
            plain(alpha, groups, groups).chunk(b"ALPH")
        };
        let mut below = random();
        // As many groups as the green or the alpha they make.
        let (mut groups, mut seen, mut refused) = (0, [0; 4], 0);
        for case in 0..20_000 {
            let mut some = |most: usize, below: &mut dyn FnMut(usize) -> usize| {
                let chunks = (0..below(most)).map(|_| {
                    groups = groups % 99 + 1;
                    match below(5) {
                        0 => picture(groups),
                        1 => channel(groups),
                        2 | 3 => lossy.clone(),
                        _ => chunk(b"odd ", &[0; 3]),
                    }
                });
                chunks.collect::<Vec<_>>()
            };
            let mut parts = some(4, &mut below);
            let frames = below(3);
            for _ in 0..frames {
                // In place of what was there, not blended with it.
                let side = 7 - u8::from(below(8) == 0);
                let start = [&[0; 6][..], &[side, 0, 0, 7, 0, 0], &[0, 0, 0, 2]].concat();
                let mut frame = chunk(b"ANMF", &[start, some(4, &mut below).concat()].concat());
                if below(4) == 0 {
                    frame[4] = u8::try_from(24 + below(40)).unwrap_or(0);
                }
                parts.insert(below(parts.len() + 1), frame);
            }
            parts.insert(below(parts.len() + 1), chunk(b"ANIM", &[0; 6]));
            let flags = [0, 0x10, 0x02, 0x12][below(4)];
            let mut file = webp(&[header(flags, 8, 8), parts.concat()]);
            if below(4) == 0 {
                // It says it ends before it does.
                let length = u32::try_from(below(file.len())).unwrap_or(0);
                file[4..8].copy_from_slice(&length.to_le_bytes());
            }
            // Its decoder panics at a frame whose alpha is of another size.
            let Some(Ok(decoded)) = crate::resize::caught(|| image::load_from_memory(&file)) else { continue };
            let [_, green, blue, alpha] = decoded.into_rgba8().get_pixel(0, 0).0;
            let (made, how) = match (green, blue, alpha) {
                (green, 0, 255) => (green, 0),
                (_, _, 255) => (0, 1),
                (_, _, alpha) => (alpha, 2),
            };
            let counted = tables(&file);
            if flags & 2 == 0 && frames > 0 && counted == Some(u64::MAX) {
                refused += 1;
                continue;
            }
            // An animation's alpha is read even if it says it has none, and
            // left out: it can't be told here.
            if flags == 2 && how == 1 {
                continue;
            }
            seen[how + usize::from(flags & 2 != 0 && how == 0) * 3] += 1;
            assert_eq!(counted, Some(u64::from(made) * GROUP), "case {case}: {}", file.escape_ascii());
        }
        assert!(seen.iter().chain([&refused]).all(|seen| *seen > 100), "{seen:?} {refused}");
    }

    #[test]
    fn whatever_its_decoder_reads_is_counted() {
        let mut below = random();
        let mut decoded = 0;
        for case in 0..3000 {
            let mut changed = REAL[case % 2].to_vec();
            for _ in 0..=below(3) {
                // Its first bytes most of all: they say how the rest is read.
                let within = if below(4) == 0 { changed.len() } else { 150.min(changed.len()) };
                let at = 25 + below(within - 25);
                changed[at] ^= 1 << below(8);
            }
            if below(8) == 0 {
                changed.truncate(below(changed.len()));
            }
            let counted = tables(&changed);
            if image::load_from_memory(&changed).is_ok() {
                decoded += 1;
                assert!(counted.is_some(), "case {case}: {}", changed.escape_ascii());
            }
        }
        assert!(decoded > 200, "{decoded}");
        for _ in 0..2000 {
            let random: Vec<u8> = (0..below(200)).map(|_| u8::try_from(below(256)).unwrap_or(0)).collect();
            tables(&random);
            tables(&webp(&[chunk(b"VP8L", &[&[0x2F, 99, 0, 0, 0], &random[..]].concat())]));
        }
        for end in 0..REAL[0].len() {
            tables(&REAL[0][..end]);
        }
    }
}
