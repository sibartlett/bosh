//! What needs an administrator in Settings → Libraries
//! (scanning.md#needs-a-match, #errors, #progress): the works waiting for
//! a match with their candidates, marking one as the owner's own, the files
//! the probe couldn't read, each location's facts, forgetting an offline
//! location's files, a location's missing ones or a title's that can't
//! play, and how far a library's files have got through
//! identifying and fetching.

use std::collections::{HashMap, HashSet};

use futures_util::TryStreamExt;
use sqlx::{Sqlite, SqliteExecutor, Transaction};
use uuid::Uuid;

use crate::matched::{MatchCandidate, as_read, owners_copies};
use crate::scanned::remove_files;
use crate::search::fold;
use crate::{Access, Catalog, CatalogError, Unmatched, ids_json, next_seq};

/// The most works the waiting list reads; the rest are counted.
pub const WAITING_AT_MOST: usize = 100;
/// The most files with problems listed; the rest are counted.
pub const PROBLEMS_AT_MOST: usize = 200;

/// A work waiting in Needs a match: a movie, or a show, whole.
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
    /// Its first copy's first file (a show's, its episodes'): the
    /// location's root and the file's path in it.
    pub root: String,
    pub path: String,
    /// How many files its copies have in that library; a show's, its
    /// episodes'.
    pub files: i64,
    /// Other movies waiting whose files are in the same folder, named alike
    /// (the same title and year), each with its revision: a choice can be
    /// theirs too. None for a show, which is matched whole.
    pub alike: Vec<(Uuid, i64)>,
}

/// A page of the works waiting, how many there are in all, and where the
/// next page starts (the last one's time added and id), if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaitingList {
    pub items: Vec<Waiting>,
    pub total: usize,
    pub next: Option<(i64, Uuid)>,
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
    /// Whether it would be due now but that nothing can probe: it's tried
    /// once a prober can.
    pub waits_for_prober: bool,
}

/// A page of the files with problems, how many there are in all, and
/// where the next page starts, if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProblemList {
    pub items: Vec<ProblemFile>,
    pub total: i64,
    pub next: Option<ProblemPlace>,
}

/// Where a page of the files with problems ends: after this file, by its
/// library's place, its location's, its path and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemPlace {
    pub library: i64,
    pub location: i64,
    pub path: String,
    pub id: Uuid,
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
    /// Since when it's been offline; `None` while online.
    pub offline_since: Option<i64>,
    /// Its files a scan found gone and that are still known.
    pub missing: i64,
    /// How many of those missing are held for their drive: the last scan
    /// found it away.
    pub drive_away: i64,
    /// Whether others are held because so many were gone at once, from the
    /// location or from a drive that's there.
    pub holding_many: bool,
}

impl LocationFacts {
    /// Whether it holds files its last scan found missing, for either
    /// reason: they're kept, as missing, until they're back or forgotten.
    pub fn holding(&self) -> bool {
        self.holding_many || self.drive_away > 0
    }
}

/// A title's files that can't play now ([`Catalog::unplayable_files`]):
/// what its Forget forgets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnplayableFiles {
    /// Those a scan found gone.
    pub missing: i64,
    /// Those in a location that's offline.
    pub offline: i64,
    /// The title's copies, not hidden, with a file that plays now: those
    /// its Forget leaves.
    pub playable: i64,
}

/// What [`Catalog::forget_unplayable`] forgot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForgotUnplayable {
    /// How many files went.
    pub files: u64,
    /// The libraries they were in.
    pub libraries: Vec<Uuid>,
}

/// How far a library's files have got past the scan: those whose work is
/// identified (or waits for the owner, or is the owner's own: an episode
/// with its show), and those whose work's metadata and chosen pictures are
/// fetched (or have nothing to fetch, or were tried).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LibraryCounts {
    pub files: i64,
    pub identified: i64,
    pub fetched: i64,
}

