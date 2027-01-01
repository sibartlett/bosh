//! Finding Plex's folders on this server (moving-in.md#finding-plexs-folders):
//! Plex and this server often see the same files at different paths. A
//! folder is taken only when one of Plex's files is there with the same
//! size; names compare after Unicode normalization and case folding.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use scan::names::fold;
use unicode_normalization::UnicodeNormalization;

/// Files of a Plex folder checked at most.
pub const SAMPLES_AT_MOST: usize = 20;
/// Folders inside the bases looked under at most when looking for one
/// of Plex's, each by every end of its path; the bases themselves always
/// are.
const CANDIDATES_AT_MOST: usize = 400;
/// What looking for one of Plex's folders asks of the disk at most, and
/// then checking what it found: each path checked counts, and each folder
/// listed by its size, however deep Plex's path.
const WORK_AT_MOST: usize = 20_000;
/// Names of a folder listed that count as one path checked.
const NAMES_A_UNIT: usize = 256;
/// Names kept, of all the folders read while a plan looks.
const LISTED_KEPT_AT_MOST: usize = 200_000;
/// Names of a folder read at most, to find one whose case or form
/// differs.
const LISTED_AT_MOST: usize = 2_000;
/// Folders mounted into the server's container looked under at most.
const MOUNTS_AT_MOST: usize = 64;

/// Whether `path` is `root` or under it, names compared as [`fold`]
/// does: a root kept in one spelling holds a path found in another.
pub fn within(path: &Path, root: &Path) -> bool {
    let mut names = path.components();
    root.components().all(|r| {
        names.next().is_some_and(|p| {
            p == r
                || matches!((p.as_os_str().to_str(), r.as_os_str().to_str()), (Some(a), Some(b)) if fold(a) == fold(b))
        })
    })
}

/// Folders' names, each folder read once while a plan looks for Plex's
/// folders; at most [`LISTED_KEPT_AT_MOST`] names in all, the rest read
/// each time.
#[derive(Debug, Default)]
pub struct Listed {
    names: HashMap<PathBuf, Vec<(String, OsString)>>,
    kept: usize,
    last: Option<(PathBuf, Vec<(String, OsString)>)>,
}

impl Listed {
    /// Keeps `dir`'s names; past the limit, only until the next folder
    /// read.
    fn keep(&mut self, dir: &Path, names: Vec<(String, OsString)>) {
        if self.kept + names.len() > LISTED_KEPT_AT_MOST {
            self.last = Some((dir.to_owned(), names));
            return;
        }
        self.kept += names.len();
        self.names.insert(dir.to_owned(), names);
    }

    fn get(&self, dir: &Path) -> Option<&Vec<(String, OsString)>> {
        self.names.get(dir).or_else(|| self.last.as_ref().filter(|(d, _)| d == dir).map(|(_, names)| names))
    }
}

/// The disk asked, up to a budget ([`WORK_AT_MOST`]).
struct Disk<'a> {
    left: usize,
    listed: &'a mut Listed,
}

impl<'a> Disk<'a> {
    fn new(at_most: usize, listed: &'a mut Listed) -> Self {
        Self { left: at_most, listed }
    }

    fn spend(&mut self, units: usize) -> bool {
        if self.left < units {
            self.left = 0;
            return false;
        }
        self.left -= units;
        true
    }

    /// `name` in `dir`: as written, else the one whose name folds the
    /// same.
    async fn child(&mut self, dir: &Path, name: &str) -> Option<PathBuf> {
        if !self.spend(1) {
            return None;
        }
        let exact = dir.join(name);
        if tokio::fs::metadata(&exact).await.is_ok() {
            return Some(exact);
        }
        if !self.list(dir).await {
            return None;
        }
        let wanted = fold(name);
        let found = self.listed.get(dir)?.iter().find(|(folded, _)| *folded == wanted)?;
        Some(dir.join(&found.1))
    }

