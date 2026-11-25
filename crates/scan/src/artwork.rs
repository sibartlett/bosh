//! Pictures beside a movie's files (scanning.md#sidecars), its local
//! artwork (catalog.md#artwork): by name, beside the file or its stack,
//! else in a folder that holds one movie. A picture is read when it comes
//! or changes, checked to be one by its own bytes, and stored in the blob
//! store; what was read is kept in the file's `sidecars`.

use std::collections::{HashMap, HashSet};

use catalog::ArtworkSidecar;
use futures_util::StreamExt;
use metadata::Blobs;
use metadata::picture::{self, Format};
use sources_api::{Entry, Source, SourceError};

use crate::names;

/// Picture files read, in lower case.
pub const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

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

/// A location's picture files, by their paths without their extensions in
/// lower case, and the folders that hold one movie.
pub struct Listed<'a> {
    pub by_stem: &'a HashMap<String, Vec<Entry>>,
    pub one_movie: &'a HashSet<String>,
}

/// The pictures a video at `path` may take, by kind, in the order they're
/// tried: beside it, then beside its stack (`Heat-fanart.jpg` for
/// `Heat - cd1.mkv`), then in its folder when that holds one movie, below
/// the location's root. The first that's a picture is taken. Names are
/// compared ignoring case, the same case first, then by extension in
/// [`EXTENSIONS`]' order.
pub fn pictures_for<'a>(listed: &Listed<'a>, path: &str) -> Vec<(&'static str, Vec<&'a Entry>)> {
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    // A stack's key is in lower case: its names have no case to keep.
    let at = |wanted: String, exact: bool| {
        let rank = |e: &Entry| {
            let ext = e.path.as_str().rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
            let same_case = exact && e.path.as_str().rsplit_once('.').is_some_and(|(stem, _)| stem == wanted);
            (!same_case, EXTENSIONS.iter().position(|e| *e == ext), e.path.as_str().to_owned())
        };
        let mut found: Vec<&Entry> = listed.by_stem.get(&wanted.to_lowercase()).into_iter().flatten().collect();
        found.sort_by_key(|e| rank(e));
        found
    };
    let in_folder = |name: &str| at(if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }, true);
    let stack = names::stack_key(path);
    let stack = stack.trim_start_matches('/');
    let one_movie = !folder.is_empty() && listed.one_movie.contains(folder);
    let mut found = Vec::new();
    for (kind, suffixes) in BESIDE {
        let mut tried: Vec<&Entry> = Vec::new();
        let names = suffixes
            .iter()
            .flat_map(|suffix| in_folder(&format!("{stem}{suffix}")))
            .chain(suffixes.iter().flat_map(|suffix| at(format!("{stack}{suffix}"), false)));
        let folder_names = IN_FOLDER.iter().find(|(k, _)| k == kind).map(|(_, names)| *names).unwrap_or_default();
        let in_one = folder_names.iter().filter(|_| one_movie).flat_map(|name| in_folder(name));
        for entry in names.chain(in_one) {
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

/// Whether `had` is the picture `entry` as last read.
pub fn same(had: &ArtworkSidecar, entry: &Entry) -> bool {
    had.path == entry.path.as_str()
        && had.size == size_of(entry)
        && had.modified == entry.modified
        && had.version == entry.version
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
                Ok(read) => Some(read),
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
    match picture::read(&bytes) {
        Some((Format::Jpeg | Format::Png | Format::Webp, width, height)) => {
            sidecar.width = Some(i64::from(width));
            sidecar.height = Some(i64::from(height));
            sidecar.hash = Some(blobs.put(bytes).await?);
        }
        _ => tracing::debug!(path = %entry.path, "a file named as a picture isn't one"),
    }
    Ok(sidecar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sources_api::{EntryKind, SourcePath};

    fn entry(path: &str) -> Entry {
        Entry { path: SourcePath::new(path).unwrap(), kind: EntryKind::File, size: 10, modified: None, version: None }
    }

    fn taken(pictures: &[&str], one_movie: &[&str], video: &str) -> Vec<(&'static str, String)> {
        let mut by_stem: HashMap<String, Vec<Entry>> = HashMap::new();
        for path in pictures {
            let stem = path.rsplit_once('.').unwrap().0.to_lowercase();
            by_stem.entry(stem).or_default().push(entry(path));
        }
        let one_movie: HashSet<String> = one_movie.iter().map(|f| (*f).to_owned()).collect();
        let listed = Listed { by_stem: &by_stem, one_movie: &one_movie };
        pictures_for(&listed, video)
            .into_iter()
            .map(|(kind, tried)| (kind, tried.first().unwrap().path.as_str().to_owned()))
            .collect()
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
        let mut by_stem: HashMap<String, Vec<Entry>> = HashMap::new();
        for path in ["Heat/Heat-fanart.png", "Heat/fanart.jpg", "Heat/backdrop.jpg", "Heat/Heat-backdrop.jpg"] {
            by_stem.entry(path.rsplit_once('.').unwrap().0.to_lowercase()).or_default().push(entry(path));
        }
        let one_movie: HashSet<String> = ["Heat".to_owned()].into();
        let listed = Listed { by_stem: &by_stem, one_movie: &one_movie };
        let found = pictures_for(&listed, "Heat/Heat.mkv");
        let tried: Vec<&str> = found[0].1.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(found[0].0, "backdrop");
        assert_eq!(tried, ["Heat/Heat-fanart.png", "Heat/Heat-backdrop.jpg", "Heat/fanart.jpg", "Heat/backdrop.jpg"]);
    }

    #[test]
    fn a_stacks_names_are_any_case() {
        let found = taken(&["Heat/heat-poster.png", "Heat/Heat-poster.jpg"], &[], "Heat/Heat - cd1.mkv");
        assert_eq!(found, [("poster", "Heat/Heat-poster.jpg".to_owned())], "by extension");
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
