//! Pictures beside a movie's files (scanning.md#sidecars), its local
//! artwork (catalog.md#artwork): by name, beside the file or its stack,
//! else in a folder that holds one movie. An episode's are its own thumb
//! beside it, and its season's and show's in their folders, which it
//! carries for them as `season.poster`, `show.backdrop` and so on. A picture is read when it comes
//! or changes, checked to be one by its own bytes, and stored in the blob
//! store; what was read is kept in the file's `sidecars`. A poster's or an
//! episode's still's card copies are made as it's stored
//! (catalog.md#artwork).

use std::collections::{HashMap, HashSet};

use catalog::ArtworkSidecar;
use futures_util::StreamExt;
use metadata::Blobs;
use metadata::picture::Format;
use sources_api::{Entry, Source, SourceError};

use crate::kinds::Kind;
use crate::names::{self, fold_file};
use crate::{episodes, subtitles};

/// Picture files read, in lower case.
pub const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// How pictures are read now: a sidecar read by an older reading is read
/// again at the next scan. 1 turns sizes as the EXIF says.
pub const READER: i64 = 1;

/// How big a picture may be; one bigger isn't read.
const AT_MOST: u64 = metadata::artwork::PICTURE_AT_MOST as u64;

/// Names beside a video, after its name or its stack's, by kind, the
/// first found first: `Heat (1995)-fanart.jpg`; `Heat (1995).jpg` is its
/// poster.
const BESIDE: &[(&str, &[&str])] = &[
    ("poster", &["-poster", ""]),
    ("backdrop", &["-fanart", "-backdrop"]),
    ("logo", &["-logo", "-clearlogo"]),
    ("banner", &["-banner"]),
    ("disc", &["-disc", "-discart"]),
    ("thumb", &["-landscape"]),
];

/// Names in a folder that holds one movie, by kind.
const IN_FOLDER: &[(&str, &[&str])] = &[
    ("poster", &["poster", "folder", "cover"]),
    ("backdrop", &["fanart", "backdrop"]),
    ("logo", &["logo", "clearlogo"]),
    ("banner", &["banner"]),
    ("disc", &["disc", "discart"]),
    ("thumb", &["landscape"]),
];

/// Names beside an episode, after its name or its stack's, by kind.
const EPISODE_BESIDE: &[(&str, &[&str])] = &[("thumb", &["-thumb", ""])];

/// Names in a show's folder, by kind: its show's.
const SHOW_IN_FOLDER: &[(&str, &[&str])] = &[
    ("show.poster", &["poster", "folder", "show"]),
    ("show.backdrop", &["fanart", "backdrop"]),
    ("show.logo", &["logo", "clearlogo"]),
    ("show.banner", &["banner"]),
    ("show.thumb", &["landscape"]),
];

/// Names in a show's folder after a season's (`season01`,
/// `season-specials`), by kind: `season01-poster.jpg`, `season01.jpg`.
const SEASON_IN_SHOW: &[(&str, &[&str])] = &[
    ("season.poster", &["-poster", ""]),
    ("season.backdrop", &["-fanart", "-backdrop"]),
    ("season.banner", &["-banner"]),
    ("season.thumb", &["-landscape"]),
];

/// Names in a season's own folder, by kind.
const SEASON_IN_FOLDER: &[(&str, &[&str])] = &[
    ("season.poster", &["poster", "folder"]),
    ("season.backdrop", &["fanart", "backdrop"]),
    ("season.banner", &["banner"]),
    ("season.thumb", &["landscape"]),
];

/// A location's picture files, by their paths without their extensions as
/// [`crate::names::fold_file`] makes them, the folders that hold one movie,
/// and how names are read.
pub struct Listed<'a> {
    pub by_stem: &'a HashMap<String, Vec<Entry>>,
    pub one_movie: &'a HashSet<&'a str>,
    pub(crate) kind: Kind,
    pub(crate) max_year: i32,
}