impl Catalog {
    /// The works waiting in Needs a match, in `library` or every library,
    /// newest first: those a search couldn't match on its own. The first
    /// [`WAITING_AT_MOST`].
    pub async fn waiting_works(&self, library: Option<Uuid>) -> Result<WaitingList, CatalogError> {
        self.waiting_works_after(library, None, WAITING_AT_MOST).await
    }

    /// The works waiting, a page at a time by keyset (api.md#listings):
    /// at most `limit` after `after` (a work's time added and id).
    pub async fn waiting_works_after(
        &self,
        library: Option<Uuid>,
        after: Option<(i64, Uuid)>,
        limit: usize,
    ) -> Result<WaitingList, CatalogError> {
        let (after_at, after_id) = (after.map(|a| a.0), after.map(|a| a.1));
        let fetched = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
        let mut read = self.db.read().begin().await?;
        // Each work once, by when it came to the library it came to last:
        // those with a file there, as one kept there for a request alone
        // has none to show. A show is one, however many episodes wait.
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", MAX(COALESCE(lw.added, 0)) AS "added!: i64"
               FROM match_attempts a JOIN works w ON w.id = a.work_id
               JOIN library_works lw ON lw.work_id = w.id
               WHERE w.origin = 'unidentified' AND lw.copies > 0 AND (?1 IS NULL OR lw.library_id = ?1)
               GROUP BY w.id
               HAVING ?3 IS NULL OR (MAX(COALESCE(lw.added, 0)), w.id) < (?2, ?3)
               ORDER BY 2 DESC, 1 DESC LIMIT ?4"#,
            library,
            after_at,
            after_id,
            fetched
        )
        .fetch_all(&mut *read)
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(DISTINCT w.id) AS "n!: i64" FROM match_attempts a JOIN works w ON w.id = a.work_id
               JOIN library_works lw ON lw.work_id = w.id
               WHERE w.origin = 'unidentified' AND lw.copies > 0 AND (?1 IS NULL OR lw.library_id = ?1)"#,
            library
        )
        .fetch_one(&mut *read)
        .await?;
        let total = usize::try_from(total).unwrap_or(0);
        if rows.is_empty() {
            return Ok(WaitingList { total, ..WaitingList::default() });
        }
        let next = rows.get(limit).and(rows.get(limit.saturating_sub(1))).map(|r| (r.added, r.id));
        let works = ids_json(rows.iter().take(limit).map(|r| &r.id));
        let mut items = waiting_in(&mut read, &works, library).await?;
        if !items.is_empty() {
            let movies = MoviesWaiting::read(&mut read, &items).await?;
            for item in &mut items {
                item.alike = movies.alike(item);
            }
        }
        Ok(WaitingList { items, total, next })
    }

    /// One work waiting in Needs a match; `None` if it isn't (matched,
    /// merged, made the owner's own or gone meanwhile). Those named alike
    /// aren't read: [`Catalog::waiting_alike`] has them.
    pub async fn waiting_work(&self, work: Uuid) -> Result<Option<Waiting>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        Ok(waiting_in(&mut read, &ids_json(&[work]), None).await?.pop())
    }

    /// The other movies waiting that a choice for `work` can go to
    /// ([`Waiting::alike`]): none for a show, or a work that isn't waiting.
    pub async fn waiting_alike(&self, work: Uuid) -> Result<Vec<(Uuid, i64)>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let items = waiting_in(&mut read, &ids_json(&[work]), None).await?;
        match items.first() {
            Some(waiting) if waiting.work.kind == "movie" => {
                Ok(MoviesWaiting::read(&mut read, &items).await?.alike(waiting))
            }
            _ => Ok(Vec::new()),
        }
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
    /// none is being tried: those due wait for one, one that couldn't be
    /// opened keeping the older prober's version that last read it.
    pub async fn problem_files(&self, version: Option<u32>) -> Result<ProblemList, CatalogError> {
        self.problem_files_after(version, None, PROBLEMS_AT_MOST).await
    }

    /// [`Catalog::problem_files`] a page at a time, by keyset
    /// (api.md#listings): at most `limit` after `after`.
    pub async fn problem_files_after(
        &self,
        version: Option<u32>,
        after: Option<&ProblemPlace>,
        limit: usize,
    ) -> Result<ProblemList, CatalogError> {
        let fetched = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
        let (after_library, after_location) = (after.map(|a| a.library), after.map(|a| a.location));
        let (after_path, after_id) = (after.map(|a| a.path.clone()), after.map(|a| a.id));
        let version = version.map(i64::from);
        let now = self.context.now_ms();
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
                      (l.reachable = 1 AND (f.probe_version IS NULL OR f.probe_version < coalesce(?2, 0)
                                                OR (?2 IS NULL AND f.probe_tries > 0))
                       AND (f.probe_retry_at IS NULL OR f.probe_retry_at <= ?3 OR f.probe_retry_seq IS NOT f.change_seq
                            OR f.probe_retry_at > ?3 + 86400000))
                          AS "due!: bool"
                      , lib.position AS library_position, l.position AS location_position
               FROM files f JOIN locations l ON l.id = f.location_id JOIN libraries lib ON lib.id = l.library_id
               WHERE f.missing_since IS NULL AND (f.probe_error IS NOT NULL OR f.probe_tries > 0)
                 AND (?7 IS NULL OR (lib.position, l.position, f.path, f.id) > (?4, ?5, ?6, ?7))
               ORDER BY lib.position, l.position, f.path, f.id LIMIT ?1"#,
            fetched,
            version,
            now,
            after_library,
            after_location,
            after_path,
            after_id
        )
        .fetch_all(&mut *read)
        .await?;
        let next = items.get(limit).and(items.get(limit.saturating_sub(1))).map(|row| ProblemPlace {
            library: row.library_position,
            location: row.location_position,
            path: row.path.clone(),
            id: row.id,
        });
        let items = items
            .into_iter()
            .take(limit)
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
                retrying: row.due && version.is_some(),
                waits_for_prober: row.due && version.is_none(),
            })
            .collect();
        Ok(ProblemList { items, total, next })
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
                      l.holding = 1 OR COUNT(CASE WHEN d.present = 1 THEN 1 END) > 0
                        AS "holding_many!: bool",
                      COUNT(CASE WHEN d.present = 0 THEN 1 END) AS "drive_away!: i64",
                      COUNT(f.id) - COUNT(f.missing_since) AS "files!: i64", COUNT(f.missing_since) AS "missing!: i64"
               FROM locations l LEFT JOIN files f ON f.location_id = l.id
                    LEFT JOIN location_drives d ON d.id = CASE WHEN f.missing_since IS NOT NULL THEN f.drive_id END
               WHERE l.library_id = ?1 GROUP BY l.id ORDER BY l.position"#,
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
            missing: row.missing,
            drive_away: row.drive_away,
            holding_many: row.holding_many,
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
    pub async fn forget_location(
        &self,
        library: Uuid,
        location: Uuid,
        name_of: crate::NameOf<'_>,
    ) -> Result<Option<u64>, CatalogError> {
        let now = self.context.now_ms();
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
        let files = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM files WHERE location_id = ?1"#, location)
            .fetch_all(&mut *tx)
            .await?;
        let forgotten = remove_files(&mut tx, &self.context, &files, name_of, now).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(forgotten))
    }

    /// Forgets the missing files of `library`'s `location`, online or not
    /// (scanning.md#finding-changes): an administrator says the files a
    /// scan held are gone for good. Nothing on disk is touched; the files
    /// there stay. A stack's missing disc stays while another of its parts
    /// is there, as [`Catalog::remove_missing`] keeps it. Copies left with
    /// no file go, and their works as catalog.md#when-works-go says. How
    /// many files went, or `None` if there's no such location.
    pub async fn forget_missing(
        &self,
        library: Uuid,
        location: Uuid,
        name_of: crate::NameOf<'_>,
    ) -> Result<Option<u64>, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let found = sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM locations WHERE id = ?1 AND library_id = ?2"#,
            location,
            library
        )
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Ok(None);
        }
        let files = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM files f WHERE f.location_id = ?1 AND f.missing_since IS NOT NULL
                 AND NOT EXISTS (SELECT 1 FROM copy_parts p JOIN copy_parts q ON q.copy_id = p.copy_id
                                 JOIN files g ON g.id = q.file_id
                                 WHERE p.file_id = f.id AND g.missing_since IS NULL)"#,
            location
        )
        .fetch_all(&mut *tx)
        .await?;
        let forgotten = remove_files(&mut tx, &self.context, &files, name_of, now).await?;
        // Nothing missing is held now: a disc kept beside its stack's
        // other parts is hidden with its copy, as a missing file is.
        let held = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM files
               WHERE location_id = ?1 AND missing_since IS NOT NULL AND drive_id IS NOT NULL"#,
            location
        )
        .fetch_all(&mut *tx)
        .await?;
        crate::scanned::let_go(&mut tx, &held, now).await?;
        crate::scanned::hold(&mut tx, location, false, now).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(forgotten))
    }

    /// The files of `work`, and of its seasons and episodes, in libraries
    /// `access` sees that can't play now: missing, or in a location that's
    /// offline, but for a stack's part while another part of it plays.
    pub async fn unplayable_files(&self, access: &Access, work: Uuid) -> Result<UnplayableFiles, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let files = unplayable_in(&mut read, access, work).await?;
        let mut found = UnplayableFiles::default();
        for file in &files {
            if file.missing {
                found.missing += 1;
            } else {
                found.offline += 1;
            }
        }
        let libraries = access.libraries_json();
        found.playable = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM works w JOIN visible_copies c ON c.work_id = w.id
               WHERE (w.id = ?1 OR w.parent_id = ?1 OR w.root_id = ?1)
                 AND EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                             JOIN locations l ON l.id = f.location_id
                             WHERE p.copy_id = c.id
                               AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                             JOIN locations l ON l.id = f.location_id
                             WHERE p.copy_id = c.id AND f.missing_since IS NULL AND l.reachable = 1)"#,
            work,
            libraries
        )
        .fetch_one(&mut *read)
        .await?;
        Ok(found)
    }

    /// Forgets [`Catalog::unplayable_files`]: an administrator says the
    /// files of `work` that can't play are gone for good, offline ones
    /// among them. Nothing on disk is touched, and files that play stay.
    /// Copies left with no file go, and their works as
    /// catalog.md#when-works-go says. `None`, forgetting nothing, while one
    /// of their locations is `busy` being scanned.
    pub async fn forget_unplayable(
        &self,
        access: &Access,
        work: Uuid,
        name_of: crate::NameOf<'_>,
        busy: impl Fn(Uuid) -> bool,
    ) -> Result<Option<ForgotUnplayable>, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let files = unplayable_in(&mut tx, access, work).await?;
        if files.iter().any(|f| busy(f.location)) {
            return Ok(None);
        }
        let ids: Vec<Uuid> = files.iter().map(|f| f.id).collect();
        let forgotten = remove_files(&mut tx, &self.context, &ids, name_of, now).await?;
        let mut libraries: Vec<Uuid> = files.iter().map(|f| f.library).collect();
        libraries.sort_unstable();
        libraries.dedup();
        if forgotten > 0 {
            let seq = next_seq(&mut tx).await?;
            for &library in &libraries {
                sqlx::query!("UPDATE libraries SET seq = ?2 WHERE id = ?1", library, seq).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(Some(ForgotUnplayable { files: forgotten, libraries }))
    }

    /// How far `library`'s files of works `access` sees have got through
    /// identifying and fetching.
    pub async fn library_counts(&self, access: &Access, library: Uuid) -> Result<LibraryCounts, CatalogError> {
        let rules = access.rules_json();
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "files!: i64",
                      COALESCE(SUM(w.origin != 'unidentified' OR r.origin = 'owners_own' OR a.work_id IS NOT NULL), 0) AS "identified!: i64",
                      COALESCE(SUM(r.origin = 'owners_own' OR a.work_id IS NOT NULL OR (w.origin = 'provider' AND NOT EXISTS (
                          SELECT 1 FROM artwork x WHERE x.work_id = w.id AND x.chosen = 1 AND x.blob IS NULL
                              AND x.url IS NOT NULL AND x.fetch_tries = 0))), 0) AS "fetched!: i64"
               FROM files f JOIN locations l ON l.id = f.location_id
               JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               JOIN works w ON w.id = c.work_id JOIN works r ON r.id = w.root_id
               LEFT JOIN match_attempts a ON a.work_id = r.id
               WHERE l.library_id = ?1 AND f.missing_since IS NULL
                 AND (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?2, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?2, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            library,
            rules
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(LibraryCounts { files: row.files, identified: row.identified, fetched: row.fetched })
    }
}

/// A file [`unplayable_in`] found.
struct UnplayableFile {
    id: Uuid,
    location: Uuid,
    library: Uuid,
    missing: bool,
}

/// The files of `work`'s tree in libraries `access` sees that can't play:
/// missing, or in an offline location; not a stack's part while another
/// part of its copy plays.
async fn unplayable_in(
    tx: &mut Transaction<'static, Sqlite>,
    access: &Access,
    work: Uuid,
) -> Result<Vec<UnplayableFile>, CatalogError> {
    let libraries = access.libraries_json();
    Ok(sqlx::query!(
        r#"SELECT DISTINCT f.id AS "id!: Uuid", l.id AS "location!: Uuid", l.library_id AS "library!: Uuid",
                  f.missing_since IS NOT NULL AS "missing!: bool"
           FROM works w JOIN copies c ON c.work_id = w.id JOIN copy_parts p ON p.copy_id = c.id
           JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
           WHERE (w.id = ?1 OR w.parent_id = ?1 OR w.root_id = ?1)
             AND (f.missing_since IS NOT NULL OR l.reachable = 0)
             AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
             AND NOT EXISTS (SELECT 1 FROM copy_parts q JOIN files g ON g.id = q.file_id
                             JOIN locations m ON m.id = g.location_id
                             WHERE q.copy_id = p.copy_id AND g.missing_since IS NULL AND m.reachable = 1)
           ORDER BY f.id"#,
        work,
        libraries
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|row| UnplayableFile { id: row.id, location: row.location, library: row.library, missing: row.missing })
    .collect())
}

/// Equal arrival times have no further sort key. SQLite can break the
/// tie differently in a join against a page. Keep the exact single-work
/// query for those ties, since the library also decides the bulk choice.
async fn tied_library(read: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Option<Uuid>, CatalogError> {
    let library = None::<Uuid>;
    let row = sqlx::query!(
        r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64",
                  lw.library_id AS "library!: Uuid", l.name AS library_name, a.tried, a.provider, a.candidates
           FROM match_attempts a JOIN works w ON w.id = a.work_id
           JOIN library_works lw ON lw.work_id = w.id JOIN libraries l ON l.id = lw.library_id
           WHERE w.origin = 'unidentified' AND lw.copies > 0 AND w.id = ?1 AND (?2 IS NULL OR lw.library_id = ?2)
           ORDER BY COALESCE(lw.added, 0) DESC LIMIT 1"#,
        work,
        library
    )
    .fetch_optional(&mut **read)
    .await?;
    Ok(row.map(|row| row.library))
}

/// Read the page in the order given, leaving out works no longer waiting
/// or without a visible file. Choose the library before looking for files,
/// as a work with none in its latest library doesn't fall back to another.
async fn waiting_in(
    read: &mut Transaction<'static, Sqlite>,
    works: &str,
    library: Option<Uuid>,
) -> Result<Vec<Waiting>, CatalogError> {
    let libraries = sqlx::query!(
        r#"SELECT lw.work_id AS "work!: Uuid", lw.library_id AS "library!: Uuid", COALESCE(lw.added, 0) AS "added!: i64"
           FROM json_each(?1) q CROSS JOIN library_works lw ON lw.work_id = unhex(q.value)
           WHERE lw.copies > 0 AND (?2 IS NULL OR lw.library_id = ?2)
           ORDER BY q.key, COALESCE(lw.added, 0) DESC"#,
        works,
        library
    )
    .fetch_all(&mut **read)
    .await?;
    let mut selected = Vec::new();
    for group in libraries.chunk_by(|a, b| a.work == b.work) {
        let Some((first, rest)) = group.split_first() else { continue };
        let library = if rest.first().is_some_and(|other| other.added == first.added) {
            let Some(id) = tied_library(read, first.work).await? else { continue };
            id
        } else {
            first.library
        };
        selected.push(serde_json::json!([first.work.simple().to_string(), library.simple().to_string()]));
    }
    let selected = serde_json::Value::Array(selected).to_string();
    // Check hidden_copies' rule from each copy's own parts even when
    // SQLite's statistics still say there are few missing files. A shared
    // episode file counts once.
    let rows = sqlx::query!(
        r#"WITH wanted AS MATERIALIZED (
               SELECT key AS place, unhex(value ->> 0) AS work_id, unhex(value ->> 1) AS library_id
               FROM json_each(?1)
           ), parts AS (
               SELECT t.place, t.work_id, t.library_id, f.id AS file, l.root, f.path,
                      ROW_NUMBER() OVER (PARTITION BY t.place ORDER BY c.added, c.id, p.position) AS part
               FROM wanted t CROSS JOIN works w ON w.root_id = t.work_id
               CROSS JOIN copies c ON c.work_id = w.id CROSS JOIN copy_parts p ON p.copy_id = c.id
               CROSS JOIN files f ON f.id = p.file_id CROSS JOIN locations l ON l.id = f.location_id
               WHERE l.library_id = t.library_id
                 AND NOT EXISTS (SELECT 1 FROM copy_parts h CROSS JOIN files g ON g.id = h.file_id
                                 CROSS JOIN locations m ON m.id = g.location_id
                                 WHERE h.copy_id = c.id AND NOT (
                                     g.missing_since IS NULL OR g.drive_id IS NOT NULL OR m.holding <> 0))
           ), first_files AS (
               SELECT place, work_id, library_id, COUNT(DISTINCT file) AS files,
                      MAX(root) FILTER (WHERE part = 1) AS root, MAX(path) FILTER (WHERE part = 1) AS path
               FROM parts GROUP BY place
           )
           SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64",
                  l.id AS "library!: Uuid", l.name AS library_name, a.tried, a.provider, a.candidates,
                  t.root AS "root!: String", t.path AS "path!: String", t.files AS "files!: i64"
           FROM first_files t JOIN works w ON w.id = t.work_id JOIN libraries l ON l.id = t.library_id
           JOIN library_works lw ON lw.library_id = t.library_id AND lw.work_id = t.work_id
           JOIN match_attempts a ON a.work_id = w.id WHERE w.origin = 'unidentified' ORDER BY t.place"#,
        selected
    )
    .fetch_all(&mut **read)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = HashMap::<_, Vec<_>>::new();
    for row in sqlx::query!(
        r#"SELECT work_id AS "work!: Uuid", provider, value FROM work_ids
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) ORDER BY provider, value"#,
        works
    )
    .fetch_all(&mut **read)
    .await?
    {
        ids.entry(row.work).or_default().push((row.provider, row.value));
    }
    Ok(rows
        .into_iter()
        .map(|row| Waiting {
            work: Unmatched {
                id: row.id,
                kind: row.kind,
                title: row.title,
                year: row.year,
                ids: ids.remove(&row.id).unwrap_or_default(),
                revision: row.revision,
                added: row.added,
            },
            library: row.library,
            library_name: row.library_name,
            tried: row.tried,
            provider: row.provider,
            candidates: MatchCandidate::list_from(&row.candidates),
            root: row.root,
            path: row.path,
            files: row.files,
            alike: Vec::new(),
        })
        .collect())
}