    /// Reads `dir`'s names once, if the budget allows: whether they're
    /// read.
    async fn list(&mut self, dir: &Path) -> bool {
        if self.listed.get(dir).is_some() {
            return true;
        }
        if self.left == 0 {
            return false;
        }
        let mut names = Vec::new();
        if let Ok(mut read) = tokio::fs::read_dir(dir).await {
            while let Ok(Some(entry)) = read.next_entry().await {
                if names.len() >= LISTED_AT_MOST {
                    break;
                }
                let name = entry.file_name();
                if let Some(text) = name.to_str() {
                    names.push((fold(text), name));
                }
            }
        }
        let units = 1 + names.len() / NAMES_A_UNIT;
        self.listed.keep(dir, names);
        self.spend(units)
    }

    /// `path`, found, as the disk spells it: where a disk that ignores case
    /// (macOS, a share) opened Plex's spelling, each name as listed. A name
    /// listed as written, or a folder whose names weren't all read, keeps
    /// its own.
    async fn spelled(&mut self, path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for part in path.components() {
            let std::path::Component::Normal(name) = part else {
                out.push(part);
                continue;
            };
            let Some(text) = name.to_str() else {
                out.push(name);
                continue;
            };
            let _ = self.list(&out).await;
            let listed = self.listed.get(&out).filter(|names| names.len() < LISTED_AT_MOST);
            let disk = listed.and_then(|names| {
                if names.iter().any(|(_, n)| n == name) {
                    return None;
                }
                let wanted = fold(text);
                names.iter().find(|(folded, _)| *folded == wanted).map(|(_, n)| n.clone())
            });
            out.push(disk.unwrap_or_else(|| name.to_owned()));
        }
        out
    }

    /// `names` under `base`, each found as [`Disk::child`] finds it.
    async fn resolve(&mut self, base: &Path, names: &[String]) -> Option<PathBuf> {
        let mut path = base.to_owned();
        for name in names {
            path = self.child(&path, name).await?;
        }
        Some(path)
    }

    /// How many of `samples` are under `folder` with their sizes.
    async fn check(&mut self, folder: &Path, samples: &[Sample]) -> usize {
        let mut found = 0;
        for sample in samples.iter().take(SAMPLES_AT_MOST) {
            let Some(path) = self.resolve(folder, &sample.under).await else { continue };
            if let Ok(meta) = tokio::fs::metadata(&path).await
                && meta.is_file()
                && i64::try_from(meta.len()).is_ok_and(|len| len == sample.size)
            {
                found += 1;
            }
        }
        found
    }
}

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
    let same = folder.iter().zip(&file).all(|(a, b)| a == b || fold(a) == fold(b));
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

/// How many of `samples` are under `folder` here with their sizes, their
/// names compared as [`fold`] does.
pub async fn check(folder: &Path, samples: &[Sample], listed: &mut Listed) -> usize {
    Disk::new(WORK_AT_MOST, listed).check(folder, samples).await
}

/// `names` under `base` here, each the one as written or whose name
/// folds the same ([`derived`]'s folders), as the disk spells them.
pub async fn resolve(base: &Path, names: &[String], listed: &mut Listed) -> Option<PathBuf> {
    let mut disk = Disk::new(WORK_AT_MOST, listed);
    let path = disk.resolve(base, names).await?;
    Some(disk.spelled(&path).await)
}

/// `path` as the disk spells it ([`Disk::spelled`]).
pub async fn spelled(path: &Path, listed: &mut Listed) -> PathBuf {
    Disk::new(WORK_AT_MOST, listed).spelled(path).await
}

