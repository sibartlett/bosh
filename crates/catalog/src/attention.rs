//! What needs an administrator in Settings → Libraries
//! (scanning.md#needs-a-match, #errors, #progress): the works waiting for
//! a match with their candidates, marking one as the owner's own, the files
//! the probe couldn't read, each location's facts, forgetting an offline
//! location's files, and how far a library's files have got through
//! identifying and fetching.

use std::collections::HashMap;

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::local::local_artwork;
use crate::matched::{MatchCandidate, as_read, ids_of, owners_copies};
use crate::scanned::{availability, remove_empty_copies};
use crate::search::fold;
use crate::{Access, Catalog, CatalogError, Unmatched, next_seq, now_ms};

/// The most works the waiting list reads; the rest are counted.
pub const WAITING_AT_MOST: usize = 100;
/// The most files with problems listed; the rest are counted.
pub const PROBLEMS_AT_MOST: usize = 200;

/// A work waiting in Needs a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub work: Unmatched,
    pub library: Uuid,
    pub library_name: String,
    /// When the provider was last asked, in milliseconds since 1970.
    pub tried: i64,
    /// The provider asked: `tmdb`.
    pub provider: String,
    /// The best candidates, best first.
    pub candidates: Vec<MatchCandidate>,
    /// Its first copy's first file: the location's root and the file's
    /// path in it.
    pub root: String,
    pub path: String,
    /// How many files its copies have.
    pub files: i64,
    /// Other works waiting whose files are in the same folder, named alike
    /// (the same title and year): a choice can be theirs too.
    pub alike: Vec<Uuid>,
}

/// The works waiting, and how many there are in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaitingList {
    pub items: Vec<Waiting>,
    pub total: usize,
}

/// A file the probe couldn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemFile {
    pub id: Uuid,
    pub library: Uuid,
    pub library_name: String,
    pub location: Uuid,
    pub root: String,
    pub path: String,
    /// What was said when the file couldn't be read for good (FFprobe's
    /// words when it rejected it); `None` when it couldn't be read now
    /// (gone, a share asleep, its permissions).
    pub error: Option<String>,
    /// Why it couldn't be read for good, as a code the client words
    /// ([`crate::ProbeFailure::code`]); `None` for one that failed before
    /// codes were kept, or that couldn't be read now.
    pub error_code: Option<String>,
    /// How many times in a row it couldn't be read now.
    pub tries: i64,
    /// When it's tried again by itself, in milliseconds since 1970.
    pub retry_at: Option<i64>,
    /// Whether it's due to be probed again now, as the prober takes files:
    /// tried again, a scan asked for since, its wait over, or a newer
    /// prober's to read, with its location online; it keeps its problem
    /// until the probe has read it.
    pub retrying: bool,
}

/// The files with problems, and how many there are in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProblemList {
    pub items: Vec<ProblemFile>,
    pub total: i64,
}

/// What trying a file with a problem again did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryProbe {
    /// It's to be probed again: its location, to queue the probe for.
    Queued(Uuid),
    /// Its location is offline: it's tried when that's back.
    Offline,
    /// It has no problem now: read meanwhile, or gone.
    NoProblem,
}

/// What Settings → Libraries shows of a location beside its root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationFacts {
    pub id: Uuid,
    /// Its files there now (not missing).
    pub files: i64,
    /// When its last scan that read it to the end began, in milliseconds
    /// since 1970.
    pub scanned_at: Option<i64>,
    /// Since when it's been offline; `None` while online, or when it went
    /// before that was kept.
    pub offline_since: Option<i64>,
}

/// How far a library's files have got past the scan: those whose work is
/// identified (or waits for the owner), and those whose work's metadata and
/// chosen pictures are fetched (or have nothing to fetch, or were tried).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LibraryCounts {
    pub files: i64,
    pub identified: i64,
    pub fetched: i64,
}

