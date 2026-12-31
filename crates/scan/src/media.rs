// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/library/walk.rs
// (https://github.com/pley-media-server/pley, commit 224a4fff5), Copyright (c)
// 2026 the Pley authors: which files a walk keeps; and the fuzz test of names
// in a walk from commit 58a033afd.
//! Which of a location's files are media, kept or skipped
//! (scanning.md#reading-a-file): by extension; never hidden files, system
//! folders, release samples, downloads still unpacking, or what an
//! `.ignore` file leaves out.

use sources_api::{EntryKind, SourcePath};

use crate::names::{self, ExtraKind};

/// Video files a movie or show library keeps.
const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "ts", "m2ts", "mts", "webm", "flv", "mpg", "mpeg", "ogv", "3gp", "divx",
    "asf", "rmvb", "f4v",
];

/// Folders a NAS, a disk or a tool keeps for itself (lower case).
const SYSTEM_FOLDERS: &[&str] = &[
    "@eadir",
    "#recycle",
    "$recycle.bin",
    "system volume information",
    "lost+found",
    ".trickplay",
    "#snapshot",
    ".grab",
];

/// Release samples: never kept in a video library.
const SAMPLE_FOLDERS: &[&str] = &["sample", "samples"];

/// Jellyfin's: a folder with a file of this name is left out, with all it
/// holds.
pub const IGNORE_FILE: &str = ".ignore";

/// What a kept video file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// A movie, or a part of one.
    Movie,
    /// Bonus material, which is a work under its movie (catalog.md#kinds).
    Extra(ExtraKind),
}

/// Whether a walk leaves out a folder named `name` and all it holds: a
/// hidden or system folder, a release's samples, or a download still
/// unpacking (`_UNPACK_…`, as SABnzbd names them).
pub fn left_out_folder(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with('.')
        || lower.starts_with("_unpack_")
        || SYSTEM_FOLDERS.contains(&lower.as_str())
        || SAMPLE_FOLDERS.contains(&lower.as_str())
}

/// Names of files still being downloaded, until they're renamed.
const DOWNLOADING: &[&str] = &[".part", ".!qb", ".crdownload", ".tmp"];

/// Whether a change at `path`, a `kind`, is one no scan reads: under a
/// folder a walk leaves out, to a folder it leaves out, to a hidden file
/// other than [`IGNORE_FILE`], or to a download still being written. A
/// watch doesn't nudge for it, and leaves such folders unwatched.
pub fn ignored_change(path: &SourcePath, kind: EntryKind) -> bool {
    let names: Vec<&str> = path.names().collect();
    let Some((name, folders)) = names.split_last() else { return false };
    if folders.iter().any(|folder| left_out_folder(folder)) {
        return true;
    }
    match kind {
        EntryKind::Folder => left_out_folder(name),
        EntryKind::File => {
            let lower = name.to_lowercase();
            (name.starts_with('.') && *name != IGNORE_FILE) || DOWNLOADING.iter().any(|suffix| lower.ends_with(suffix))
        }
    }
}

/// Whether the file at `path` is an NFO a scan reads: not hidden, and not
/// under a folder a walk or an `.ignore` file leaves out.
pub fn nfo_file(path: &SourcePath, ignored: &[SourcePath]) -> bool {
    let names: Vec<&str> = path.names().collect();
    let Some((name, folders)) = names.split_last() else { return false };
    !name.starts_with('.')
        && extension(name).as_deref() == Some("nfo")
        && !folders.iter().any(|folder| left_out_folder(folder))
        && !ignored.iter().any(|folder| path.is_within(folder))
}

/// Whether the file at `path` is a picture a scan reads as artwork
/// ([`crate::artwork`]): not hidden, and not under a folder a walk or an
/// `.ignore` file leaves out.
pub fn picture_file(path: &SourcePath, ignored: &[SourcePath]) -> bool {
    let names: Vec<&str> = path.names().collect();
    let Some((name, folders)) = names.split_last() else { return false };
    !name.starts_with('.')
        && extension(name).is_some_and(|ext| crate::artwork::EXTENSIONS.contains(&ext.as_str()))
        && !folders.iter().any(|folder| left_out_folder(folder))
        && !ignored.iter().any(|folder| path.is_within(folder))
}

/// Whether the file at `path` is a subtitle file a scan reads
/// ([`crate::subtitles`]): not hidden, and not under a folder a walk or an
/// `.ignore` file leaves out.
pub fn subtitle_file(path: &SourcePath, ignored: &[SourcePath]) -> bool {
    let names: Vec<&str> = path.names().collect();
    let Some((name, folders)) = names.split_last() else { return false };
    !name.starts_with('.')
        && extension(name).is_some_and(|ext| crate::subtitles::EXTENSIONS.iter().any(|(e, _)| *e == ext))
        && !folders.iter().any(|folder| left_out_folder(folder))
        && !ignored.iter().any(|folder| path.is_within(folder))
}

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, ext)| ext.to_ascii_lowercase())
}