/// The pictures a video at `path` may take, by kind, in the order they're
/// tried: beside it, then beside its stack (`Heat-fanart.jpg` for
/// `Heat - cd1.mkv`), then in its folder when that holds one movie, below
/// the location's root. The first that's a picture is taken. Files' names
/// are compared as [`crate::names::fold`] makes them, the one written the
/// same first, then by extension in [`EXTENSIONS`]' order; folders' as
/// they're written.
pub fn pictures_for<'a>(listed: &Listed<'a>, path: &str) -> Vec<(&'static str, Vec<&'a Entry>)> {
    if listed.by_stem.is_empty() {
        return Vec::new();
    }
    if listed.kind == Kind::Shows {
        return episode_pictures(listed, path);
    }
    let (folder, _) = subtitles::split(path);
    let one_movie = !folder.is_empty() && listed.one_movie.contains(folder);
    let mut found = Vec::new();
    for (kind, suffixes) in BESIDE {
        let mut tried: Vec<&Entry> = Vec::new();
        let folder_names = IN_FOLDER.iter().find(|(k, _)| k == kind).map(|(_, names)| *names).unwrap_or_default();
        let in_one = folder_names.iter().filter(|_| one_movie).flat_map(|name| named(listed, folder, name));
        for entry in beside(listed, path, suffixes).into_iter().chain(in_one) {
            if !tried.iter().any(|t| t.path == entry.path) {
                tried.push(entry);
            }
        }
        if !tried.is_empty() {
            found.push((*kind, tried));
        }
    }
    found
}

/// The entries beside the video at `path` called its name and one of
/// `suffixes`, in their order, then its stack's name where that's another.
fn beside<'a>(listed: &Listed<'a>, path: &str, suffixes: &[&str]) -> Vec<&'a Entry> {
    let (folder, file) = subtitles::split(path);
    let mut names = vec![subtitles::stem(file), listed.kind.stack_stem(path)];
    names.dedup();
    let names = names.iter().flat_map(|name| suffixes.iter().map(move |suffix| format!("{name}{suffix}")));
    names.flat_map(|name| named(listed, folder, &name)).collect()
}

/// The entries in `folder` called `name`, without their extensions, in any
/// case: the same case first, then by extension in [`EXTENSIONS`]' order.
fn named<'a>(listed: &Listed<'a>, folder: &str, name: &str) -> Vec<&'a Entry> {
    let wanted = subtitles::join(folder, name);
    let rank = |e: &Entry| {
        let ext = e.path.as_str().rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
        let unlike = names::unlike(subtitles::stem(e.path.as_str()), &wanted);
        (unlike, EXTENSIONS.iter().position(|e| *e == ext), e.path.as_str().to_owned())
    };
    let mut found: Vec<&Entry> = listed.by_stem.get(&fold_file(&wanted)).into_iter().flatten().collect();
    found.sort_by_key(|e| rank(e));
    found
}

/// The pictures an episode at `path` may take, by kind: its thumb beside
/// it or its stack (`<name>-thumb.jpg`, or `<name>.jpg`); its season's in
/// its show's folder (`season01-poster.jpg`, `season-specials-poster.jpg`)
/// else in its season's folder (`poster.jpg`); its show's in its show's
/// folder (`poster.jpg`, `fanart.jpg`).
fn episode_pictures<'a>(listed: &Listed<'a>, path: &str) -> Vec<(&'static str, Vec<&'a Entry>)> {
    let (folder, _) = subtitles::split(path);
    let name = episodes::parse_episode(path, listed.max_year);
    let mut found: Vec<(&'static str, Vec<&'a Entry>)> = Vec::new();
    let mut add = |kind: &'static str, entries: Vec<&'a Entry>| {
        let mut tried: Vec<&Entry> = Vec::new();
        for entry in entries {
            if !tried.iter().any(|t| t.path == entry.path) {
                tried.push(entry);
            }
        }
        if !tried.is_empty() {
            found.push((kind, tried));
        }
    };
    for (kind, suffixes) in EPISODE_BESIDE {
        add(kind, beside(listed, path, suffixes));
    }
    // Pictures in the root are no show's: a flat folder of episodes has
    // no folder of its own to hold them.
    if name.show_folder.is_empty() {
        return found;
    }
    let show = name.show_folder.as_str();
    let in_season_folder = folder != show;
    let season = name.season.or_else(|| folder.rsplit('/').next().and_then(episodes::season_folder));
    let season_names: Vec<String> = match season {
        Some(0) => vec!["season-specials".into(), "season00".into(), "season0".into()],
        Some(n) => vec![format!("season{n:02}"), format!("season{n}")],
        None => Vec::new(),
    };
    for ((kind, suffixes), (_, folder_names)) in SEASON_IN_SHOW.iter().zip(SEASON_IN_FOLDER) {
        let in_show = season_names
            .iter()
            .flat_map(|season| suffixes.iter().map(move |suffix| format!("{season}{suffix}")))
            .flat_map(|name| named(listed, show, &name));
        let own = folder_names.iter().filter(|_| in_season_folder).flat_map(|name| named(listed, folder, name));
        add(kind, in_show.chain(own).collect());
    }
    for (kind, names) in SHOW_IN_FOLDER {
        add(kind, names.iter().flat_map(|name| named(listed, show, name)).collect());
    }
    found
}

