//! Which NFO a video takes (scanning.md#sidecars): by name, beside the
//! file or its stack, else in a folder that holds one movie or its show's.
//! [`crate::nfo`] reads what it says.

use std::collections::{HashMap, HashSet};

use sources_api::Entry;

use crate::kinds::Kind;
use crate::{episodes, names, subtitles};

/// A location's NFO files, by their paths as [`names::fold_file`] makes
/// them, and the folders that hold one movie, whose `movie.nfo` is that
/// movie's.
pub(crate) struct Listed<'a> {
    pub(crate) by_path: &'a HashMap<String, Vec<Entry>>,
    pub(crate) one_movie: &'a HashSet<&'a str>,
    pub(crate) kind: Kind,
    pub(crate) max_year: i32,
}

/// The NFO a video at `path` takes (scanning.md#sidecars): `<name>.nfo`
/// beside it, else its stack's (`Heat.nfo` for `Heat.cd1.mkv`), else
/// `movie.nfo` in its folder when that holds one movie, below the
/// location's root. Files' names are compared as [`names::fold`] makes them,
/// the one written the same first; folders' as they're written.
pub(crate) fn nfo_for<'a>(listed: &Listed<'a>, path: &str) -> Option<&'a Entry> {
    if listed.by_path.is_empty() {
        return None;
    }
    let (folder, file) = subtitles::split(path);
    let beside = at(listed, folder, &format!("{}.nfo", subtitles::stem(file)))
        .or_else(|| at(listed, folder, &format!("{}.nfo", listed.kind.stack_stem(path))));
    match listed.kind {
        Kind::Movies => {
            beside.or_else(|| listed.one_movie.contains(folder).then(|| at(listed, folder, "movie.nfo")).flatten())
        }
        // An episode without its own takes its show folder's.
        Kind::Shows => beside.or_else(|| show_nfo_for(listed, path)),
    }
}

/// The NFO in `folder` called `name`, else the first by name of those named
/// alike.
fn at<'a>(listed: &Listed<'a>, folder: &str, name: &str) -> Option<&'a Entry> {
    let wanted = subtitles::join(folder, name);
    let found = listed.by_path.get(&names::fold_file(&wanted))?;
    found.iter().min_by_key(|e| (names::unlike(e.path.as_str(), &wanted), e.path.as_str()))
}

/// The `tvshow.nfo` in the show folder of the episode at `path`.
pub(crate) fn show_nfo_for<'a>(listed: &Listed<'a>, path: &str) -> Option<&'a Entry> {
    let show = episodes::parse_episode(path, listed.max_year).show_folder;
    if show.is_empty() {
        return None;
    }
    at(listed, &show, "tvshow.nfo")
}

#[cfg(test)]
mod tests {
    use sources_api::{EntryKind, SourcePath};

    use super::*;

    /// The NFO each of `videos` takes of those at `nfos`. Listed, not on a
    /// disk: not every one can hold two names that differ only in case.
    fn taken(kind: Kind, nfos: &[&str], videos: &[&str]) -> Vec<Option<String>> {
        let mut by_path: HashMap<String, Vec<Entry>> = HashMap::new();
        for path in nfos {
            let entry = Entry {
                path: SourcePath::new(*path).unwrap(),
                kind: EntryKind::File,
                size: 10,
                modified: None,
                version: None,
                drive: None,
            };
            by_path.entry(names::fold_file(path)).or_default().push(entry);
        }
        let one_movie = videos.iter().filter_map(|path| Some(path.rsplit_once('/')?.0)).collect();
        let listed = Listed { by_path: &by_path, one_movie: &one_movie, kind, max_year: 2028 };
        videos.iter().map(|path| nfo_for(&listed, path).map(|e| e.path.as_str().to_owned())).collect()
    }

    #[test]
    fn a_stacks_nfo_in_its_own_case_comes_first() {
        let nfos = ["Films/HEAT.nfo", "Films/Heat.nfo", "Films/heat.nfo", "Films/ΤΕΛΟΣ.nfo", "Films/Τελος.nfo"];
        for kind in [Kind::Movies, Kind::Shows] {
            let of = |video: &str| taken(kind, &nfos, &[video]).remove(0);
            assert_eq!(of("Films/Heat - cd1.avi").as_deref(), Some("Films/Heat.nfo"));
            assert_eq!(of("Films/Τελος - cd1.avi").as_deref(), Some("Films/Τελος.nfo"));
            assert_eq!(of("Films/ΤΕΛΟΣ - cd1.avi").as_deref(), Some("Films/ΤΕΛΟΣ.nfo"));
            assert_eq!(of("Films/τελος - cd1.avi").as_deref(), Some("Films/ΤΕΛΟΣ.nfo"), "else the first by name");
            let discs = ["Films/HEAT - cd2.avi", "Films/Heat - cd1.avi"];
            assert_eq!(taken(kind, &nfos[..1], &discs), vec![Some("Films/HEAT.nfo".to_owned()); 2], "the only one");
            let own = ["Films/Heat.nfo", "Films/heat - CD1.nfo"];
            assert_eq!(taken(kind, &own, &["Films/Heat - cd1.avi"]), [Some(own[1].to_owned())], "a disc's own first");
        }
    }

    #[test]
    fn its_own_case_comes_first_however_its_accents_are_written() {
        let nfos = ["F/AME\u{301}LIE.nfo", "F/Ame\u{301}lie.nfo", "F/Am\u{e9}lie.nfo"];
        let video = ["F/Am\u{e9}lie.mkv"];
        assert_eq!(taken(Kind::Movies, &nfos, &video), [Some(nfos[2].to_owned())]);
        assert_eq!(taken(Kind::Movies, &nfos[..2], &video), [Some(nfos[1].to_owned())]);
        assert_eq!(taken(Kind::Movies, &nfos[..1], &video), [Some(nfos[0].to_owned())]);
    }

    #[test]
    fn another_folders_nfo_is_none_of_its() {
        let videos = ["Films/IT/IT.mkv", "Films/It/It.mkv"];
        for nfo in ["Films/It/It.nfo", "Films/It/movie.nfo"] {
            assert_eq!(taken(Kind::Movies, &[nfo], &videos), [None, Some(nfo.to_owned())]);
        }
        let videos = ["LOST/Season 1/Lost S01E01.mkv", "Lost/Season 1/Lost S01E01.mkv"];
        for nfo in ["Lost/tvshow.nfo", "Lost/Season 1/lost s01e01.nfo"] {
            assert_eq!(taken(Kind::Shows, &[nfo], &videos), [None, Some(nfo.to_owned())]);
        }
    }
}