/// A work's first file ([`first_file`]).
pub(crate) struct FirstFile {
    /// Its location's root.
    pub root: String,
    /// Its path there.
    pub path: String,
}

/// The first file that counts of `root`, a movie or a show, in `libraries`
/// (ids as JSON; `None`: every one). A movie is its own root, so its copies
/// and a show's episodes' are found alike.
pub(crate) async fn first_file(
    read: impl SqliteExecutor<'_>,
    root: Uuid,
    libraries: Option<&str>,
) -> Result<Option<FirstFile>, CatalogError> {
    Ok(sqlx::query_as!(
        FirstFile,
        r#"SELECT l.root, f.path
           FROM works w JOIN visible_copies c ON c.work_id = w.id JOIN copy_parts p ON p.copy_id = c.id
           JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
           WHERE w.root_id = ?1 AND (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
           ORDER BY c.added, c.id, p.position LIMIT 1"#,
        root,
        libraries
    )
    .fetch_optional(read)
    .await?)
}

/// The movies waiting, by where each has a file and what it's called. Read
/// once for a page of them: a folder may hold a whole library's files, so
/// asking the folder for each would read them all each time.
struct MoviesWaiting(HashMap<NamedAt, Vec<(Uuid, i64)>>);

/// Where a movie has a file, and what it's called.
#[derive(PartialEq, Eq, Hash)]
struct NamedAt {
    library: Uuid,
    /// The location's root.
    root: String,
    /// The folder there.
    folder: String,
    /// Folded.
    title: Vec<String>,
    year: Option<i64>,
}

impl MoviesWaiting {
    async fn read(read: &mut Transaction<'static, Sqlite>, page: &[Waiting]) -> Result<Self, CatalogError> {
        // A choice can reach past the page. Compare names before looking
        // up files so other titles in a large queue cost no file reads.
        let names: HashSet<_> = page.iter().map(|w| (fold(&w.work.title), w.work.year)).collect();
        let mut movies = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.title, w.year
               FROM match_attempts a CROSS JOIN works w ON w.id = a.work_id
               WHERE w.origin = 'unidentified' AND w.kind = 'movie'"#
        )
        .fetch(&mut **read);
        let mut matches = Vec::new();
        while let Some(movie) = movies.try_next().await? {
            if names.contains(&(fold(&movie.title), movie.year)) {
                matches.push(movie.id);
            }
        }
        drop(movies);
        let works = ids_json(&matches);
        let mut rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.title, w.year, w.revision,
                      l.library_id AS "library!: Uuid", l.root, f.path
               FROM json_each(?1) q CROSS JOIN works w ON w.id = unhex(q.value)
               CROSS JOIN copies c ON c.work_id = w.id CROSS JOIN copy_parts p ON p.copy_id = c.id
               CROSS JOIN files f ON f.id = p.file_id CROSS JOIN locations l ON l.id = f.location_id
               WHERE NOT EXISTS (SELECT 1 FROM copy_parts h CROSS JOIN files g ON g.id = h.file_id
                                 CROSS JOIN locations m ON m.id = g.location_id
                                 WHERE h.copy_id = c.id AND NOT (
                                     g.missing_since IS NULL OR g.drive_id IS NOT NULL OR m.holding <> 0))
               ORDER BY w.id"#,
            works
        )
        .fetch(&mut **read);
        let mut waiting: HashMap<_, Vec<(Uuid, i64)>> = HashMap::new();
        while let Some(row) = rows.try_next().await? {
            let named = NamedAt {
                library: row.library,
                root: row.root,
                folder: folder_of(&row.path).to_owned(),
                title: fold(&row.title),
                year: row.year,
            };
            let works = waiting.entry(named).or_default();
            // In order, so one with several files there is beside itself.
            if works.last().is_none_or(|&(last, _)| last != row.id) {
                works.push((row.id, row.revision));
            }
        }
        Ok(Self(waiting))
    }

    /// The others with a file in the folder of `one`'s first, titled and
    /// dated as it is.
    fn alike(&self, one: &Waiting) -> Vec<(Uuid, i64)> {
        let named = NamedAt {
            library: one.library,
            root: one.root.clone(),
            folder: folder_of(&one.path).to_owned(),
            title: fold(&one.work.title),
            year: one.work.year,
        };
        self.0.get(&named).into_iter().flatten().copied().filter(|&(id, _)| id != one.work.id).collect()
    }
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
