//! Finding Plex's folders on this server (moving-in.md#finding-plexs-folders):
//! Plex and this server often see the same files at different paths. A
//! folder is taken only when one of Plex's files is there with the same
//! size; names compare after Unicode normalization.

use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

/// Files of a Plex folder checked at most.
pub const SAMPLES_AT_MOST: usize = 20;
/// Folders tried at most when looking for one of Plex's.
const CANDIDATES_AT_MOST: usize = 400;

/// One of Plex's files in a folder: its path under the folder (names
/// joined by `/`), and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub under: Vec<String>,
    pub size: i64,
}

/// A path's names, as Plex wrote it: `/` or `\` between them, a drive's
/// letter (`C:`) as a name.
pub fn names(path: &str) -> Vec<String> {
    path.split(['/', '\\']).filter(|n| !n.is_empty()).map(|n| n.nfc().collect()).collect()
}

/// `file` under `folder`, by their names: the names below it.
pub fn under(folder: &str, file: &str) -> Option<Vec<String>> {
    let (folder, file) = (names(folder), names(file));
    if file.len() <= folder.len() {
        return None;
    }
    let same = folder.iter().zip(&file).all(|(a, b)| a == b || a.to_lowercase() == b.to_lowercase());
    same.then(|| file[folder.len()..].to_vec())
}

/// Where `file`, one of Plex's, is on this server, by the folders found
/// (`(Plex's folder, this server's)`): the longest of Plex's folders it's
/// under wins.
pub fn mapped(file: &str, folders: &[(String, String)]) -> Option<PathBuf> {
    folders
        .iter()
        .filter_map(|(plex, here)| under(plex, file).map(|rest| (names(plex).len(), here, rest)))
        .max_by_key(|(depth, _, _)| *depth)
        .map(|(_, here, rest)| rest.iter().fold(PathBuf::from(here), |path, name| path.join(name)))
}

/// How many of `samples` are under `folder` here with their sizes.
pub async fn check(folder: &Path, samples: &[Sample]) -> usize {
    let mut found = 0;
    for sample in samples.iter().take(SAMPLES_AT_MOST) {
        let path = sample.under.iter().fold(folder.to_path_buf(), |path, name| path.join(name));
        if let Ok(meta) = tokio::fs::metadata(&path).await
            && meta.is_file()
            && i64::try_from(meta.len()).is_ok_and(|len| len == sample.size)
        {
            found += 1;
        }
    }
    found
}