impl Catalog {
    /// The works waiting in Needs a match, in `library` or every library,
    /// newest first: those a search couldn't match on its own.
    pub async fn waiting_works(&self, library: Option<Uuid>) -> Result<WaitingList, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64",
                      lw.library_id AS "library!: Uuid", l.name AS library_name, a.tried, a.provider, a.candidates
               FROM match_attempts a JOIN works w ON w.id = a.work_id
               JOIN library_works lw ON lw.work_id = w.id JOIN libraries l ON l.id = lw.library_id
               WHERE w.origin = 'unidentified' AND (?1 IS NULL OR lw.library_id = ?1)
               ORDER BY COALESCE(lw.added, 0) DESC, w.id DESC"#,
            library
        )
        .fetch_all(&mut *read)
        .await?;
        // Each work's files, for its path and the works named alike beside it.
        let files = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", f.location_id AS "location!: Uuid", l.root, f.path
               FROM match_attempts a JOIN works w ON w.id = a.work_id
               JOIN copies c ON c.work_id = w.id JOIN copy_parts p ON p.copy_id = c.id
               JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
               WHERE w.origin = 'unidentified' AND (?1 IS NULL OR l.library_id = ?1)
               ORDER BY c.added, c.id, p.position"#,
            library
        )
        .fetch_all(&mut *read)
        .await?;
        let mut by_work: HashMap<Uuid, Vec<(Uuid, String, String)>> = HashMap::new();
        for file in files {
            by_work.entry(file.work).or_default().push((file.location, file.root, file.path));
        }
        // Works by the folders their files are in, with their names folded.
        let mut seen = std::collections::HashSet::new();
        let rows: Vec<_> = rows.into_iter().filter(|row| seen.insert(row.id)).collect();
        let named: HashMap<Uuid, (Vec<String>, Option<i64>)> =
            rows.iter().map(|row| (row.id, (fold(&row.title), row.year))).collect();
        let mut in_folder: HashMap<(Uuid, &str), Vec<Uuid>> = HashMap::new();
        for (work, files) in &by_work {
            for (location, _, path) in files {
                let folders = in_folder.entry((*location, folder_of(path))).or_default();
                if !folders.contains(work) {
                    folders.push(*work);
                }
            }
        }
        let total = rows.len();
        let mut items = Vec::with_capacity(total.min(WAITING_AT_MOST));
        for row in rows.into_iter().take(WAITING_AT_MOST) {
            let files = by_work.get(&row.id).map(Vec::as_slice).unwrap_or_default();
            let Some((location, root, path)) = files.first().cloned() else { continue };
            let name = named.get(&row.id);
            let mut alike: Vec<Uuid> = in_folder
                .get(&(location, folder_of(&path)))
                .into_iter()
                .flatten()
                .copied()
                .filter(|other| *other != row.id && named.get(other) == name)
                .collect();
            alike.sort();
            let ids = ids_of(&mut read, row.id).await?;
            items.push(Waiting {
                work: Unmatched {
                    id: row.id,
                    kind: row.kind,
                    title: row.title,
                    year: row.year,
                    ids,
                    revision: row.revision,
                    added: row.added,
                },
                library: row.library,
                library_name: row.library_name,
                tried: row.tried,
                provider: row.provider,
                candidates: MatchCandidate::list_from(&row.candidates),
                root,
                path,
                files: i64::try_from(files.len()).unwrap_or(i64::MAX),
                alike,
            });
        }
        Ok(WaitingList { items, total })
    }

    /// One work waiting in Needs a match; `None` if it isn't (matched,
    /// merged, made the owner's own or gone meanwhile). Only it and the
    /// works waiting in its first file's folder are read.
    pub async fn waiting_work(&self, work: Uuid) -> Result<Option<Waiting>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let row = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64",
                      lw.library_id AS "library!: Uuid", l.name AS library_name, a.tried, a.provider, a.candidates
               FROM match_attempts a JOIN works w ON w.id = a.work_id
               JOIN library_works lw ON lw.work_id = w.id JOIN libraries l ON l.id = lw.library_id
               WHERE w.origin = 'unidentified' AND w.id = ?1
               ORDER BY COALESCE(lw.added, 0) DESC LIMIT 1"#,
            work
        )
        .fetch_optional(&mut *read)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let files = sqlx::query!(
            r#"SELECT f.location_id AS "location!: Uuid", l.root, f.path
               FROM copies c JOIN copy_parts p ON p.copy_id = c.id
               JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1
               ORDER BY c.added, c.id, p.position"#,
            work
        )
        .fetch_all(&mut *read)
        .await?;
        let Some(first) = files.first() else { return Ok(None) };
        let (location, root, path) = (first.location, first.root.clone(), first.path.clone());
        // The works waiting with a file in the same folder, named alike.
        let folder = folder_of(&path);
        let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        let neighbours = sqlx::query!(
            r#"SELECT DISTINCT w.id AS "id!: Uuid", w.title, w.year, f.path
               FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               JOIN works w ON w.id = c.work_id JOIN match_attempts a ON a.work_id = w.id
               WHERE f.location_id = ?1 AND w.origin = 'unidentified' AND w.id != ?2
                 AND substr(f.path, 1, length(?3)) = ?3"#,
            location,
            work,
            prefix
        )
        .fetch_all(&mut *read)
        .await?;
        let name = (fold(&row.title), row.year);
        let mut alike: Vec<Uuid> = neighbours
            .into_iter()
            .filter(|n| folder_of(&n.path) == folder && (fold(&n.title), n.year) == name)
            .map(|n| n.id)
            .collect();
        alike.sort();
        alike.dedup();
        let ids = ids_of(&mut read, work).await?;
        Ok(Some(Waiting {
            work: Unmatched {
                id: row.id,
                kind: row.kind,
                title: row.title,
                year: row.year,
                ids,
                revision: row.revision,
                added: row.added,
            },
            library: row.library,
            library_name: row.library_name,
            tried: row.tried,
            provider: row.provider,
            candidates: MatchCandidate::list_from(&row.candidates),
            root,
            path,
            files: i64::try_from(files.len()).unwrap_or(i64::MAX),
            alike,
        }))
    }

    /// The blob a candidate's poster, `provider`'s picture named `file`,
    /// was kept as, once served.
    pub async fn candidate_poster(&self, provider: &str, file: &str) -> Result<Option<String>, CatalogError> {
        Ok(sqlx::query_scalar!("SELECT blob FROM candidate_posters WHERE provider = ?1 AND file = ?2", provider, file)
            .fetch_optional(self.db.read())
            .await?)
    }

    /// Keeps `blob` as `provider`'s picture named `file`, a candidate's
    /// poster fetched to be served.
    pub async fn keep_candidate_poster(&self, provider: &str, file: &str, blob: &str) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO candidate_posters (provider, file, blob) VALUES (?1, ?2, ?3)
             ON CONFLICT (provider, file) DO UPDATE SET blob = excluded.blob",
            provider,
            file,
            blob
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Makes `work`, waiting as it was read, the owner's own
    /// (catalog.md#where-values-come-from): it keeps the name its files
    /// gave, isn't asked of providers again, and its copies are its by the
    /// owner. False if it isn't waiting as it was read.
    pub async fn make_owners_own(&self, work: &Unmatched) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        if !as_read(&mut tx, work).await? {
            return Ok(false);
        }
        let seq = next_seq(&mut tx).await?;
        sqlx::query!(
            "UPDATE works SET origin = 'owners_own', revision = revision + 1, seq = ?2 WHERE id = ?1",
            work.id,
            seq
        )
        .execute(&mut *tx)
        .await?;
        owners_copies(&mut tx, work.id).await?;
        sqlx::query!("DELETE FROM match_attempts WHERE work_id = ?1", work.id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// The files the probe couldn't read, in every library, by library and
    /// path: rejected for good, or not readable now. `version` is the
    /// prober's now, if there's one: a file an older prober read is due
    /// again by it, as [`Catalog::files_to_probe`] has it. Without one,
    /// none is being tried.
    pub async fn problem_files(&self, version: Option<u32>) -> Result<ProblemList, CatalogError> {
        let at_most = i64::try_from(PROBLEMS_AT_MOST).unwrap_or(i64::MAX);
        let version = version.map(i64::from);
        let now = now_ms(&self.context);
        let mut read = self.db.read().begin().await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM files
               WHERE missing_since IS NULL AND (probe_error IS NOT NULL OR probe_tries > 0)"#
        )
        .fetch_one(&mut *read)
        .await?;
        let items = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", l.library_id AS "library!: Uuid", lib.name AS library_name,
                      l.id AS "location!: Uuid", l.root, f.path, f.probe_error, f.probe_error_code, f.probe_tries, f.probe_retry_at,
                      (?2 IS NOT NULL AND l.reachable = 1 AND (f.probe_version IS NULL OR f.probe_version < ?2)
                       AND (f.probe_retry_at IS NULL OR f.probe_retry_at <= ?3 OR f.probe_retry_seq IS NOT f.change_seq
                            OR f.probe_retry_at > ?3 + 86400000))
                          AS "retrying!: bool"
               FROM files f JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE f.missing_since IS NULL AND (f.probe_error IS NOT NULL OR f.probe_tries > 0)
               ORDER BY lib.position, l.position, f.path LIMIT ?1"#,
            at_most,
            version,
            now
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|row| ProblemFile {
            id: row.id,
            library: row.library,
            library_name: row.library_name,
            location: row.location,
            root: row.root,
            path: row.path,
            // A code is only read with the words it came with.
            error_code: row.probe_error_code.filter(|_| row.probe_error.is_some()),
            error: row.probe_error,
            tries: row.probe_tries,
            retry_at: row.probe_retry_at,
            retrying: row.retrying,
        })
        .collect();
        Ok(ProblemList { items, total })
    }

    /// `file`, which the probe couldn't read, is tried again at once, as
    /// [`RetryProbe`] says. It keeps its problem, and stays in the list,
    /// until the probe has read it or failed again.
    pub async fn retry_probe(&self, file: Uuid) -> Result<RetryProbe, CatalogError> {
        let mut tx = self.db.write().await?;
        let found = sqlx::query!(
            r#"SELECT f.location_id AS "location!: Uuid", l.reachable AS "reachable!: bool"
               FROM files f JOIN locations l ON l.id = f.location_id
               WHERE f.id = ?1 AND f.missing_since IS NULL AND (f.probe_error IS NOT NULL OR f.probe_tries > 0)"#,
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(found) = found else {
            return Ok(RetryProbe::NoProblem);
        };
        if !found.reachable {
            return Ok(RetryProbe::Offline);
        }
        sqlx::query!(
            "UPDATE files SET probe_version = CASE WHEN probe_error IS NULL THEN probe_version END,
                 probe_retry_at = NULL
             WHERE id = ?1",
            file
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(RetryProbe::Queued(found.location))
    }

    /// Each of `library`'s locations' facts, by id.
    pub async fn location_facts(&self, library: Uuid) -> Result<Vec<LocationFacts>, CatalogError> {
        Ok(sqlx::query!(
            r#"SELECT l.id AS "id!: Uuid", l.scanned_at, l.offline_since,
                      (SELECT COUNT(*) FROM files f WHERE f.location_id = l.id AND f.missing_since IS NULL)
                          AS "files!: i64"
               FROM locations l WHERE l.library_id = ?1 ORDER BY l.position"#,
            library
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|row| LocationFacts {
            id: row.id,
            files: row.files,
            scanned_at: row.scanned_at,
            offline_since: row.offline_since,
        })
        .collect())
    }

    /// Forgets the files of `library`'s offline `location`
    /// (scanning.md#finding-changes): an administrator says they're gone
    /// for good. Nothing on disk is touched; copies left with no file go,
    /// and their works as catalog.md#when-works-go says. The location stays,
    /// and if it comes back its files are scanned as new. How many files
    /// went, or `None` if there's no such location; an error if it's
    /// online.
    pub async fn forget_location(&self, library: Uuid, location: Uuid) -> Result<Option<u64>, CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let reachable = sqlx::query_scalar!(
            r#"SELECT reachable AS "r!: bool" FROM locations WHERE id = ?1 AND library_id = ?2"#,
            location,
            library
        )
        .fetch_optional(&mut *tx)
        .await?;
        match reachable {
            None => return Ok(None),
            Some(true) => return Err(crate::invalid("location", "catalog.invalid.onlineFolder")),
            Some(false) => {}
        }
        let forgotten = forget_files(&mut tx, &self.context, location, now).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(forgotten))
    }

    /// How far `library`'s files of works `access` sees have got through
    /// identifying and fetching.
    pub async fn library_counts(&self, access: &Access, library: Uuid) -> Result<LibraryCounts, CatalogError> {
        let rules = access.rules_json();
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "files!: i64",
                      COALESCE(SUM(w.origin != 'unidentified' OR a.work_id IS NOT NULL), 0) AS "identified!: i64",
                      COALESCE(SUM(w.origin = 'owners_own' OR a.work_id IS NOT NULL OR (w.origin = 'provider' AND NOT EXISTS (
                          SELECT 1 FROM artwork x WHERE x.work_id = w.id AND x.chosen = 1 AND x.blob IS NULL
                              AND x.url IS NOT NULL AND x.fetch_tries = 0))), 0) AS "fetched!: i64"
               FROM files f JOIN locations l ON l.id = f.location_id
               JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               JOIN works w ON w.id = c.work_id LEFT JOIN match_attempts a ON a.work_id = w.id
               WHERE l.library_id = ?1 AND f.missing_since IS NULL
                 AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))"#,
            library,
            rules
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(LibraryCounts { files: row.files, identified: row.identified, fetched: row.fetched })
    }
}

/// Removes `location`'s files, and copies left with none; their works'
/// availability and pictures follow. How many went.
async fn forget_files(
    tx: &mut Transaction<'static, Sqlite>,
    context: &context::Context,
    location: Uuid,
    now: i64,
) -> Result<u64, CatalogError> {
    let works = sqlx::query_scalar!(
        r#"SELECT DISTINCT c.work_id AS "work!: Uuid" FROM files f
           JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
           WHERE f.location_id = ?1"#,
        location
    )
    .fetch_all(&mut **tx)
    .await?;
    let removed = sqlx::query!("DELETE FROM files WHERE location_id = ?1", location).execute(&mut **tx).await?;
    for work in works {
        remove_empty_copies(tx, work).await?;
        availability(tx, work, now).await?;
        local_artwork(tx, context, work).await?;
    }
    Ok(removed.rows_affected())
}

/// The folder a location's path is in: '' for one at the root.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_folder_is_what_comes_before_its_name() {
        assert_eq!(folder_of("Heat (1995)/Heat.mkv"), "Heat (1995)");
        assert_eq!(folder_of("a/b/c.mkv"), "a/b");
        assert_eq!(folder_of("c.mkv"), "");
    }
}