/// Where this server sees Plex's `plex_path`, given the folders a
/// folder found there answers for (`known`, `(Plex's, this server's)`):
/// one answer says where the others are too, when the two differ only at
/// the start (`/data/media/movies` at `/media/movies` puts
/// `/data/media/tv` at `/media/tv`): each as a folder here and the names
/// under it, as Plex spells them.
pub fn derived(plex_path: &str, known: &[(String, String)]) -> Vec<(PathBuf, Vec<String>)> {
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
            && fold(&plex[plex.len() - 1 - shared]) == fold(&here_names[here_names.len() - 1 - shared])
        {
            shared += 1;
        }
        let plex_start = &plex[..plex.len() - shared];
        if target.len() < plex_start.len() || !target.iter().zip(plex_start).all(|(a, b)| fold(a) == fold(b)) {
            continue;
        }
        let mut base = here.clone();
        for _ in 0..shared {
            base.pop();
        }
        let path = (base, target[plex_start.len()..].to_vec());
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// The folders to look under for one of Plex's: a Synology's volumes
/// (`/volume1`, `/volumeUSB1`, …), those this server's libraries are in,
/// the usual places media is kept, the home folder and the folders
/// mounted into the server's container; and the folders inside them.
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
    if let Ok(table) = tokio::fs::read_to_string("/proc/self/mountinfo").await {
        for mount in mount_points(&table) {
            if tokio::fs::metadata(&mount).await.is_ok_and(|m| m.is_dir()) {
                add(mount);
            }
        }
    }
    bases
}

/// The folders mounted on Linux (`/proc/self/mountinfo`'s lines) that may
/// hold media: neither the system's own (`/proc`, `/etc/hosts`…) nor of a
/// kind that holds no files of its own; at most [`MOUNTS_AT_MOST`].
fn mount_points(table: &str) -> Vec<PathBuf> {
    const KINDS: &[&str] = &[
        "proc",
        "sysfs",
        "tmpfs",
        "devtmpfs",
        "devpts",
        "cgroup",
        "cgroup2",
        "mqueue",
        "overlay",
        "securityfs",
        "debugfs",
        "tracefs",
        "pstore",
        "bpf",
        "autofs",
        "hugetlbfs",
        "fusectl",
        "configfs",
        "binfmt_misc",
        "nsfs",
        "ramfs",
        "rpc_pipefs",
        "efivarfs",
        "selinuxfs",
        "squashfs",
    ];
    const SYSTEM: &[&str] =
        &["/proc", "/sys", "/dev", "/run", "/boot", "/etc", "/usr", "/lib", "/bin", "/sbin", "/snap"];
    let mut points: Vec<PathBuf> = Vec::new();
    for line in table.lines() {
        // id parent major:minor root mount-point options [optional…] - kind source options
        let (before, after) = line.split_once(" - ").unwrap_or((line, ""));
        let Some(point) = before.split(' ').nth(4) else { continue };
        let kind = after.split(' ').next().unwrap_or("");
        if KINDS.contains(&kind) || point == "/" {
            continue;
        }
        let point = unescape(point);
        if SYSTEM.iter().any(|s| point == *s || point.starts_with(&format!("{s}/"))) {
            continue;
        }
        let point = PathBuf::from(point);
        if !points.contains(&point) {
            points.push(point);
        }
        if points.len() >= MOUNTS_AT_MOST {
            break;
        }
    }
    points
}