/// Where this server sees Plex's `plex_path`, given the folders a
/// folder found there answers for (`known`, `(Plex's, this server's)`):
/// one answer says where the others are too, when the two differ only at
/// the start (`/data/media/movies` at `/media/movies` puts
/// `/data/media/tv` at `/media/tv`).
pub fn derived(plex_path: &str, known: &[(String, String)]) -> Vec<PathBuf> {
    let target = names(plex_path);
    let mut out = Vec::new();
    for (plex, here) in known {
        let (plex, here) = (names(plex), PathBuf::from(here));
        let here_names: Vec<String> =
            here.components().filter_map(|c| c.as_os_str().to_str()).map(str::to_owned).collect();
        // The names the two share at their ends, and what's before them.
        let mut shared = 0;
        while shared < plex.len()
            && shared < here_names.len()
            && plex[plex.len() - 1 - shared] == here_names[here_names.len() - 1 - shared]
        {
            shared += 1;
        }
        let plex_start = &plex[..plex.len() - shared];
        if target.len() < plex_start.len() || target[..plex_start.len()] != *plex_start {
            continue;
        }
        let mut base = here.clone();
        for _ in 0..shared {
            base.pop();
        }
        let path = target[plex_start.len()..].iter().fold(base, |path, name| path.join(name));
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// The folders to look under for one of Plex's: the usual places media is
/// kept, those inside them, and those this server's libraries are in.
pub fn bases(libraries: &[PathBuf], home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> =
        ["/", "/mnt", "/media", "/srv", "/Volumes", "/data", "/share"].iter().map(PathBuf::from).collect();
    bases.extend(home);
    for root in libraries {
        let mut parent = root.clone();
        while parent.pop() {
            if !bases.contains(&parent) {
                bases.push(parent.clone());
            }
        }
    }
    bases
}

/// Looks for Plex's folder `plex_path` under `bases` (and the folders
/// inside them) by the end of its path: the last two names, then the last
/// one. Takes the folder where most of `samples` are, at least one.
pub async fn look_for(plex_path: &str, samples: &[Sample], bases: &[PathBuf]) -> Option<(PathBuf, usize)> {
    let names = names(plex_path);
    let ends: Vec<Vec<String>> = (1..=names.len().min(2)).rev().map(|n| names[names.len() - n..].to_vec()).collect();
    let mut candidates: Vec<PathBuf> = Vec::new();
    for base in bases {
        let mut inside = vec![base.clone()];
        if let Ok(mut read) = tokio::fs::read_dir(base).await {
            while let Ok(Some(entry)) = read.next_entry().await {
                if inside.len() > 64 {
                    break;
                }
                if entry.file_type().await.is_ok_and(|t| t.is_dir()) {
                    inside.push(entry.path());
                }
            }
        }
        for folder in inside {
            for end in &ends {
                let path = end.iter().fold(folder.clone(), |path, name| path.join(name));
                if !candidates.contains(&path) {
                    candidates.push(path);
                }
            }
        }
        if candidates.len() >= CANDIDATES_AT_MOST {
            break;
        }
    }
    let mut best: Option<(PathBuf, usize)> = None;
    for candidate in candidates.into_iter().take(CANDIDATES_AT_MOST) {
        if !tokio::fs::metadata(&candidate).await.is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let found = check(&candidate, samples).await;
        if found > 0 && best.as_ref().is_none_or(|(_, n)| found > *n) {
            best = Some((candidate, found));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_mapped_by_the_longest_folder_its_under() {
        let folders = vec![
            ("/data/media".to_owned(), "/volume1/media".to_owned()),
            ("/data/media/tv".to_owned(), "/tv".to_owned()),
        ];
        assert_eq!(
            mapped("/data/media/movies/Heat (1995).mkv", &folders),
            Some(PathBuf::from("/volume1/media/movies/Heat (1995).mkv"))
        );
        assert_eq!(mapped("/data/media/tv/Show/S01E01.mkv", &folders), Some(PathBuf::from("/tv/Show/S01E01.mkv")));
        assert_eq!(mapped("/elsewhere/x.mkv", &folders), None);
        assert_eq!(
            mapped("C:\\Media\\Movies\\Heat.mkv", &[("C:\\Media".into(), "/media".into())]),
            Some(PathBuf::from("/media/Movies/Heat.mkv"))
        );
    }

    #[test]
    fn one_answer_says_where_the_others_are() {
        let known = vec![("/data/media/movies".to_owned(), "/media/movies".to_owned())];
        assert_eq!(derived("/data/media/tv", &known), [PathBuf::from("/media/tv")]);
        assert!(derived("/other/tv", &known).is_empty());
        // Nothing in common at their ends: nothing to go by.
        let known = vec![("/data/movies".to_owned(), "/volume1/films".to_owned())];
        assert!(derived("/data/tv", &known).is_empty());
    }

    #[tokio::test]
    async fn a_folder_is_found_by_the_end_of_its_path_and_a_files_size() {
        let dir = tempfile::tempdir().unwrap();
        let movies = dir.path().join("volume1").join("media").join("movies");
        std::fs::create_dir_all(&movies).unwrap();
        std::fs::write(movies.join("Heat (1995).mkv"), b"heat").unwrap();
        let samples = vec![Sample { under: vec!["Heat (1995).mkv".into()], size: 4 }];
        let bases = vec![dir.path().join("volume1")];
        let (found, n) = look_for("/data/media/movies", &samples, &bases).await.unwrap();
        assert_eq!((found, n), (movies.clone(), 1));
        let wrong = vec![Sample { under: vec!["Heat (1995).mkv".into()], size: 5 }];
        assert_eq!(look_for("/data/media/movies", &wrong, &bases).await, None, "the size must be the same");
    }
}