/// Whether `had` is the picture `entry` as last read: the file hasn't
/// changed since.
pub fn same(had: &ArtworkSidecar, entry: &Entry) -> bool {
    had.path == entry.path.as_str()
        && had.size == size_of(entry)
        && had.modified == entry.modified
        && had.version == entry.version
}

/// Whether what was read of `entry` stands: the file hasn't changed, and
/// it was read as pictures are read now ([`READER`]).
pub fn current(had: &ArtworkSidecar, entry: &Entry) -> bool {
    same(had, entry) && had.reader >= READER
}

fn size_of(entry: &Entry) -> i64 {
    i64::try_from(entry.size).unwrap_or(i64::MAX)
}

/// The pictures read in a scan, by path: discs of a stack, and the movies
/// of a folder, share them.
#[derive(Default)]
pub struct Pictures {
    read: HashMap<String, Option<ArtworkSidecar>>,
}

impl Pictures {
    /// `entry` read as a picture of `kind`: stored in `blobs` when it's a
    /// JPEG, PNG or WebP no bigger than [`AT_MOST`], else kept without a
    /// hash, so it isn't read again until it changes. `None` when it can't
    /// be read or stored: it's tried again at the next scan.
    pub async fn read(
        &mut self,
        source: &dyn Source,
        blobs: &Blobs,
        kind: &str,
        entry: &Entry,
    ) -> Option<ArtworkSidecar> {
        let key = entry.path.as_str().to_owned();
        if !self.read.contains_key(&key) {
            let read = match read_picture(source, blobs, entry).await {
                Ok(read) => {
                    // A poster's or an episode's still's card copies are made
                    // beside the scan, as a fetched one's are.
                    if let (Some(hash), Some(width), Some(height)) = (&read.hash, read.width, read.height)
                        && (kind == "thumb" || kind.ends_with("poster"))
                        && let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height))
                    {
                        blobs.prepare(hash, width, height, metadata::CARD_WIDTHS);
                    }
                    Some(read)
                }
                Err(err) => {
                    tracing::warn!(path = %entry.path, "a picture can't be read: {err}");
                    None
                }
            };
            self.read.insert(key.clone(), read);
        }
        let read = self.read.get(&key).cloned().flatten()?;
        Some(ArtworkSidecar { kind: kind.to_owned(), ..read })
    }
}

#[derive(Debug, thiserror::Error)]
enum ReadError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error("it can't be stored: {0}")]
    Store(#[from] std::io::Error),
}