/// Release samples: `sample.mkv`, `sample-movie.mkv`, `movie-sample.mkv`,
/// small files only.
fn is_sample(name: &str, size: u64) -> bool {
    let lower = name.to_lowercase();
    let stem = lower.rsplit_once('.').map_or(lower.as_str(), |(stem, _)| stem);
    let sample_name = stem == "sample"
        || ["sample-", "sample.", "sample_"].iter().any(|p| stem.starts_with(p))
        || ["-sample", ".sample", "_sample"].iter().any(|s| stem.ends_with(s));
    sample_name && size < 500 * 1024 * 1024
}

/// What the file at `path` of `size` bytes is in a movie library, if it's
/// kept. `ignored` are the folders an `.ignore` file leaves out. A file
/// still downloading keeps its download's name (`.part`, `.!qB`,
/// `.crdownload`, `.tmp`), which is no video's, until it's renamed.
pub fn movie_file(path: &SourcePath, size: u64, ignored: &[SourcePath]) -> Option<Found> {
    let names: Vec<&str> = path.names().collect();
    let (name, folders) = names.split_last()?;
    if name.starts_with('.') || !extension(name).is_some_and(|ext| VIDEO_EXTENSIONS.contains(&ext.as_str())) {
        return None;
    }
    if folders.iter().any(|folder| left_out_folder(folder)) || ignored.iter().any(|folder| path.is_within(folder)) {
        return None;
    }
    // An empty file (a failed download, a placeholder) is no film, and
    // all of them would share one fingerprint.
    if size == 0 || is_sample(name, size) {
        return None;
    }
    Some(match names::extra_of(path.as_str()) {
        Some(kind) => Found::Extra(kind),
        None => Found::Movie,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz;
    use crate::names::tests::{arbitrary_path, path_limit};

    /// An arbitrary path, as a source names it: no empty name, `.`, `..`
    /// or NUL, and no longer than a path may be.
    fn as_a_source_names(rng: &mut fuzz::Rng) -> String {
        as_a_source_would(&arbitrary_path(rng))
    }

    /// `path` as a source would name it: see [`as_a_source_names`].
    fn as_a_source_would(path: &str) -> String {
        let path = path.replace('\0', "_");
        let names = path.split('/').map(|name| if matches!(name, "" | "." | "..") { "_" } else { name });
        let path = names.collect::<Vec<_>>().join("/");
        // Cut in its folders or its name's stem, so the longest keeps its
        // extension.
        let (body, ext) = match path.rsplit_once('.') {
            Some((body, ext)) if !ext.contains('/') && ext.len() <= 8 => (body, &path[body.len()..]),
            _ => (path.as_str(), ""),
        };
        let room = sources_api::MAX_PATH - ext.len();
        let end = (0..=room.min(body.len())).rev().find(|&i| body.is_char_boundary(i)).unwrap_or(0);
        let mut body = body[..end].to_owned();
        // Without an extension after it, a cut may leave an empty name, `.`
        // or `..` at the end; with one, it's the start of a hidden file's.
        while ext.is_empty() && (body.ends_with('/') || body.ends_with("/.") || body.ends_with("/..")) {
            body.pop();
        }
        let path = format!("{body}{ext}");
        if matches!(path.as_str(), "." | "..") { "_".to_owned() } else { path }
    }

    /// The paths the walk's check is given are a source's, and keep their
    /// extension however long they are.
    #[test]
    fn the_walks_paths_are_a_sources() {
        let mut long = 0;
        for case in 0..2000 {
            let made = arbitrary_path(&mut fuzz::Rng::new(case));
            let path = as_a_source_names(&mut fuzz::Rng::new(case));
            assert!(SourcePath::new(path.as_str()).is_ok(), "{path:?}");
            if made.ends_with(".mkv") && !made.contains('\0') {
                assert!(path.ends_with(".mkv"), "{made:?}");
                long += usize::from(made.len() > 4000);
            }
        }
        assert!(long > 0, "some as long as a path may be");
        for hidden in ["Film/.mkv", "Film/..mkv", ".mkv", "Film/.hidden.mkv"] {
            assert_eq!(as_a_source_would(hidden), hidden);
        }
        assert_eq!(as_a_source_would("Film//.."), "Film/_/_");
        assert_eq!(as_a_source_would(&format!("{}/.x", "a".repeat(5000))), "a".repeat(4094) + ".x");
    }

    /// Any path a source gives is told what it is, quickly; and one under a
    /// folder an `.ignore` file leaves out is never kept.
    #[test]
    fn any_name_is_told_what_it_is() {
        fuzz::check("names in a walk", 2000, as_a_source_names, path_limit, |path| {
            let path = SourcePath::new(path.as_str()).unwrap();
            let names: Vec<&str> = path.names().collect();
            for name in &names {
                left_out_folder(name);
            }
            let size = path.as_str().len() as u64 * (1 << 20);
            for kind in [EntryKind::File, EntryKind::Folder] {
                ignored_change(&path, kind);
            }
            let found = movie_file(&path, size, &[]);
            if let Some(Found::Extra(kind)) = found {
                assert_eq!(names::extra_of(path.as_str()), Some(kind));
            }
            if let Some(parent) = path.parent().filter(|p| !p.is_root()) {
                let ignored = [parent];
                assert_eq!(movie_file(&path, size, &ignored), None);
                assert!(!nfo_file(&path, &ignored) && !picture_file(&path, &ignored));
                assert!(!subtitle_file(&path, &ignored));
            }
            nfo_file(&path, &[]);
            picture_file(&path, &[]);
            subtitle_file(&path, &[]);
            is_sample(path.name().unwrap_or_default(), size);
        });
    }

    fn kept(path: &str) -> Option<Found> {
        movie_file(&SourcePath::new(path).unwrap(), 2 << 30, &[])
    }

    #[test]
    fn videos_are_kept_and_the_rest_left_out() {
        assert_eq!(kept("Heat (1995)/Heat (1995).mkv"), Some(Found::Movie));
        assert_eq!(kept("Heat (1995)/Heat (1995).MP4"), Some(Found::Movie));
        assert_eq!(kept("Heat (1995)/Heat (1995).RMVB"), Some(Found::Movie));
        assert_eq!(kept("Heat (1995)/Heat (1995).f4v"), Some(Found::Movie));
        assert_eq!(kept("Heat (1995)/Heat (1995).iso"), None);
        assert_eq!(kept("Heat (1995)/Heat (1995).nfo"), None);
        assert_eq!(kept("Heat (1995)/poster.jpg"), None);
        assert_eq!(kept("Heat (1995)/Heat (1995).mkv.part"), None);
        assert_eq!(kept("Heat (1995)/Heat (1995).mkv.!qB"), None);
        assert_eq!(kept(".hidden.mkv"), None);
        assert_eq!(kept("mkv"), None);
        assert_eq!(kept(".mkv"), None);
    }

    #[test]
    fn system_hidden_sample_and_unpacking_folders_are_left_out() {
        for path in [
            "@eaDir/Heat.mkv",
            "Heat (1995)/@eaDir/Heat.mkv",
            "$RECYCLE.BIN/Heat.mkv",
            ".Trashes/Heat.mkv",
            "lost+found/Heat.mkv",
            "Heat (1995)/Sample/Heat.mkv",
            "_UNPACK_Heat.1995/Heat.mkv",
        ] {
            assert_eq!(kept(path), None, "{path}");
        }
    }

    #[test]
    fn samples_are_left_out_when_small() {
        let path = SourcePath::new("Heat (1995)/heat-sample.mkv").unwrap();
        assert_eq!(movie_file(&path, 50 << 20, &[]), None);
        assert_eq!(movie_file(&path, 2 << 30, &[]), Some(Found::Movie), "too big for a sample");
    }

    #[test]
    fn an_ignore_file_leaves_out_its_folder() {
        let ignored = [SourcePath::new("Private").unwrap()];
        let path = |p: &str| SourcePath::new(p).unwrap();
        assert_eq!(movie_file(&path("Private/Heat.mkv"), 2 << 30, &ignored), None);
        assert_eq!(movie_file(&path("Private/Deep/Heat.mkv"), 2 << 30, &ignored), None);
        assert_eq!(movie_file(&path("Private Films/Heat.mkv"), 2 << 30, &ignored), Some(Found::Movie));
        assert_eq!(movie_file(&path("Heat.mkv"), 2 << 30, &[SourcePath::root()]), None, "at the root, everything");
    }

    #[test]
    fn changes_no_scan_reads_are_ignored() {
        let file = |path: &str| ignored_change(&SourcePath::new(path).unwrap(), EntryKind::File);
        let folder = |path: &str| ignored_change(&SourcePath::new(path).unwrap(), EntryKind::Folder);
        assert!(folder("@eaDir"));
        assert!(folder("Heat (1995)/.git"));
        assert!(file("Heat (1995)/@eaDir/Heat (1995).mkv/SYNOPHOTO_THUMB_M.jpg"));
        assert!(file("#snapshot/Heat (1995)/Heat (1995).mkv"));
        assert!(file("Heat (1995)/.DS_Store"));
        assert!(file("Heat (1995)/Heat (1995).mkv.part"));
        assert!(file("Heat (1995)/Heat (1995).mkv.!qB"));
        assert!(file("_UNPACK_Heat (1995)/Heat (1995).mkv"));
        assert!(!folder("Heat (1995)"));
        // Folders named as downloads are read; so is `.ignore`.
        assert!(!folder("Heat.1995.tmp"));
        assert!(!file("Heat (1995)/.ignore"));
        assert!(!file("_UNPACK_Heat (1995).mkv"));
        assert!(!file("Heat (1995)/Heat (1995).mkv"));
        assert!(!file("Heat (1995)/Heat (1995).nfo"));
    }

    #[test]
    fn extras_are_told_apart() {
        assert_eq!(kept("Heat (1995)/Trailers/Teaser.mkv"), Some(Found::Extra(ExtraKind::Trailer)));
        assert_eq!(kept("Heat (1995)/Heat (1995)-featurette.mkv"), Some(Found::Extra(ExtraKind::Featurette)));
    }
}
