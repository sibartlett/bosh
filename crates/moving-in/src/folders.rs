//! Finding Plex's folders on this server (moving-in.md#finding-plexs-folders):
//! Plex and this server often see the same files at different paths. A
//! folder is taken only when one of Plex's files is there with the same
//! size; names compare after Unicode normalization.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

/// Files of a Plex folder checked at most.
pub const SAMPLES_AT_MOST: usize = 20;
/// Folders inside the bases looked under at most when looking for one
/// of Plex's, each by every end of its path; the bases themselves always
/// are.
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

/// The folders to look under for one of Plex's: a Synology's volumes
/// (`/volume1`, `/volumeUSB1`, …), those this server's libraries are in,
/// the usual places media is kept and the home folder; and the folders
/// inside them.
pub async fn bases(libraries: &[PathBuf], home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = Vec::new();
    let mut add = |path: PathBuf| {
        if !bases.contains(&path) {
            bases.push(path);
        }
    };
    for volume in volumes(Path::new("/")).await {
        add(volume);
    }
    for root in libraries {
        let mut parent = root.clone();
        while parent.pop() {
            add(parent.clone());
        }
    }
    for usual in ["/", "/mnt", "/media", "/srv", "/Volumes", "/data", "/share"] {
        add(PathBuf::from(usual));
    }
    if let Some(home) = home {
        add(home);
    }
    bases
}

/// A Synology's volumes in `root`: its folders named `volume`,
/// `volumeUSB` or `volumeSATA` and a number, in order.
async fn volumes(root: &Path) -> Vec<PathBuf> {
    let Ok(mut read) = tokio::fs::read_dir(root).await else {
        return Vec::new();
    };
    let mut volumes: Vec<(u8, u32, PathBuf)> = Vec::new();
    while let Ok(Some(entry)) = read.next_entry().await {
        let name = entry.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix("volume")) else {
            continue;
        };
        let (kind, number) = if let Some(n) = rest.strip_prefix("USB") {
            (1, n)
        } else if let Some(n) = rest.strip_prefix("SATA") {
            (2, n)
        } else {
            (0, rest)
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(number) = number.parse::<u32>() else {
            continue;
        };
        // A volume may be a link to where it's mounted.
        if tokio::fs::metadata(entry.path()).await.is_ok_and(|m| m.is_dir()) {
            volumes.push((kind, number, entry.path()));
        }
    }
    volumes.sort();
    volumes.into_iter().map(|(_, _, path)| path).collect()
}

