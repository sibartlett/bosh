//! Drives mounted at folders inside a location (scanning.md#finding-changes):
//! which of those the catalog knows a scan found there, which are away, and
//! which missing files are held for one that is.
//!
//! A drive that's unplugged leaves an empty folder, none at all, or another
//! drive in its place, and only the first of those looks like its files
//! were deleted. So a drive counts as there only on evidence: its identity
//! is one last seen here, with files on it, or, where either can't be told,
//! a file last seen on it is where it was, as large as it was. Anything
//! else keeps its files.

use std::collections::{HashMap, HashSet};

use catalog::{KnownDrive, KnownFile};
use sources_api::{Drive, SourcePath};
use uuid::Uuid;

/// A drive a listing found.
pub(crate) struct Mounted {
    pub path: SourcePath,
    pub drive: Drive,
    /// Any file at all is on it.
    pub files: bool,
    /// A movie or an episode is.
    pub media: bool,
}

impl Mounted {
    pub fn new(path: SourcePath, drive: Drive) -> Self {
        Self { path, drive, files: false, media: false }
    }
}

/// The deepest of the folders `at` that `path` is inside, by its place.
pub(crate) fn within<'a>(folders: impl Iterator<Item = &'a str>, path: &str) -> Option<usize> {
    folders
        .enumerate()
        .filter(|(_, at)| path.strip_prefix(at).is_some_and(|rest| rest.starts_with('/')))
        .max_by_key(|(_, at)| at.len())
        .map(|(n, _)| n)
}

/// The drives a scan found, against those the catalog knows.
#[derive(Debug, Default)]
pub(crate) struct Drives {
    /// Those there now, new ones among them.
    pub there: Vec<KnownDrive>,
    /// Files listed whose drive isn't the one they were last seen on.
    pub changed: Vec<(Uuid, Option<Uuid>)>,
    /// Those of them still marked missing: they keep the drive they're held
    /// for, or that they aren't held, until they're marked as back.
    pub returning: Vec<(Uuid, Option<Uuid>)>,
    /// The known files on each drive there.
    listed: HashMap<Uuid, usize>,
}

impl Drives {
    /// Works out which drives are there from what was `mounted`, the drives
    /// and files `known`, and the size of each path `listed`.
    pub fn found(
        mounted: &[Mounted],
        known: &[KnownDrive],
        files: &[KnownFile],
        listed: impl Fn(&str) -> Option<i64>,
        new_id: impl Fn() -> Uuid,
    ) -> Self {
        let present: Vec<(&KnownFile, i64)> = files.iter().filter_map(|k| Some((k, listed(&k.path)?))).collect();
        // Another drive may have a file by the same name.
        let mut seen: HashMap<Uuid, usize> = HashMap::new();
        for drive in present.iter().filter(|(k, size)| k.size == *size).filter_map(|(k, _)| k.drive) {
            *seen.entry(drive).or_default() += 1;
        }
        // By identity first, at its folder or else at another it was moved
        // to; then, of those that can't be told apart so, by their files.
        let mut taken: Vec<Option<Uuid>> = vec![None; mounted.len()];
        for anywhere in [false, true] {
            for (n, m) in mounted.iter().enumerate().filter(|(_, m)| m.files && m.drive.identity.is_some()) {
                if taken[n].is_none() {
                    taken[n] = known
                        .iter()
                        .filter(|d| d.identity == m.drive.identity && (anywhere || d.path == m.path.as_str()))
                        .find(|d| !taken.contains(&Some(d.id)))
                        .map(|d| d.id);
                }
            }
        }
        for (n, m) in mounted.iter().enumerate() {
            if taken[n].is_none() {
                taken[n] = known
                    .iter()
                    .filter(|d| d.path == m.path.as_str() && !taken.contains(&Some(d.id)))
                    .filter(|d| d.identity.is_none() || m.drive.identity.is_none())
                    .filter_map(|d| Some((*seen.get(&d.id)?, d.id)))
                    .max()
                    .map(|(_, id)| id);
            }
        }
        let there: Vec<KnownDrive> = mounted
            .iter()
            .zip(taken)
            .filter_map(|(m, id)| {
                let id = id.or_else(|| m.media.then(&new_id))?;
                Some(KnownDrive { id, path: m.path.as_str().to_owned(), identity: m.drive.identity.clone() })
            })
            .collect();
        let mut found = Self { there, ..Self::default() };
        for (k, _) in present {
            let now = found.count(&k.path);
            if now != k.drive {
                if k.missing { &mut found.returning } else { &mut found.changed }.push((k.id, now));
            }
        }
        found
    }

    /// Counts a known file, listed or moved to `path`, on the drive there
    /// that it's in.
    pub fn count(&mut self, path: &str) -> Option<Uuid> {
        let drive = self.there[within(self.there.iter().map(|d| d.path.as_str()), path)?].id;
        *self.listed.entry(drive).or_default() += 1;
        Some(drive)
    }

    /// Which of the `absent` files, not listed and not moved, are held:
    /// those whose drive is away, or there without so many of its files
    /// that they may be what's away (`many`, of the files missing and all
    /// of them).
    pub fn held(&self, absent: &[&KnownFile], many: impl Fn(usize, usize) -> bool) -> HashSet<Uuid> {
        let mut missing: HashMap<Uuid, usize> = HashMap::new();
        for drive in absent.iter().filter_map(|k| k.drive) {
            *missing.entry(drive).or_default() += 1;
        }
        absent
            .iter()
            .filter(|k| {
                k.drive.is_some_and(|drive| {
                    let gone = missing.get(&drive).copied().unwrap_or_default();
                    let listed = self.listed.get(&drive).copied().unwrap_or_default();
                    !self.there.iter().any(|d| d.id == drive) || many(gone, gone + listed)
                })
            })
            .map(|k| k.id)
            .collect()
    }
}