async fn read_picture(source: &dyn Source, blobs: &Blobs, entry: &Entry) -> Result<ArtworkSidecar, ReadError> {
    let mut sidecar = ArtworkSidecar {
        path: entry.path.as_str().to_owned(),
        size: size_of(entry),
        modified: entry.modified,
        version: entry.version.clone(),
        reader: READER,
        ..ArtworkSidecar::default()
    };
    let mut bytes = Vec::new();
    if entry.size <= AT_MOST {
        // One more byte than allowed tells a file that has grown since.
        let mut stream = source.read(&entry.path, Some(0..AT_MOST + 1)).await?;
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk?);
            if bytes.len() as u64 > AT_MOST {
                break;
            }
        }
    }
    if entry.size > AT_MOST || bytes.len() as u64 > AT_MOST {
        tracing::debug!(path = %entry.path, size = entry.size, "a picture is too big to read");
        return Ok(sidecar);
    }
    // Its headers read off the async threads: the EXIF's reader copies it.
    let (bytes, seen) = tokio::task::spawn_blocking(move || {
        let seen = metadata::resize::seen(&bytes);
        (bytes, seen)
    })
    .await
    .map_err(|err| ReadError::from(std::io::Error::other(err)))?;
    match seen {
        Some((Format::Jpeg | Format::Png | Format::Webp, width, height)) => {
            sidecar.width = Some(i64::from(width));
            sidecar.height = Some(i64::from(height));
            sidecar.hash = Some(blobs.put(bytes).await?);
        }
        _ => tracing::debug!(path = %entry.path, "a file named as a picture isn't one"),
    }
    Ok(sidecar)
}

/// What's done about a blob found missing as it's served
/// ([`metadata::blobs::Repair`], ops.md#restoring): the pictures that refer
/// to it are fetched again, a provider's chosen meanwhile, and those beside
/// files read again by a scan of their locations.
pub struct BlobRepair {
    catalog: catalog::Catalog,
    jobs: jobs::Jobs,
}

impl BlobRepair {
    pub fn new(catalog: catalog::Catalog, jobs: jobs::Jobs) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self { catalog, jobs })
    }
}