/// A drive's letter as Plex writes it in a Windows path: `C:`.
fn is_drive(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// The ends of Plex's path to look for, most specific first: the whole
/// path, then without its first name, down to its last name. An end with
/// a drive's letter (`C:`), `.` or `..` is never joined under a folder;
/// on Windows, where `X:Men` would leave the folder, nor one with a colon.
fn ends(plex_path: &str) -> Vec<Vec<String>> {
    let names = names(plex_path);
    let joinable =
        |name: &String| name != "." && name != ".." && !is_drive(name) && !(cfg!(windows) && name.contains(':'));
    (0..names.len()).map(|start| names[start..].to_vec()).filter(|end| end.iter().all(joinable)).collect()
}

/// Looks for Plex's folder `plex_path` under `bases` (and the folders
/// inside them) by every end of its path, from the whole path down to its
/// last name. Takes the folder where most of `samples` are, at least one;
/// of those with as many, one in this server's libraries (under one of
/// `held`), then the most specific.
pub async fn look_for(
    plex_path: &str,
    samples: &[Sample],
    bases: &[PathBuf],
    held: &[PathBuf],
) -> Option<(PathBuf, usize)> {
    look_for_within(plex_path, samples, bases, held, CANDIDATES_AT_MOST).await
}

async fn look_for_within(
    plex_path: &str,
    samples: &[Sample],
    bases: &[PathBuf],
    held: &[PathBuf],
    at_most: usize,
) -> Option<(PathBuf, usize)> {
    let ends = ends(plex_path);
    // The folders to look under: every base, then at most `at_most`
    // inside them.
    let mut folders: Vec<PathBuf> = Vec::new();
    for base in bases {
        if !folders.contains(base) {
            folders.push(base.clone());
        }
    }
    let mut inside_at_most = folders.len() + at_most;
    'bases: for base in bases {
        let mut inside = Vec::new();
        if let Ok(mut read) = tokio::fs::read_dir(base).await {
            while let Ok(Some(entry)) = read.next_entry().await {
                if inside.len() >= 64 {
                    break;
                }
                if entry.file_type().await.is_ok_and(|t| t.is_dir()) {
                    inside.push(entry.path());
                }
            }
        }
        for folder in inside {
            if folders.len() >= inside_at_most {
                break 'bases;
            }
            if folders.contains(&folder) {
                // Already a base: it doesn't count.
                inside_at_most += 1;
            } else {
                folders.push(folder);
            }
        }
    }
    // Each candidate with how many names of Plex's path it matched, the
    // most it's reached by.
    let mut candidates: Vec<(PathBuf, usize)> = Vec::new();
    let mut seen: HashMap<PathBuf, usize> = HashMap::new();
    for folder in &folders {
        for end in &ends {
            let path = end.iter().fold(folder.clone(), |path, name| path.join(name));
            match seen.get(&path) {
                Some(&i) => candidates[i].1 = candidates[i].1.max(end.len()),
                None => {
                    seen.insert(path.clone(), candidates.len());
                    candidates.push((path, end.len()));
                }
            }
        }
    }
    let mut best: Option<(PathBuf, (usize, bool, usize))> = None;
    for (candidate, depth) in candidates {
        if !tokio::fs::metadata(&candidate).await.is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let found = check(&candidate, samples).await;
        let rank = (found, held.iter().any(|root| candidate.starts_with(root)), depth);
        if found > 0 && best.as_ref().is_none_or(|(_, best)| rank > *best) {
            best = Some((candidate, rank));
        }
    }
    best.map(|(path, (found, _, _))| (path, found))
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
        let (found, n) = look_for("/data/media/movies", &samples, &bases, &[]).await.unwrap();
        assert_eq!((found, n), (movies.clone(), 1));
        let wrong = vec![Sample { under: vec!["Heat (1995).mkv".into()], size: 5 }];
        assert_eq!(look_for("/data/media/movies", &wrong, &bases, &[]).await, None, "the size must be the same");
    }

    fn heat() -> Vec<Sample> {
        vec![Sample { under: vec!["Heat (1995).mkv".into()], size: 4 }]
    }

    fn put_heat(folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("Heat (1995).mkv"), b"heat").unwrap();
    }

    #[tokio::test]
    async fn a_synology_volume_is_found_by_the_whole_path() {
        let dir = tempfile::tempdir().unwrap();
        let movies = dir.path().join("volume1").join("data").join("media").join("movies");
        put_heat(&movies);
        // `/` as a base: the volume is a folder inside it.
        let found = look_for("/data/media/movies", &heat(), &[dir.path().to_owned()], &[]).await;
        assert_eq!(found, Some((movies.clone(), 1)));
        // A volume as a base of its own.
        let bases = volumes(dir.path()).await;
        assert_eq!(bases, [dir.path().join("volume1")]);
        assert_eq!(look_for("/data/media/movies", &heat(), &bases, &[]).await, Some((movies, 1)));
    }

    #[tokio::test]
    async fn a_synologys_volumes_are_listed_in_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["volume10", "volumeSATA1", "volume2", "volumeUSB1", "volume1", "volumes", "volume1x", "volumeUSB"]
        {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        std::fs::write(dir.path().join("volume3"), b"").unwrap();
        let names: Vec<_> = volumes(dir.path()).await.iter().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["volume1", "volume2", "volume10", "volumeUSB1", "volumeSATA1"]);
    }

    #[tokio::test]
    async fn the_most_specific_folder_wins_a_tie() {
        let dir = tempfile::tempdir().unwrap();
        let general = dir.path().join("movies");
        let specific = dir.path().join("data").join("media").join("movies");
        put_heat(&general);
        put_heat(&specific);
        let found = look_for("/data/media/movies", &heat(), &[dir.path().to_owned()], &[]).await;
        assert_eq!(found, Some((specific, 1)));
        // More of Plex's files beats a more specific path.
        std::fs::write(general.join("Ronin (1998).mkv"), b"ronin").unwrap();
        let mut samples = heat();
        samples.push(Sample { under: vec!["Ronin (1998).mkv".into()], size: 5 });
        let found = look_for("/data/media/movies", &samples, &[dir.path().to_owned()], &[]).await;
        assert_eq!(found, Some((general, 2)));
    }

    #[tokio::test]
    async fn no_more_folders_are_looked_under_than_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let (outer, inner) = (dir.path().join("outer"), dir.path().join("inner"));
        put_heat(&outer.join("sub").join("movies"));
        put_heat(&inner.join("movies"));
        // A base is always looked under; a folder inside one only within
        // the cap.
        let bases = [outer.clone()];
        assert_eq!(look_for_within("/data/media/movies", &heat(), &bases, &[], 0).await, None);
        assert_eq!(
            look_for_within("/data/media/movies", &heat(), &bases, &[], 1).await,
            Some((outer.join("sub").join("movies"), 1))
        );
        let bases = [outer, inner.clone()];
        assert_eq!(
            look_for_within("/data/media/movies", &heat(), &bases, &[], 0).await,
            Some((inner.join("movies"), 1))
        );
    }

    #[tokio::test]
    async fn a_folder_in_a_library_wins_a_tie() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("media").join("movies");
        let elsewhere = dir.path().join("volume1").join("data").join("media").join("movies");
        put_heat(&library);
        put_heat(&elsewhere);
        let bases = [dir.path().to_owned()];
        assert_eq!(look_for("/data/media/movies", &heat(), &bases, &[]).await, Some((elsewhere, 1)));
        let held = [dir.path().join("media")];
        assert_eq!(look_for("/data/media/movies", &heat(), &bases, &held).await, Some((library, 1)));
    }

    /// Elsewhere a colon is a letter of a name; on Windows it never is.
    #[test]
    #[cfg(not(windows))]
    fn a_name_with_a_colon_is_joined() {
        assert_eq!(
            ends("/mnt/Anime: Subbed"),
            [vec!["mnt".to_owned(), "Anime: Subbed".to_owned()], vec!["Anime: Subbed".to_owned()]]
        );
    }

    #[test]
    #[cfg(windows)]
    fn a_name_with_a_colon_is_never_joined_on_windows() {
        assert!(ends("/mnt/Anime: Subbed").is_empty());
    }

    #[test]
    fn a_drive_letter_is_never_joined_under_a_folder() {
        assert_eq!(
            ends("C:\\Media\\Movies"),
            [vec!["Media".to_owned(), "Movies".to_owned()], vec!["Movies".to_owned()]]
        );
        assert_eq!(ends("/data/../movies"), [vec!["movies".to_owned()]]);
    }

    #[tokio::test]
    async fn a_windows_folder_is_found_without_its_drive() {
        let dir = tempfile::tempdir().unwrap();
        let movies = dir.path().join("Media").join("Movies");
        put_heat(&movies);
        // A folder named `C:` is never looked in. (On Windows, joining
        // `C:` would leave the temporary folder.)
        #[cfg(unix)]
        put_heat(&dir.path().join("C:").join("Media").join("Movies"));
        let found = look_for("C:\\Media\\Movies", &heat(), &[dir.path().to_owned()], &[]).await;
        assert_eq!(found, Some((movies, 1)));
    }
}
