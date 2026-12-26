//! What Activity → Tasks is told of scans (web.md#activity): what each did,
//! for its record, and which locations' failures still stand.

use catalog::Catalog;
use jobs::{JobCx, SourceState, Sources};

use crate::{Scanned, scanned_kinds};

/// Says what a scan did, for its record. One that changed nothing (a
/// walk that found the folder as it was, a location offline, files still
/// being written, folders that stay unreadable) found nothing to do:
/// re-scans every few minutes aren't kept as runs. A folder that has just
/// become unreadable is a failure, kept once: the location keeps which
/// its last scan couldn't read.
pub(crate) fn scanned(job: &JobCx, s: &Scanned) {
    let parts = [
        (s.added as u64, "added", "added"),
        (s.changed as u64, "changed", "changed"),
        (s.moved as u64, "moved", "moved"),
        (s.returned as u64, "back", "back"),
        (s.removed, "removed", "removed"),
        (s.missing as u64, "missing", "missing"),
        (s.nfos as u64, "NFO read", "NFOs read"),
        (s.artwork as u64, "picture", "pictures"),
        (s.subtitles as u64, "subtitle", "subtitles"),
    ];
    let said: Vec<String> =
        parts.iter().filter(|(n, ..)| *n > 0).map(|(n, one, many)| jobs::counted(*n, one, many)).collect();
    let newly = s.newly_unreadable.len();
    // Files still being written, and folders that stay unreadable, are
    // found again by every re-scan: on their own they're nothing new.
    if said.is_empty() && newly == 0 {
        job.nothing_to_do();
        return;
    }
    job.done((s.added + s.changed + s.moved + s.returned) as u64);
    job.failed(newly as u64);
    job.skipped((s.settling + s.unreadable - newly) as u64);
    let mut notes: Vec<_> = (!said.is_empty()).then(|| format!("Files: {}", said.join(", "))).into_iter().collect();
    if s.settling > 0 {
        notes.push(jobs::counted(s.settling as u64, "file still being written", "files still being written"));
    }
    if let Some((first, more)) = s.newly_unreadable.split_first() {
        // Said alone by a scan that found nothing else.
        let cant = if notes.is_empty() { "Can't" } else { "can't" };
        notes.push(match more.len() {
            0 => format!("{cant} read {first}"),
            n => format!("{cant} read {first} and {}", jobs::counted(n as u64, "other folder", "other folders")),
        });
    }
    if let n @ 1.. = s.unreadable - newly {
        notes.push(jobs::counted(n as u64, "folder still unreadable", "folders still unreadable"));
    }
    job.summary(notes.join("; "));
}

/// How each location stands, by what its scans keep on it, as one that
/// changed nothing isn't kept as a run: when it was last scanned to the end,
/// and how many folders in it couldn't be read then. One that's offline is
/// said as that, once it's been looked at: its earlier failures are over.
/// None when the locations can't be known now.
pub(crate) async fn sources(catalog: &Catalog) -> Option<Sources> {
    let mut states = Vec::new();
    for kind in scanned_kinds() {
        let locations = catalog
            .locations_of_kind(kind)
            .await
            .inspect_err(|err| tracing::warn!("which folders couldn't be scanned isn't known: {err}"))
            .ok()?;
        states.extend(locations.into_iter().map(|l| SourceState {
            subject: l.location.to_string(),
            read: if l.reachable { l.scanned_at } else { l.walked_at },
            unread: if l.reachable { l.unreadable } else { 0 },
        }));
    }
    Some(Sources::ByState(states))
}