/// A mount point as `mountinfo` writes it: a space, tab, newline or
/// backslash as `\` and its three octal digits.
fn unescape(point: &str) -> String {
    let bytes = point.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && let Some(code) = point.get(i + 1..i + 4).and_then(|d| u8::from_str_radix(d, 8).ok())
        {
            out.push(code);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
    listed: &mut Listed,
) -> Option<(PathBuf, usize)> {
    look_for_within(plex_path, samples, (bases, held), CANDIDATES_AT_MOST, WORK_AT_MOST, listed).await
}

async fn look_for_within(
    plex_path: &str,
    samples: &[Sample],
    (bases, held): (&[PathBuf], &[PathBuf]),
    at_most: usize,
    work: usize,
    listed: &mut Listed,
) -> Option<(PathBuf, usize)> {
    let mut disk = Disk::new(work, listed);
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
    // By their folded paths: one folder a disk that ignores case opens by
    // two spellings is one candidate.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for folder in &folders {
        for end in &ends {
            let Some(path) = disk.resolve(folder, end).await else { continue };
            let key = fold(&path.to_string_lossy());
            match seen.get(&key) {
                Some(&i) => candidates[i].1 = candidates[i].1.max(end.len()),
                None => {
                    seen.insert(key, candidates.len());
                    candidates.push((path, end.len()));
                }
            }
        }
    }
    // Checking what was found has a budget of its own.
    disk.left = work;
    let mut best: Option<(PathBuf, (usize, bool, usize))> = None;
    for (candidate, depth) in candidates {
        if !tokio::fs::metadata(&candidate).await.is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let found = disk.check(&candidate, samples).await;
        if found == 0 {
            continue;
        }
        // As the disk spells it, to tell whether a library here holds it.
        let candidate = disk.spelled(&candidate).await;
        let rank = (found, held.iter().any(|root| within(&candidate, root)), depth);
        if best.as_ref().is_none_or(|(_, best)| rank > *best) {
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
    fn a_root_holds_a_path_spelled_another_way() {
        let root = Path::new("/Volumes/media/Movies");
        assert!(within(Path::new("/Volumes/Media/Movies/Heat.mkv"), root));
        assert!(within(Path::new("/Volumes/media/Movies"), root));
        assert!(!within(Path::new("/Volumes/Media/TV"), root));
        assert!(!within(Path::new("/Volumes/Media"), root));
    }

    #[test]
    fn one_answer_says_where_the_others_are() {
        let known = vec![("/data/media/movies".to_owned(), "/media/movies".to_owned())];
        assert_eq!(
            derived("/data/media/tv", &known),
            [(PathBuf::from("/"), vec!["media".to_owned(), "tv".to_owned()])]
        );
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
        let (found, n) = look_for("/data/media/movies", &samples, &bases, &[], &mut Listed::default()).await.unwrap();
        assert_eq!((found, n), (movies.clone(), 1));
        let wrong = vec![Sample { under: vec!["Heat (1995).mkv".into()], size: 5 }];
        assert_eq!(
            look_for("/data/media/movies", &wrong, &bases, &[], &mut Listed::default()).await,
            None,
            "the size must be the same"
        );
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
        let found =
            look_for("/data/media/movies", &heat(), &[dir.path().to_owned()], &[], &mut Listed::default()).await;
        assert_eq!(found, Some((movies.clone(), 1)));
        // A volume as a base of its own.
        let bases = volumes(dir.path()).await;
        assert_eq!(bases, [dir.path().join("volume1")]);
        assert_eq!(
            look_for("/data/media/movies", &heat(), &bases, &[], &mut Listed::default()).await,
            Some((movies, 1))
        );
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
        let found =
            look_for("/data/media/movies", &heat(), &[dir.path().to_owned()], &[], &mut Listed::default()).await;
        assert_eq!(found, Some((specific, 1)));
        // More of Plex's files beats a more specific path.
        std::fs::write(general.join("Ronin (1998).mkv"), b"ronin").unwrap();
        let mut samples = heat();
        samples.push(Sample { under: vec!["Ronin (1998).mkv".into()], size: 5 });
        let found =
            look_for("/data/media/movies", &samples, &[dir.path().to_owned()], &[], &mut Listed::default()).await;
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
        assert_eq!(
            look_for_within("/data/media/movies", &heat(), (&bases, &[]), 0, WORK_AT_MOST, &mut Listed::default())
                .await,
            None
        );
        assert_eq!(
            look_for_within("/data/media/movies", &heat(), (&bases, &[]), 1, WORK_AT_MOST, &mut Listed::default())
                .await,
            Some((outer.join("sub").join("movies"), 1))
        );
        let bases = [outer, inner.clone()];
        assert_eq!(
            look_for_within("/data/media/movies", &heat(), (&bases, &[]), 0, WORK_AT_MOST, &mut Listed::default())
                .await,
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
        assert_eq!(
            look_for("/data/media/movies", &heat(), &bases, &[], &mut Listed::default()).await,
            Some((elsewhere, 1))
        );
        let held = [dir.path().join("media")];
        assert_eq!(
            look_for("/data/media/movies", &heat(), &bases, &held, &mut Listed::default()).await,
            Some((library, 1))
        );
    }

    #[tokio::test]
    async fn names_compare_after_normalization_and_case_folding() {
        let dir = tempfile::tempdir().unwrap();
        // Decomposed, as macOS writes it; Plex's path composed, in another case.
        let movies = dir.path().join("Media").join("Ame\u{301}lie");
        std::fs::create_dir_all(&movies).unwrap();
        std::fs::write(movies.join("Heat (1995).MKV"), b"heat").unwrap();
        let samples = vec![Sample { under: vec!["heat (1995).mkv".into()], size: 4 }];
        let found =
            look_for("/data/media/AM\u{c9}LIE", &samples, &[dir.path().to_owned()], &[], &mut Listed::default()).await;
        let (found, n) = found.expect("found whatever the case and form");
        assert_eq!(n, 1);
        assert_eq!(fold(found.file_name().unwrap().to_str().unwrap()), fold("am\u{e9}lie"));
        assert_eq!(check(&movies, &samples, &mut Listed::default()).await, 1);
        let names = vec!["MEDIA".to_owned(), "AM\u{c9}LIE".to_owned()];
        let resolved = resolve(dir.path(), &names, &mut Listed::default()).await;
        assert_eq!(resolved.as_deref(), Some(movies.as_path()), "a derived folder's names as the disk spells them");
        let greek = (Path::new("/media/ΤΑΙΝΙΕΣ/Heat.mkv"), Path::new("/media/Ταινιες"));
        assert!(within(greek.0, greek.1), "a final sigma as any other");
        assert_eq!(derived("/DATA/media/tv", &[("/data/Media/movies".into(), "/srv/media/movies".into())]).len(), 1);
    }

    #[tokio::test]
    async fn the_work_is_capped_however_deep_plexs_path() {
        let dir = tempfile::tempdir().unwrap();
        let movies = dir.path().join("a").join("b").join("c").join("d").join("movies");
        put_heat(&movies);
        let deep = "/a/b/c/d/movies";
        let bases = [dir.path().to_owned()];
        assert_eq!(
            look_for_within(deep, &heat(), (&bases, &[]), 0, WORK_AT_MOST, &mut Listed::default()).await,
            Some((movies, 1))
        );
        assert_eq!(
            look_for_within(deep, &heat(), (&bases, &[]), 0, 3, &mut Listed::default()).await,
            None,
            "it stops at the cap"
        );
    }

    #[test]
    fn mounted_folders_are_read_from_the_mount_table() {
        let table = "\
22 1 0:21 / /proc rw,nosuid - proc proc rw
23 1 0:22 / / rw,relatime - overlay overlay rw
24 23 8:1 /srv/films /media/films rw,relatime - ext4 /dev/sda1 rw
25 23 8:1 /etc/hosts /etc/hosts rw - ext4 /dev/sda1 rw
26 23 0:44 / /mnt/My\\040Shows rw shared:4 - fuse.shfs shfs rw
27 23 0:45 / /dev/shm rw - tmpfs shm rw
28 23 8:1 /srv/films /media/films rw,relatime - ext4 /dev/sda1 rw
";
        assert_eq!(mount_points(table), [PathBuf::from("/media/films"), PathBuf::from("/mnt/My Shows")]);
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
        let found = look_for("C:\\Media\\Movies", &heat(), &[dir.path().to_owned()], &[], &mut Listed::default()).await;
        assert_eq!(found, Some((movies, 1)));
    }
}
