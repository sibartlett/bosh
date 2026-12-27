//! Which NFO a video takes (scanning.md#sidecars): by name, beside the
//! file or its stack, else in a folder that holds one movie or its show's.
//! [`crate::nfo`] reads what it says.

use std::collections::{HashMap, HashSet};

use sources_api::Entry;

use crate::kinds::Kind;
use crate::{episodes, names, subtitles};

/// A location's NFO files, and the folders that hold one movie, whose
/// `movie.nfo` is that movie's.
pub(crate) struct Listed<'a> {
    pub(crate) by_path: &'a HashMap<String, Vec<Entry>>,
    pub(crate) one_movie: &'a HashSet<&'a str>,
    pub(crate) kind: Kind,
    pub(crate) max_year: i32,
}

/// The NFO a video at `path` takes (scanning.md#sidecars): `<name>.nfo`
/// beside it, else its stack's (`Heat.nfo` for `Heat.cd1.mkv`), else
/// `movie.nfo` in its folder when that holds one movie, below the
/// location's root. Names are compared ignoring case, the same case first.
pub(crate) fn nfo_for<'a>(listed: &Listed<'a>, path: &str) -> Option<&'a Entry> {
    if listed.by_path.is_empty() {
        return None;
    }
    let (folder, file) = subtitles::split(path);
    let at = |wanted: String| {
        let found = listed.by_path.get(&names::fold(&wanted))?;
        found.iter().find(|e| e.path.as_str() == wanted).or_else(|| found.iter().min_by(|a, b| a.path.cmp(&b.path)))
    };
    let in_folder = |name: &str| at(if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") });
    let beside = in_folder(&format!("{}.nfo", subtitles::stem(file)))
        .or_else(|| in_folder(&format!("{}.nfo", listed.kind.stack_stem(path))));
    match listed.kind {
        Kind::Movies => beside.or_else(|| listed.one_movie.contains(folder).then(|| in_folder("movie.nfo")).flatten()),
        // An episode without its own takes its show folder's.
        Kind::Shows => beside.or_else(|| show_nfo_for(listed, path)),
    }
}

/// The `tvshow.nfo` in the show folder of the episode at `path`.
pub(crate) fn show_nfo_for<'a>(listed: &Listed<'a>, path: &str) -> Option<&'a Entry> {
    let show = episodes::parse_episode(path, listed.max_year).show_folder;
    if show.is_empty() {
        return None;
    }
    let wanted = format!("{show}/tvshow.nfo");
    let found = listed.by_path.get(&names::fold(&wanted))?;
    found.iter().find(|e| e.path.as_str() == wanted).or_else(|| found.iter().min_by(|a, b| a.path.cmp(&b.path)))
}

#[cfg(test)]
mod tests {
    use sources_api::{EntryKind, SourcePath};

    use super::*;

    /// Not every file system can hold two names that differ only in case.
    #[test]
    fn a_stacks_nfo_in_its_own_case_comes_first() {
        let entry = |path: &str| Entry {
            path: SourcePath::new(path).unwrap(),
            kind: EntryKind::File,
            size: 10,
            modified: None,
            version: None,
            drive: None,
        };
        let mut by_path: HashMap<String, Vec<Entry>> = HashMap::new();
        for path in ["Films/HEAT.nfo", "Films/Heat.nfo", "Films/heat.nfo", "Films/ΤΕΛΟΣ.nfo", "Films/Τελος.nfo"]
        {
            by_path.entry(names::fold(path)).or_default().push(entry(path));
        }
        let one_movie = HashSet::new();
        for kind in [Kind::Movies, Kind::Shows] {
            let listed = Listed { by_path: &by_path, one_movie: &one_movie, kind, max_year: 2028 };
            let of = |path: &str| nfo_for(&listed, path).map(|e| e.path.as_str());
            assert_eq!(of("Films/Heat - cd1.avi"), Some("Films/Heat.nfo"));
            assert_eq!(of("Films/Τελος - cd1.avi"), Some("Films/Τελος.nfo"));
            assert_eq!(of("Films/ΤΕΛΟΣ - cd1.avi"), Some("Films/ΤΕΛΟΣ.nfo"));
            assert_eq!(of("Films/τελος - cd1.avi"), Some("Films/ΤΕΛΟΣ.nfo"), "else the first by name");
        }
    }
}