impl metadata::blobs::Repair for BlobRepair {
    fn missing<'a>(&'a self, hash: &'a str) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            let missing = match self.catalog.blob_missing(hash).await {
                Ok(missing) => missing,
                Err(err) => {
                    tracing::error!(hash, "a missing blob can't be recorded: {err}");
                    return false;
                }
            };
            // Queued now to be quick; should that fail, the schedules
            // catch up: pictures not fetched are looked for every few
            // minutes, and the catalog made the locations' walks due.
            if missing.works > 0
                && let Err(err) = metadata::artwork::queue(&self.jobs, jobs::Class::New).await
            {
                tracing::warn!("fetching pictures can't be queued: {err}");
            }
            if let Err(err) = crate::queue(&self.jobs, &missing.to_scan, jobs::Class::New).await {
                tracing::warn!("scans can't be queued: {err}");
            }
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use image::{ExtendedColorType, ImageEncoder as _};
    use sources_api::{EntryKind, SourcePath};

    use super::*;

    fn entry(path: &str) -> Entry {
        let path = SourcePath::new(path).unwrap();
        Entry { path, kind: EntryKind::File, size: 10, modified: None, version: None, drive: None }
    }

    /// Every picture `video` may take of those at `pictures`, by kind.
    fn tried(kind: Kind, pictures: &[&str], one_movie: &[&str], video: &str) -> Vec<(&'static str, Vec<String>)> {
        let mut by_stem: HashMap<String, Vec<Entry>> = HashMap::new();
        for path in pictures {
            let stem = fold_file(path.rsplit_once('.').unwrap().0);
            by_stem.entry(stem).or_default().push(entry(path));
        }
        let one_movie = one_movie.iter().copied().collect();
        let listed = Listed { by_stem: &by_stem, one_movie: &one_movie, kind, max_year: 2028 };
        let path = |e: &Entry| e.path.as_str().to_owned();
        pictures_for(&listed, video)
            .into_iter()
            .map(|(kind, tried)| (kind, tried.into_iter().map(path).collect()))
            .collect()
    }

    /// The first of each kind a movie may take.
    fn taken(pictures: &[&str], one_movie: &[&str], video: &str) -> Vec<(&'static str, String)> {
        let tried = tried(Kind::Movies, pictures, one_movie, video);
        tried.into_iter().map(|(kind, mut tried)| (kind, tried.remove(0))).collect()
    }

    /// EXIF turning a picture a quarter clockwise.
    const EXIF: &[u8] = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    /// The size of the pictures made here.
    const SIZE: (u32, u32) = (16, 12);

    fn pixels(channels: u32) -> Vec<u8> {
        (0..SIZE.0 * SIZE.1 * channels).map(|n| (n * 37 % 251) as u8).collect()
    }

    /// A PNG with EXIF and a color profile.
    fn png(profile: Vec<u8>) -> Vec<u8> {
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder.set_icc_profile(profile).unwrap();
        encoder.set_exif_metadata(EXIF.to_vec()).unwrap();
        encoder.write_image(&pixels(4), SIZE.0, SIZE.1, ExtendedColorType::Rgba8).unwrap();
        png
    }

    /// A JPEG with EXIF, and extended XMP in `parts`.
    fn jpeg(parts: usize) -> Vec<u8> {
        let mut jpeg = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new(&mut jpeg);
        encoder.write_image(&pixels(3), SIZE.0, SIZE.1, ExtendedColorType::Rgb8).unwrap();
        let segment = |data: &[u8]| {
            let length = u16::try_from(data.len() + 2).unwrap().to_be_bytes();
            [&[0xFF, 0xE1], &length[..], data].concat()
        };
        // How long it all is, where this part starts (more than there is, so
        // it's never whole), and the part.
        let part = [&b"http://ns.adobe.com/xmp/extension/\0"[..], &[b'a'; 32], &[0xFF; 8], b"x"].concat();
        let exif = [b"Exif\0\0", EXIF].concat();
        jpeg.splice(2..2, [segment(&part).repeat(parts), segment(&exif)].concat());
        jpeg
    }

    fn webp() -> Vec<u8> {
        let mut webp = Vec::new();
        let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut webp);
        encoder.write_image(&pixels(4), SIZE.0, SIZE.1, ExtendedColorType::Rgba8).unwrap();
        webp
    }

    /// A WebP with a header of its own, and EXIF after the picture that says
    /// it's `length` long.
    fn extended_webp(length: usize) -> Vec<u8> {
        let mut extended = b"RIFF\0\0\0\0WEBPVP8X\x0A\0\0\0\x18\0\0\0\x0F\0\0\x0B\0\0".to_vec();
        extended.extend_from_slice(&webp()[12..]);
        extended.extend_from_slice(b"EXIF");
        extended.extend_from_slice(&u32::try_from(length).unwrap().to_le_bytes());
        extended.extend_from_slice(EXIF);
        let length = u32::try_from(extended.len() - 8).unwrap();
        extended[4..8].copy_from_slice(&length.to_le_bytes());
        extended
    }

    fn gif() -> Vec<u8> {
        let mut gif = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        encoder.encode(&pixels(4), SIZE.0, SIZE.1, ExtendedColorType::Rgba8).unwrap();
        drop(encoder);
        gif
    }

    /// What reading a header may hold: a few times the picture's own bytes.
    fn header_limit(picture: &crate::fuzz::Bytes) -> usize {
        picture.0.len() * 8 + (1 << 20)
    }

    #[test]
    fn a_pictures_header_is_read_within_bounds() {
        let whole = [png(vec![7; 3000]), jpeg(1), webp(), extended_webp(EXIF.len()), gif()];
        let seen = whole.each_ref().map(|picture| metadata::resize::seen(picture).map(|(_, w, h)| (w, h)));
        assert_eq!(seen, [Some((12, 16)), Some((12, 16)), Some((16, 12)), Some((12, 16)), Some((16, 12))]);
        crate::fuzz::check(
            "pictures' headers",
            4000,
            move |rng| {
                let picture = rng.pick(&whole);
                crate::fuzz::Bytes(rng.mutate(picture))
            },
            header_limit,
            |picture| metadata::resize::read_header(&picture.0),
        );
    }

    /// Reads the header of `picture`, one made to hold its decoder, within
    /// the bounds every other is.
    fn read_within_bounds(name: &str, picture: Vec<u8>) {
        assert!(metadata::resize::seen(&picture).is_some());
        // Once: any more cases `BOSH_FUZZ_CASES` asks for are empty.
        let picture = std::cell::Cell::new(picture);
        let once = move |_: &mut crate::fuzz::Rng| crate::fuzz::Bytes(picture.take());
        crate::fuzz::check(name, 1, once, header_limit, |picture| metadata::resize::read_header(&picture.0));
    }

    #[test]
    fn a_lossless_webp_is_decoded_within_bounds() {
        // Three pictures of its pixels, and its tables: 64 MiB at most.
        let limit = |picture: &crate::fuzz::Bytes| {
            let (_, width, height) = metadata::picture::read(&picture.0).unwrap_or((Format::Webp, 0, 0));
            let pixels = width as usize * height as usize;
            header_limit(picture) + pixels * 12 + (64 << 20)
        };
        // Each is cut short after its tables: 174 KB, which its decoder would
        // hold 90 MB for, and 2 KB.
        let many = std::cell::Cell::new(metadata::resize::webp_with_tables(1000));
        let once = move |_: &mut crate::fuzz::Rng| crate::fuzz::Bytes(many.take());
        crate::fuzz::check("a WebP's tables", 1, once, limit, |picture| metadata::resize::read_whole(&picture.0));
        let whole: [Vec<u8>; 4] = [
            webp(),
            include_bytes!("../../metadata/tests/fixtures/lossless.webp").to_vec(),
            include_bytes!("../../metadata/tests/fixtures/lossless-palette.webp").to_vec(),
            metadata::resize::webp_with_tables(10),
        ];
        crate::fuzz::check(
            "lossless WebPs",
            1000,
            move |rng| {
                let picture = rng.pick(&whole);
                crate::fuzz::Bytes(rng.mutate(picture))
            },
            limit,
            |picture| {
                metadata::resize::count_tables(&picture.0);
                // As resizing does, a panic of its decoder's aside.
                let _ = std::panic::catch_unwind(|| metadata::resize::read_whole(&picture.0));
            },
        );
    }

    #[test]
    fn a_webp_that_says_it_has_4_gb_of_exif_is_read_within_bounds() {
        read_within_bounds("a WebP's EXIF", extended_webp(0xFFFF_FFF0));
    }

    #[test]
    fn a_png_whose_profile_unpacks_to_32_mb_is_read_within_bounds() {
        read_within_bounds("a PNG's profile", png(vec![0; 32 << 20]));
    }

    #[test]
    fn a_png_with_200_000_texts_is_read_within_bounds() {
        let mut png = png(vec![7; 3000]);
        // A keyword, and no text; after the header, which is 33 bytes.
        let text = b"iTXtk\0\0\0\0\0";
        let sum = !text.iter().fold(!0_u32, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| (sum >> 1) ^ (0xEDB8_8320 * (sum & 1)))
        });
        let chunk = [&6_u32.to_be_bytes(), &text[..], &sum.to_be_bytes()].concat();
        png.splice(33..33, chunk.repeat(200_000));
        read_within_bounds("a PNG's texts", png);
    }

    #[test]
    fn a_jpeg_with_60_000_parts_of_xmp_is_read_within_bounds() {
        read_within_bounds("a JPEG's XMP", jpeg(60_000));
    }

    #[test]
    fn pictures_beside_a_file_go_first() {
        let found = taken(
            &["Heat/Heat-poster.jpg", "Heat/poster.jpg", "Heat/fanart.png", "Heat/Heat-landscape.webp"],
            &["Heat"],
            "Heat/Heat.mkv",
        );
        assert_eq!(
            found,
            [
                ("poster", "Heat/Heat-poster.jpg".to_owned()),
                ("backdrop", "Heat/fanart.png".to_owned()),
                ("thumb", "Heat/Heat-landscape.webp".to_owned())
            ]
        );
    }

    #[test]
    fn a_folders_pictures_are_only_its_one_movies() {
        assert_eq!(taken(&["Films/poster.jpg"], &[], "Films/Heat.mkv"), []);
        assert_eq!(taken(&["poster.jpg"], &[""], "Heat.mkv"), [], "never the root's");
        assert_eq!(taken(&["Films/Heat.jpg"], &[], "Films/Heat.mkv"), [("poster", "Films/Heat.jpg".to_owned())]);
    }

    #[test]
    fn every_picture_of_a_kind_is_tried_in_order() {
        let pictures = ["Heat/Heat-fanart.png", "Heat/fanart.jpg", "Heat/backdrop.jpg", "Heat/Heat-backdrop.jpg"];
        let found = tried(Kind::Movies, &pictures, &["Heat"], "Heat/Heat.mkv");
        assert_eq!(found[0].0, "backdrop");
        assert_eq!(
            found[0].1,
            ["Heat/Heat-fanart.png", "Heat/Heat-backdrop.jpg", "Heat/fanart.jpg", "Heat/backdrop.jpg"]
        );
    }

    #[test]
    fn a_stacks_pictures_in_its_own_case_come_first() {
        let pictures = ["Heat/HEAT-thumb.jpg", "Heat/Heat-thumb.png", "Heat/HEAT-poster.jpg", "Heat/Heat-poster.png"];
        for (kind, its) in [(Kind::Movies, "poster"), (Kind::Shows, "thumb")] {
            let found = tried(kind, &pictures, &[], "Heat/Heat - cd1.mkv");
            let found = found.iter().find(|(kind, _)| *kind == its).unwrap();
            assert_eq!(found.1, [format!("Heat/Heat-{its}.png"), format!("Heat/HEAT-{its}.jpg")]);
        }
        let pictures = ["F/AME\u{301}LIE-poster.jpg", "F/Ame\u{301}lie-poster.png"];
        let found = taken(&pictures, &[], "F/Am\u{e9}lie - cd1.mkv");
        assert_eq!(found, [("poster", pictures[1].to_owned())], "however its accents are written");
        let found = taken(&["Heat/heat-poster.png", "Heat/HEAT-poster.jpg"], &[], "Heat/Heat - cd1.mkv");
        assert_eq!(found, [("poster", "Heat/HEAT-poster.jpg".to_owned())], "else by extension");
    }

    #[test]
    fn another_folders_pictures_are_none_of_its() {
        for picture in ["Films/It/It-poster.jpg", "Films/It/poster.jpg"] {
            assert_eq!(taken(&[picture], &["Films/IT", "Films/It"], "Films/IT/IT.mkv"), []);
            assert_eq!(taken(&[picture], &["Films/IT", "Films/It"], "Films/It/It.mkv"), [("poster", picture.into())]);
        }
        let pictures = ["Lost/poster.jpg", "Lost/season01-poster.jpg", "Lost/Season 1/lost s01e01-thumb.jpg"];
        assert_eq!(tried(Kind::Shows, &pictures, &[], "LOST/Season 1/Lost S01E01.mkv"), []);
        assert_eq!(tried(Kind::Shows, &pictures, &[], "Lost/Season 1/Lost S01E01.mkv").len(), 3);
    }

    #[test]
    fn a_stack_shares_its_pictures() {
        let found = taken(&["Heat/Heat-fanart.jpg"], &[], "Heat/Heat - cd1.mkv");
        assert_eq!(found, [("backdrop", "Heat/Heat-fanart.jpg".to_owned())]);
    }

    #[test]
    fn the_same_case_then_the_first_extension_wins() {
        let found =
            taken(&["Heat/heat-POSTER.png", "Heat/Heat-poster.png", "Heat/Heat-poster.webp"], &[], "Heat/Heat.mkv");
        assert_eq!(found, [("poster", "Heat/Heat-poster.png".to_owned())]);
        let found = taken(&["Heat/POSTER.webp", "Heat/poster.jpeg"], &["Heat"], "Heat/Heat.mkv");
        assert_eq!(found, [("poster", "Heat/poster.jpeg".to_owned())]);
    }
}
