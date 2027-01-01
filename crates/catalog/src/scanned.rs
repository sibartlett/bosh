//! What scanning writes (scanning.md#a-files-way-in, steps 1 to 5): files
//! as their location's source reports them, grouped into copies of works
//! by catalog.md#grouping-files-into-copies, and the availability that
//! follows (catalog.md#availability-and-wants).
//!
//! Each call is one short transaction, and reads nothing from outside: the
//! scanner reads files first and hands over what it found.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use futures_util::TryStreamExt;
use sqlx::{Sqlite, Transaction};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::labels::{Moves, labels_follow};
use crate::local::{ArtworkSidecar, NfoSidecar, SubtitleSidecar, artwork_of, local_artwork, nfo_of, subtitles_of};
use crate::shows::EpisodeGuess;
use crate::{Access, Catalog, CatalogError, next_seq};

/// How long a file is missing before its copies go: a file replaced in two
/// steps (deleted, then copied in) keeps its people's data in between
/// (scanning.md#finding-changes).
pub const MISSING_FOR: i64 = 24 * 60 * 60 * 1000;

/// A location, as a scan needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanTarget {
    pub location: Uuid,
    pub library: Uuid,
    /// The library's kind (crate::KINDS).
    pub kind: String,
    pub connection: Uuid,
    pub root: String,
    pub reachable: bool,
    /// When the last scan that read it to the end began, in milliseconds
    /// since 1970: none before its first has.
    pub scanned_at: Option<i64>,
}

/// A location to watch and walk, as the scanner's watcher needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchTarget {
    pub location: Uuid,
    pub connection: Uuid,
    pub root: String,
    pub reachable: bool,
    /// When a scan of all of it last began, in milliseconds since 1970.
    pub walked_at: Option<i64>,
    /// When its last scan to have read it to the end began.
    pub scanned_at: Option<i64>,
    /// How many folders in it its last scan couldn't read (1,000 at most).
    pub unreadable: u64,
}

/// A file the catalog has in a location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFile {
    pub id: Uuid,
    pub path: String,
    pub size: i64,
    pub version: Option<String>,
    pub fingerprint: Option<Vec<u8>>,
    pub modified: Option<i64>,
    pub missing: bool,
    /// The drive it was last seen on ([`KnownDrive`]). A missing file that
    /// still has one is held.
    pub drive: Option<Uuid>,
    /// The copy it's a part of (the first, when it's in several), and its
    /// place there: its disc's number in a stack, else 0.
    pub copy: Option<Uuid>,
    pub position: Option<i64>,
    /// The NFO it took when last scanned.
    pub nfo: Option<NfoSidecar>,
    /// The pictures beside it when last scanned.
    pub artwork: Vec<ArtworkSidecar>,
    /// The subtitle files beside it when last scanned.
    pub subtitles: Vec<SubtitleSidecar>,
}

/// A drive mounted at a folder inside a location, as scans keep it
/// (scanning.md#finding-changes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownDrive {
    pub id: Uuid,
    /// The folder it's mounted at.
    pub path: String,
    /// What tells it from another drive at the same folder, where its file
    /// system says.
    pub identity: Option<String>,
}

/// A file last seen on a drive that's away
/// ([`Catalog::files_of_drives_away`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFile {
    pub drive: Uuid,
    pub path: String,
    pub size: i64,
    /// When a scan first found it gone, in milliseconds since 1970.
    pub missing_since: i64,
}

/// A file of a [`Group`], as the scanner found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupFile {
    /// One the catalog has; with its new facts when it moved here this
    /// scan, the same file by its fingerprint and size. `renamed` when its
    /// name now names another stack: within its own (another extension,
    /// another disc number) it's the film it was.
    Known {
        id: Uuid,
        moved: Option<FileFacts>,
        renamed: bool,
    },
    New(FileFacts),
}

/// A file of a group at its place: its disc's number in a stack, else 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPart {
    pub file: GroupFile,
    pub position: i64,
}

/// Files a location's names make one copy (catalog.md#grouping-files-into-copies):
/// a stack's discs, or a file alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub parts: Vec<GroupPart>,
    /// What the first part's name says.
    pub guess: Guess,
    pub stack: bool,
    /// Copies of missing files with the same name, which a file written
    /// again under another name may take the place of.
    pub also: Vec<Uuid>,
}

/// What [`Catalog::regroup`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Regrouped {
    /// New files added.
    pub added: usize,
    /// Missing files whose places files took, which went.
    pub replaced: Vec<Uuid>,
}

/// What the source and a read of a file said of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    pub path: String,
    pub size: i64,
    pub modified: Option<i64>,
    pub version: Option<String>,
    pub fingerprint: Option<Vec<u8>>,
}

/// One file of a new copy, at its place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPart {
    pub file: FileFacts,
    pub position: i64,
}

/// What a file's name and sidecars say its work is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    /// The work's kind: `movie` or `episode`.
    pub kind: &'static str,
    /// For an episode, its show's title, year and ids; the rest is in
    /// `episode`.
    pub title: String,
    pub year: Option<i32>,
    /// Provider ids, taken as certain: (`tmdb`, `949`), (`imdb`, `tt0113277`).
    pub ids: Vec<(&'static str, String)>,
    pub edition: Option<String>,
    /// What an episode's name says of it.
    pub episode: Option<EpisodeGuess>,
}

/// A work as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkSummary {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    /// Copies in the library, and of them, how many play now.
    pub copies: i64,
    pub reachable: i64,
}

/// One page of a library's works, by title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorksPage {
    pub items: Vec<WorkSummary>,
    /// Where the next page starts, if there's one.
    pub next: Option<(String, Uuid)>,
    pub total: i64,
}

impl Catalog {
    /// A location and its library, for scanning it.
    pub async fn scan_target(&self, location: Uuid) -> Result<Option<ScanTarget>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT l.id AS "id!: Uuid", l.library_id AS "library!: Uuid", b.kind, l.connection_id AS "connection!: Uuid",
                      l.root, l.reachable AS "reachable!: bool", l.scanned_at
               FROM locations l JOIN libraries b ON b.id = l.library_id WHERE l.id = ?1"#,
            location
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| ScanTarget {
            location: r.id,
            library: r.library,
            kind: r.kind,
            connection: r.connection,
            root: r.root,
            reachable: r.reachable,
            scanned_at: r.scanned_at,
        }))
    }

    /// Every file the catalog has in a location.
    pub async fn location_files(&self, location: Uuid) -> Result<Vec<KnownFile>, CatalogError> {
        // A size hint only. The files can change between counting and reading them.
        let count = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM files WHERE location_id = ?1"#, location)
            .fetch_one(self.db.read())
            .await?;
        let mut files = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        let mut rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", f.path, f.size, f.version, f.fingerprint, f.modified,
                      f.missing_since IS NOT NULL AS "missing!: bool", f.sidecars,
                      f.drive_id AS "drive?: Uuid", p.copy_id AS "copy?: Uuid", p.position AS "position?: i64"
               FROM files f LEFT JOIN copy_parts p ON p.copy_id = (
                   SELECT q.copy_id FROM copy_parts q WHERE q.file_id = f.id ORDER BY q.copy_id LIMIT 1) AND p.file_id = f.id
               WHERE f.location_id = ?1"#,
            location
        )
        .fetch(self.db.read());
        while let Some(r) = rows.try_next().await? {
            files.push(KnownFile {
                id: r.id,
                path: r.path,
                size: r.size,
                version: r.version,
                fingerprint: r.fingerprint,
                modified: r.modified,
                missing: r.missing,
                drive: r.drive,
                copy: r.copy,
                position: r.position,
                nfo: nfo_of(&r.sidecars),
                artwork: artwork_of(&r.sidecars),
                subtitles: subtitles_of(&r.sidecars),
            });
        }
        Ok(files)
    }

    /// The drives scans have found mounted inside a location, there now or
    /// away.
    pub async fn location_drives(&self, location: Uuid) -> Result<Vec<KnownDrive>, CatalogError> {
        Ok(sqlx::query_as!(
            KnownDrive,
            r#"SELECT id AS "id!: Uuid", path, identity FROM location_drives WHERE location_id = ?1 ORDER BY path, id"#,
            location
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// A few files of each drive away from `location`, by drive: any of
    /// them found where it was says the drive may be back. The cross join
    /// has the few picked once a drive, not for each of its files.
    pub async fn files_of_drives_away(&self, location: Uuid) -> Result<Vec<DriveFile>, CatalogError> {
        Ok(sqlx::query_as!(
            DriveFile,
            r#"SELECT d.id AS "drive!: Uuid", f.path, f.size, f.missing_since AS "missing_since!"
               FROM location_drives d CROSS JOIN files f ON f.id IN (
                   SELECT g.id FROM files g WHERE g.drive_id = d.id AND g.missing_since IS NOT NULL
                   ORDER BY g.path LIMIT 5)
               WHERE d.location_id = ?1 AND d.present = 0
               ORDER BY d.id, f.path"#,
            location
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Keeps which drives a scan found in `location` (`there`, new ones
    /// among them), and the drive each of `files` is on now. The others are
    /// away, and stay known while a file was last seen on them.
    pub async fn set_drives(
        &self,
        location: Uuid,
        there: &[KnownDrive],
        files: &[(Uuid, Option<Uuid>)],
    ) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE location_drives SET present = 0 WHERE location_id = ?1", location)
            .execute(&mut *tx)
            .await?;
        for drive in there {
            sqlx::query!(
                "INSERT INTO location_drives (id, location_id, path, identity, present) VALUES (?1, ?2, ?3, ?4, 1)
                 ON CONFLICT (id) DO UPDATE SET path = excluded.path, identity = excluded.identity,
                                                present = 1",
                drive.id,
                location,
                drive.path,
                drive.identity
            )
            .execute(&mut *tx)
            .await?;
        }
        drives_of(&mut tx, files).await?;
        sqlx::query!(
            "DELETE FROM location_drives WHERE location_id = ?1 AND present = 0
               AND NOT EXISTS (SELECT 1 FROM files f WHERE f.drive_id = location_drives.id)",
            location
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Keeps the drive each of `files` is on now, for files just marked as
    /// back ([`Catalog::files_returned`]).
    pub async fn set_drive_of(&self, files: &[(Uuid, Option<Uuid>)]) -> Result<(), CatalogError> {
        if files.is_empty() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        drives_of(&mut tx, files).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Files whose drive is there without them: they're no longer held for
    /// it. One missing already is missing from now, so that its day before
    /// [`Catalog::remove_missing`] doesn't count the time its drive was
    /// away.
    pub async fn let_go(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let_go(&mut tx, ids, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Every location of a library of `kind`, to watch and walk.
    pub async fn locations_of_kind(&self, kind: &str) -> Result<Vec<WatchTarget>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT l.id AS "id!: Uuid", l.connection_id AS "connection!: Uuid", l.root,
                      l.reachable AS "reachable!: bool", l.walked_at, l.scanned_at,
                      json_array_length(coalesce(l.unreadable, '[]')) AS "unreadable!: i64"
               FROM locations l JOIN libraries b ON b.id = l.library_id WHERE b.kind = ?1"#,
            kind
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| WatchTarget {
                location: r.id,
                connection: r.connection,
                root: r.root,
                reachable: r.reachable,
                walked_at: r.walked_at,
                scanned_at: r.scanned_at,
                unreadable: u64::try_from(r.unreadable).unwrap_or(0),
            })
            .collect())
    }

    /// A scan of all of `location` began at `at` (milliseconds since 1970).
    pub async fn set_walked(&self, location: Uuid, at: i64) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE locations SET walked_at = ?2 WHERE id = ?1", location, at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A scan of all of `location` that began at `at` read it to the end.
    pub async fn set_scanned(&self, location: Uuid, at: i64) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE locations SET scanned_at = ?2 WHERE id = ?1", location, at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Keeps the folders in `location` a scan couldn't read (1,000 at
    /// most), and says which of them its last scan could: those just
    /// become unreadable. A location's first scan finds none just become
    /// so, as nothing was known of it before.
    pub async fn set_unreadable(&self, location: Uuid, folders: &[String]) -> Result<Vec<String>, CatalogError> {
        const KEPT: usize = 1000;
        let kept = &folders[..folders.len().min(KEPT)];
        let json = serde_json::to_string(kept).unwrap_or_else(|_| "[]".to_owned());
        let mut tx = self.db.write().await?;
        let before: Option<Option<String>> =
            sqlx::query_scalar!(r#"SELECT unreadable FROM locations WHERE id = ?1"#, location)
                .fetch_optional(&mut *tx)
                .await?;
        sqlx::query!("UPDATE locations SET unreadable = ?2 WHERE id = ?1", location, json).execute(&mut *tx).await?;
        tx.commit().await?;
        // NULL: never scanned to here, so nothing was readable before.
        let Some(Some(before)) = before else { return Ok(Vec::new()) };
        let before: Vec<String> = serde_json::from_str(&before).unwrap_or_default();
        // Past the kept ones, it can't be told: taken as known.
        let full = before.len() >= KEPT;
        Ok(kept.iter().filter(|f| !full && !before.contains(f)).cloned().collect())
    }

    /// Whether a location's files can be read now. Its works' availability
    /// follows. Returns whether that changed.
    pub async fn set_reachable(&self, location: Uuid, reachable: bool) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let changed = sqlx::query!(
            "UPDATE locations SET reachable = ?2, offline_since = CASE WHEN ?2 THEN NULL ELSE ?3 END
             WHERE id = ?1 AND reachable != ?2",
            location,
            reachable,
            now
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed > 0 {
            let works = sqlx::query_scalar!(
                r#"SELECT DISTINCT c.work_id AS "work!: Uuid" FROM files f
                   JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
                   WHERE f.location_id = ?1"#,
                location
            )
            .fetch_all(&mut *tx)
            .await?;
            for work in works {
                availability(&mut tx, work, now).await?;
            }
        }
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// Adds new files as one copy of the work `guess` names, found or made.
    /// Returns the work.
    pub async fn add_copy(&self, location: Uuid, parts: Vec<NewPart>, guess: &Guess) -> Result<Uuid, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let library = library_of(&mut tx, location).await?;
        let mut files = Vec::with_capacity(parts.len());
        for part in &parts {
            files.push((
                insert_file(&mut tx, self.context.new_id(), location, &part.file, seq, now).await?,
                part.position,
            ));
        }
        let fingerprint = parts.first().and_then(|p| p.file.fingerprint.as_deref().map(|f| (f, p.file.size)));
        let work = self.work_for(&mut tx, &library, guess, fingerprint, None, seq, now).await?;
        let copy = insert_copy(&mut tx, self.context.new_id(), work, guess.edition.as_deref(), seq, now).await?;
        for (file, position) in files {
            sqlx::query!(
                "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, ?2, ?3)",
                copy,
                position,
                file
            )
            .execute(&mut *tx)
            .await?;
        }
        for other in self.follow_episodes(&mut tx, &library, copy, guess, seq, now).await? {
            availability(&mut tx, other, now).await?;
        }
        availability(&mut tx, work, now).await?;
        tx.commit().await?;
        Ok(work)
    }

    /// For an episode's copy: its double episode's other episodes' copies,
    /// kept beside it ([`crate::shows::follow_copy`]). Returns the works
    /// whose copies changed.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn follow_episodes(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        library: &Library,
        copy: Uuid,
        guess: &Guess,
        seq: i64,
        now: i64,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let Some(episode) = &guess.episode else { return Ok(Vec::new()) };
        let others = if episode.numbers.len() > 1 && episode.date.is_none() {
            // In the show of the copy's own episode.
            let own = sqlx::query!(
                r#"SELECT w.id AS "work!: Uuid", w.root_id AS "show!: Uuid" FROM copies c JOIN works w ON w.id = c.work_id
                   WHERE c.id = ?1"#,
                copy
            )
            .fetch_one(&mut **tx)
            .await?;
            let mut found =
                crate::shows::episodes_in(tx, &self.context, library, own.show, guess, episode, seq, now).await?;
            found.remove(0);
            found.retain(|&w| w != own.work);
            found
        } else {
            Vec::new()
        };
        crate::shows::follow_copy(tx, &self.context, copy, &others, seq, now).await
    }

    /// A file at the same path that changed: what it holds is read again
    /// later (its probe goes), and it stays in its copy. `same` when only
    /// its version moved, its time, size and fingerprint as they were (a
    /// chmod): its probe stays.
    pub async fn file_changed(&self, id: Uuid, facts: &FileFacts, same: bool) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!(
            "UPDATE files SET size = ?2, modified = ?3, version = ?4, fingerprint = ?5,
                 probe = CASE WHEN ?7 THEN probe END, probe_version = CASE WHEN ?7 THEN probe_version END,
                 duration = CASE WHEN ?7 THEN duration END, missing_since = NULL, change_seq = ?6
             WHERE id = ?1",
            id,
            facts.size,
            facts.modified,
            facts.version,
            facts.fingerprint,
            seq,
            same
        )
        .execute(&mut *tx)
        .await?;
        if !same {
            // Other content: what its probe said, or why it failed, and
            // its wait to be probed again are no longer the file's.
            sqlx::query!(
                "UPDATE files SET probe_error = NULL, probe_error_code = NULL, container = NULL, video_codec = NULL, width = NULL,
                     height = NULL, dynamic_range = NULL, dovi_profile = NULL, bitrate = NULL, probe_tries = 0,
                     probe_retry_at = NULL, probe_retry_seq = NULL
                 WHERE id = ?1",
                id
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM file_tracks WHERE file_id = ?1", id).execute(&mut *tx).await?;
            crate::probed::copy_durations_of(&mut tx, id, seq).await?;
        }
        for work in works_of_file(&mut tx, id).await? {
            availability(&mut tx, work, now).await?;
            // One back from missing counts for its pictures again.
            local_artwork(&mut tx, &self.context, work).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Makes each of `groups`, in order, one copy (scanning.md#finding-changes):
    /// the copy its files are in when it's still theirs, else a copy their
    /// name gives them. Files moved here are written at their new paths and
    /// new files added. A copy stays a group's when the owner chose its work,
    /// when one of the group's files didn't move out of its stack (it stayed,
    /// or took another extension or number), when its work has the name's
    /// title and year, when the group has two or more of its files, or when
    /// the group is a stack with every file of it that's there (a folder
    /// renamed, its missing discs with it). Else the group's files leave it,
    /// for the work their name says; or, when none of those is the group's,
    /// for a copy of only missing files of the name, which keeps its work. One copy goes to one group;
    /// its files no group has keep their places, a missing one giving its
    /// place up to a group's file, which takes the place of it. The content
    /// ratings the NFOs of the files at `rated` (by path) give are written
    /// in the same transaction ([`crate::local::nfo_ratings`]), so a title
    /// placed is never left unrated. Files that leave for a title with none
    /// of its own keep the labels they had, and the date they were added
    /// (catalog.md#identity-and-ids): `moves` has those the scan finds
    /// leave theirs, in this call or another, and those new in it.
    pub async fn regroup(
        &self,
        location: Uuid,
        groups: &[Group],
        rated: &[(&str, &crate::LocalFields)],
        moves: &mut Moves,
    ) -> Result<Regrouped, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let library = library_of(&mut tx, location).await?;
        let mut done = Regrouped::default();
        let mut taken: HashSet<Uuid> = HashSet::new();
        let mut works: Vec<Uuid> = Vec::new();
        // The titles each file is, before an earlier group takes its copy.
        let mut before: HashMap<Uuid, Vec<(Uuid, i64)>> = HashMap::new();
        for part in groups.iter().flat_map(|g| &g.parts) {
            if let GroupFile::Known { id, .. } = &part.file {
                before.insert(*id, titles_of(&mut tx, *id, library.id).await?);
            }
        }
        // When every group adds a new copy, no later group can take
        // its parts away. A double episode also changes other works.
        let additions = before.is_empty()
            && groups
                .iter()
                .all(|g| g.also.is_empty() && g.guess.episode.as_ref().is_none_or(|e| e.numbers.len() <= 1));
        let mut parents = BTreeSet::new();
        let mut dates: Vec<(Uuid, i64)> = Vec::new();
        for group in groups {
            // The group's files, written: (id, place, renamed or new).
            let mut files: Vec<(Uuid, i64, bool)> = Vec::with_capacity(group.parts.len());
            for part in &group.parts {
                let (id, moved) = match &part.file {
                    GroupFile::Known { id, moved: None, .. } => (*id, false),
                    GroupFile::Known { id, moved: Some(facts), renamed } => {
                        sqlx::query!(
                            "UPDATE files SET path = ?2, size = ?3, modified = ?4, version = ?5, missing_since = NULL,
                                 change_seq = ?6
                             WHERE id = ?1",
                            id,
                            facts.path,
                            facts.size,
                            facts.modified,
                            facts.version,
                            seq
                        )
                        .execute(&mut *tx)
                        .await?;
                        (*id, *renamed)
                    }
                    GroupFile::New(facts) => {
                        done.added += 1;
                        (insert_file(&mut tx, self.context.new_id(), location, facts, seq, now).await?, true)
                    }
                };
                files.push((id, part.position, moved));
            }
            let Some(&(first, _, _)) = files.first() else { continue };
            let ids: HashSet<Uuid> = files.iter().map(|f| f.0).collect();

            // Only known files can have copies to keep or leave. A file
            // just inserted has no parts until this group places it.
            let known = files.iter().filter(|(id, _, _)| before.contains_key(id));
            // The copies the group could keep: its files', then the also's.
            let mut candidates: Vec<Candidate> = Vec::new();
            for &(id, _, moved) in known.clone() {
                let rows = sqlx::query!(
                    r#"SELECT c.id AS "id!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id
                       WHERE p.file_id = ?1 AND c.origin = 'scanned' AND c.part_of IS NULL"#,
                    id
                )
                .fetch_all(&mut *tx)
                .await?;
                for row in rows {
                    let at = match candidates.iter().position(|c| c.id == row.id) {
                        Some(at) => at,
                        None => {
                            candidates.push(Candidate::read(&mut tx, &library, first, row.id, &group.guess).await?);
                            candidates.len() - 1
                        }
                    };
                    candidates[at].ours += 1;
                    candidates[at].kept |= !moved;
                }
            }
            for copy in &group.also {
                if !candidates.iter().any(|c| c.id == *copy)
                    && sqlx::query_scalar!(
                        r#"SELECT 1 AS "x!: i64" FROM copies WHERE id = ?1 AND origin = 'scanned'"#,
                        copy
                    )
                    .fetch_optional(&mut *tx)
                    .await?
                    .is_some()
                    && present_parts(&mut tx, *copy).await?.is_empty()
                {
                    let mut left = Candidate::read(&mut tx, &library, first, *copy, &group.guess).await?;
                    left.left = true;
                    candidates.push(left);
                }
            }
            candidates.retain(|c| !taken.contains(&c.id));
            candidates.sort_by(|a, b| b.ours.cmp(&a.ours).then(a.id.cmp(&b.id)));

            // Kept as it is, its work too; else the name's work, found or
            // made, which the copy takes if it's still the group's.
            // A name that gives ids is looked up by them: it may be how
            // the owner put a match right.
            let named = |c: &Candidate| c.named && group.guess.ids.is_empty();
            let kept = candidates
                .iter()
                .find(|c| !c.left && (c.by_owner || c.kept || named(c)))
                .map(|c| (c.id, c.work, c.by_owner));
            // With only a copy of missing files of the name, it's that one,
            // and its work: no need to look the name up.
            let only_left = candidates.iter().all(|c| c.left);
            let kept =
                kept.or_else(|| candidates.iter().find(|c| c.left && only_left).map(|c| (c.id, c.work, c.by_owner)));
            let mut inserted = false;
            let (copy, work, by_owner) = match kept {
                Some(kept) => kept,
                None => {
                    // Use the facts just inserted. A known file keeps its
                    // stored fingerprint even when its path changes.
                    let stored;
                    let print = match group.parts.first().map(|p| &p.file) {
                        Some(GroupFile::New(facts)) => facts.fingerprint.as_deref().map(|f| (f, facts.size)),
                        _ => {
                            stored = sqlx::query!("SELECT fingerprint, size FROM files WHERE id = ?1", first)
                                .fetch_one(&mut *tx)
                                .await?;
                            stored.fingerprint.as_deref().map(|f| (f, stored.size))
                        }
                    };
                    let work = self.work_for(&mut tx, &library, &group.guess, print, Some(first), seq, now).await?;
                    works.push(work);
                    let mut chosen = None;
                    for c in candidates.iter().filter(|c| !c.left) {
                        let present = present_parts(&mut tx, c.id).await?;
                        let whole = group.stack && !present.is_empty() && present.iter().all(|f| ids.contains(f));
                        if c.work == work || c.ours >= 2 || whole {
                            chosen = Some(c);
                            break;
                        }
                    }
                    // Else a copy of only missing files of the name, which
                    // the group writes again: it keeps its work.
                    let left = candidates.iter().find(|c| c.left);
                    match (chosen, left) {
                        (None, Some(c)) => (c.id, c.work, c.by_owner),
                        (Some(c), _) => {
                            if c.work != work {
                                sqlx::query!("UPDATE copies SET work_id = ?2 WHERE id = ?1", c.id, work)
                                    .execute(&mut *tx)
                                    .await?;
                                // With any the group doesn't have.
                                moves.add(&mut tx, c.id).await?;
                            }
                            (c.id, work, false)
                        }
                        (None, None) => {
                            let copy = insert_copy(
                                &mut tx,
                                self.context.new_id(),
                                work,
                                group.guess.edition.as_deref(),
                                seq,
                                now,
                            )
                            .await?;
                            inserted = true;
                            (copy, work, false)
                        }
                    }
                }
            };
            taken.insert(copy);
            works.push(work);
            works.extend(candidates.iter().map(|c| c.work));
            // insert_copy already wrote the edition, key and sequence number.
            if !inserted && !by_owner {
                let key = edition_key(group.guess.edition.as_deref());
                let old =
                    sqlx::query_scalar!("SELECT edition_key FROM copies WHERE id = ?1 AND NOT edition_by_owner", copy)
                        .fetch_optional(&mut *tx)
                        .await?;
                sqlx::query!(
                    "UPDATE copies SET edition = ?2, edition_key = ?3 WHERE id = ?1 AND NOT edition_by_owner",
                    copy,
                    group.guess.edition,
                    key
                )
                .execute(&mut *tx)
                .await?;
                // A renamed edition keeps the places made in it.
                if let Some(old) = old {
                    crate::editions::rekey_copy(&mut tx, copy, work, &old, &key).await?;
                }
            }
            if !inserted {
                sqlx::query!("UPDATE copies SET seq = ?2 WHERE id = ?1", copy, seq).execute(&mut *tx).await?;
            }

            // Its files leave other copies the scanner keeps, and the
            // copies following those (a double episode's others) go with
            // them: their works' availability follows.
            for &(id, _, _) in known {
                let followers = sqlx::query_scalar!(
                    r#"SELECT DISTINCT c.work_id AS "w!: Uuid" FROM copies c
                       WHERE c.part_of IN (SELECT p.copy_id FROM copy_parts p WHERE p.file_id = ?1 AND p.copy_id != ?2)"#,
                    id,
                    copy
                )
                .fetch_all(&mut *tx)
                .await?;
                works.extend(followers);
                // Check only this file's parts to avoid listing all scanned copies.
                sqlx::query!(
                    "DELETE FROM copy_parts WHERE file_id = ?1 AND copy_id != ?2
                         AND EXISTS (SELECT 1 FROM copies c WHERE c.id = copy_parts.copy_id
                                     AND c.origin = 'scanned' AND c.part_of IS NOT ?2)",
                    id,
                    copy
                )
                .execute(&mut *tx)
                .await?;
            }
            // Every part set aside, below 0, then put where it goes.
            let parts = if inserted {
                Vec::new()
            } else {
                sqlx::query!(
                    r#"SELECT p.file_id AS "file!: Uuid", p.position, f.missing_since IS NOT NULL AS "missing!: bool"
                   FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = ?1 ORDER BY p.position"#,
                    copy
                )
                .fetch_all(&mut *tx)
                .await?
            };
            for (n, part) in parts.iter().enumerate() {
                let aside = -1 - i64::try_from(n).unwrap_or(0);
                sqlx::query!(
                    "UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2",
                    copy,
                    part.file,
                    aside
                )
                .execute(&mut *tx)
                .await?;
            }
            let ours: HashSet<i64> = files.iter().map(|f| f.1).collect();
            for &(id, position, _) in &files {
                if parts.iter().any(|p| p.file == id) {
                    sqlx::query!(
                        "UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2",
                        copy,
                        id,
                        position
                    )
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query!(
                        "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, ?2, ?3)",
                        copy,
                        position,
                        id
                    )
                    .execute(&mut *tx)
                    .await?;
                }
            }
            // The copy's other files keep their places, unless one of the
            // group's took it: a missing one then goes, and one that's
            // there (another group's, in a later call) goes after the rest.
            let mut after = parts.iter().map(|p| p.position).chain(ours.iter().copied()).max().unwrap_or(0).max(0);
            for part in parts.iter().filter(|p| !ids.contains(&p.file)) {
                let position = if !ours.contains(&part.position) {
                    part.position
                } else if part.missing {
                    sqlx::query!("DELETE FROM files WHERE id = ?1", part.file).execute(&mut *tx).await?;
                    done.replaced.push(part.file);
                    continue;
                } else {
                    after += 1;
                    after
                };
                sqlx::query!(
                    "UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2",
                    copy,
                    part.file,
                    position
                )
                .execute(&mut *tx)
                .await?;
            }
            // A double episode's other episodes have copies of their own.
            if !additions {
                works.extend(self.follow_episodes(&mut tx, &library, copy, &group.guess, seq, now).await?);
            }
            moves.files.extend(&ids);
            // Only a known file can carry labels or a date from a former title.
            if ids.iter().any(|id| before.contains_key(id)) {
                let titles: Vec<Uuid> = titles_of(&mut tx, first, library.id).await?.into_iter().map(|t| t.0).collect();
                for id in &ids {
                    let Some(had) = before.get(id) else { continue };
                    let stays = had.iter().map(|(work, _)| *work).filter(|work| titles.contains(work));
                    moves.stay.extend(stays.map(|work| (*id, work)));
                }
                for (id, _, _) in &files {
                    let Some(had) = before.get(id) else { continue };
                    for ((from, added), to) in went(had, &titles) {
                        if moves.alone(&mut tx, to).await? {
                            dates.push((to, added));
                        }
                        labels_follow(&mut tx, from, to, moves, seq).await?;
                    }
                }
            }
            // A work found or made for the name is in its library now, so
            // a later group of the same name finds it.
            if kept.is_none() {
                // Count the first episode immediately so the show is
                // found by name and gets its change number in order.
                availability_of(&mut tx, work, |id| !additions || parents.insert(id), now).await?;
            }
        }
        works.sort_unstable();
        works.dedup();
        // Every empty copy first: one going takes its followers along.
        for &work in &works {
            remove_empty_copies(&mut tx, work).await?;
        }
        // New copies already counted above need only their seasons'
        // and shows' final totals. A move can leave a work empty.
        for parent in parents {
            crate::shows::tree_availability(&mut tx, parent, now).await?;
        }
        let mut pictured = HashSet::new();
        for work in works {
            if !additions {
                availability(&mut tx, work, now).await?;
            }
            // All parts are in place. Each season and show takes its
            // pictures from all its episodes together.
            crate::local::local_artwork_for(&mut tx, &self.context, work, |id| !additions || pictured.insert(id))
                .await?;
        }
        self.bring_dates_added(&mut tx, library.id, &dates).await?;
        crate::local::nfo_ratings(&mut tx, location, rated, seq).await?;
        tx.commit().await?;
        Ok(done)
    }

    /// One of `moves` left the title `from` for `to`: where `to` has no files
    /// of its own, its date in `library` is the one `from` had, among those
    /// [`titles_of`] read before (`had`).
    pub(crate) async fn date_follows(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        library: Uuid,
        had: &[(Uuid, i64)],
        (from, to): (Uuid, Uuid),
        moves: &Moves,
    ) -> Result<(), CatalogError> {
        if moves.alone(tx, to).await? {
            let dates: Vec<_> = had.iter().filter(|(work, _)| *work == from).map(|(_, added)| (to, *added)).collect();
            self.bring_dates_added(tx, library, &dates).await?;
        }
        Ok(())
    }

    /// Files the source no longer has: their copies are hidden, as if they
    /// had gone, until they return or [`Catalog::remove_missing`] removes
    /// them; while their location is holding ([`Catalog::set_holding`]), or
    /// they're on a drive that's away ([`Catalog::set_drives`]), they show
    /// as missing instead.
    pub async fn files_missing(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        self.set_missing(ids, true).await
    }

    /// Missing files the source has again.
    pub async fn files_returned(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        self.set_missing(ids, false).await
    }

    /// Whether `location` holds its missing files (scanning.md#finding-changes):
    /// so many are missing that none is taken for gone, and their copies
    /// show as missing rather than hidden. Its works with missing files are
    /// counted again when that changes. Returns whether it did.
    pub async fn set_holding(&self, location: Uuid, holding: bool) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let changed = hold(&mut tx, location, holding, now).await?;
        tx.commit().await?;
        Ok(changed)
    }

    async fn set_missing(&self, ids: &[Uuid], missing: bool) -> Result<(), CatalogError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        let since = missing.then_some(now);
        let mut works = Vec::new();
        for id in ids {
            let changed = sqlx::query!(
                "UPDATE files SET missing_since = ?2, change_seq = ?3
                 WHERE id = ?1 AND (missing_since IS NULL) = (?2 IS NOT NULL)",
                id,
                since,
                seq
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed > 0 {
                works.extend(works_of_file(&mut tx, *id).await?);
            }
        }
        works.sort_unstable();
        works.dedup();
        for work in works {
            availability(&mut tx, work, now).await?;
            // A missing file's pictures don't count; one back, they do.
            local_artwork(&mut tx, &self.context, work).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Removes a location's files missing for longer than [`MISSING_FOR`],
    /// but for those on a drive that's away, and copies left with no files.
    /// Their works stay (catalog.md#when-works-go). A stack's missing disc
    /// stays while another of its parts is there, so that the copy shows it
    /// can't play whole. Returns how many files went.
    pub async fn remove_missing(&self, location: Uuid, name_of: crate::NameOf<'_>) -> Result<u64, CatalogError> {
        let now = self.context.now_ms();
        let before = now.saturating_sub(MISSING_FOR);
        let mut tx = self.db.write().await?;
        let gone = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM files f WHERE f.location_id = ?1 AND f.missing_since <= ?2
                 AND f.drive_id IS NULL
                 AND NOT EXISTS (SELECT 1 FROM copy_parts p JOIN copy_parts q ON q.copy_id = p.copy_id
                                 JOIN files g ON g.id = q.file_id
                                 WHERE p.file_id = f.id AND (g.missing_since IS NULL OR g.missing_since > ?2
                                                             OR g.drive_id IS NOT NULL))"#,
            location,
            before
        )
        .fetch_all(&mut *tx)
        .await?;
        let removed = remove_files(&mut tx, &self.context, &gone, name_of, now).await?;
        tx.commit().await?;
        Ok(removed)
    }

    /// A page of a library's top-level works (movies, shows…) that
    /// `access` sees, by title, with their copies in every library it sees;
    /// only those one of whose copies plays now, where `available_only`
    /// (catalog.md#availability-and-wants). `total` counts the same works.
    /// A show's count its episodes the rules let through, so one whose
    /// episodes a label hides counts, and is available, as it's seen.
    pub async fn library_works(
        &self,
        access: &Access,
        library: Uuid,
        after: Option<(String, Uuid)>,
        limit: u32,
        available_only: bool,
    ) -> Result<WorksPage, CatalogError> {
        let filter = crate::WorksFilter { available: available_only, ..crate::WorksFilter::default() };
        self.library_works_filtered(access, library, after, limit, &filter).await
    }

    /// The work a new copy belongs to, by catalog.md#grouping-files-into-copies:
    /// a work with one of the ids the name gives; without ids, the work of
    /// another file (not `except`) with the same fingerprint and size; a
    /// work not yet identified in the library with the same title and year,
    /// whatever its case (one without ids, when the name gives some, which it
    /// then has too); else a new one.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    pub(crate) async fn work_for(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        library: &Library,
        guess: &Guess,
        fingerprint: Option<(&[u8], i64)>,
        except: Option<Uuid>,
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
        if let Some(episode) = &guess.episode {
            let found =
                crate::shows::episodes_for(tx, &self.context, library, guess, episode, except, seq, now).await?;
            return found.first().copied().ok_or(CatalogError::Db(sqlx::Error::RowNotFound));
        }
        for (provider, value) in &guess.ids {
            let found = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = ?2 AND value = ?3"#,
                provider,
                guess.kind,
                value
            )
            .fetch_optional(&mut **tx)
            .await?;
            if let Some(work) = found {
                return Ok(work);
            }
        }
        let has_ids = !guess.ids.is_empty();
        if !has_ids && let Some((fingerprint, size)) = fingerprint {
            let found = sqlx::query_scalar!(
                r#"SELECT c.work_id AS "w!: Uuid" FROM files f
                   JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
                   WHERE f.fingerprint = ?1 AND f.size = ?2 AND w.kind = ?3 AND f.id IS NOT ?4 LIMIT 1"#,
                fingerprint,
                size,
                guess.kind,
                except
            )
            .fetch_optional(&mut **tx)
            .await?;
            if let Some(work) = found {
                return Ok(work);
            }
        }
        if let Some(work) = named(tx, library, guess.kind, (&guess.title, guess.year), !has_ids).await? {
            add_ids(tx, work, guess).await?;
            return Ok(work);
        }
        let id = self.context.new_id();
        let named = (guess.title.as_str(), guess.year.map(i64::from));
        new_work(tx, id, guess.kind, &library.language, named, now, seq).await?;
        add_ids(tx, id, guess).await?;
        Ok(id)
    }
}

/// The work of `kind` in `library` with this title and year, whatever its case:
/// the one written so ([`written_as`]), else the first that differs only in
/// capitals of any script ([`crate::same_but_case`]), as SQLite ignores case only
/// from A to Z. Two a library has already stay two: what is written as one of
/// them is that one's.
pub(crate) async fn named(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    kind: &str,
    (title, year): (&str, Option<i32>),
    ids_too: bool,
) -> Result<Option<Uuid>, CatalogError> {
    if let Some(work) = written_as(tx, library, kind, (title, year), ids_too).await? {
        return Ok(Some(work));
    }
    // Names alike sort alike, and there's an index for that. One the owner
    // sorts otherwise isn't found.
    let sort = sort_title(title);
    let rows = sqlx::query!(
        r#"SELECT w.id AS "id!: Uuid", w.title
           FROM works w INDEXED BY works_by_title CROSS JOIN library_works lw ON lw.work_id = w.id
           WHERE lw.library_id = ?1 AND w.kind = ?2 AND w.sort_title = ?3 AND w.year IS ?4
             AND w.parent_id IS NULL AND (w.kind = 'show' OR w.origin = 'unidentified')
             AND (?5 OR NOT EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id))
           ORDER BY w.id"#,
        library.id,
        kind,
        sort,
        year,
        ids_too
    )
    .fetch_all(&mut **tx)
    .await?;
    // Without its article, a title sorts as another does.
    Ok(rows.into_iter().find(|w| crate::same_but_case(&w.title, title)).map(|w| w.id))
}

/// The first work of `kind` in `library` with this title, A to Z in any case, and
/// year: a show, or a movie not yet identified. Only one without ids, unless
/// `ids_too`.
async fn written_as(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    kind: &str,
    (title, year): (&str, Option<i32>),
    ids_too: bool,
) -> Result<Option<Uuid>, CatalogError> {
    // A scan asks this of each new film. The index and the order are named
    // because some statistics have SQLite read the whole library instead.
    Ok(sqlx::query_scalar!(
        r#"SELECT w.id AS "w!: Uuid"
           FROM works w INDEXED BY works_by_name CROSS JOIN library_works lw ON lw.work_id = w.id
           WHERE lw.library_id = ?1 AND w.kind = ?2 AND w.title = ?3 COLLATE NOCASE AND w.year IS ?4
             AND w.parent_id IS NULL AND (w.kind = 'show' OR w.origin = 'unidentified')
             AND (?5 OR NOT EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id))
           ORDER BY w.id LIMIT 1"#,
        library.id,
        kind,
        title,
        year,
        ids_too
    )
    .fetch_optional(&mut **tx)
    .await?)
}

/// Makes `id` a work of `kind` waiting to be identified, in `language`,
/// named `title` and `year` as its files say, added at `added`.
pub(crate) async fn new_work(
    tx: &mut Transaction<'static, Sqlite>,
    id: Uuid,
    kind: &str,
    language: &str,
    (title, year): (&str, Option<i64>),
    added: i64,
    seq: i64,
) -> Result<(), CatalogError> {
    let sort = sort_title(title);
    sqlx::query!(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, field_sources, added, seq)
         VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, 'unidentified', '{\"title\":\"generated\",\"year\":\"generated\"}', ?7, ?8)",
        id,
        kind,
        language,
        title,
        sort,
        year,
        added,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Gives `work` the ids `guess` names that no other work has.
async fn add_ids(tx: &mut Transaction<'static, Sqlite>, work: Uuid, guess: &Guess) -> Result<(), CatalogError> {
    for (provider, value) in &guess.ids {
        sqlx::query!(
            "INSERT INTO work_ids (provider, kind, value, work_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
            provider,
            guess.kind,
            value,
            work
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// What a write needs of a location's library.
pub(crate) struct Library {
    pub(crate) id: Uuid,
    pub(crate) language: String,
    /// The location the files are in.
    pub(crate) location: Uuid,
}

async fn library_of(tx: &mut Transaction<'static, Sqlite>, location: Uuid) -> Result<Library, CatalogError> {
    let row = sqlx::query!(
        r#"SELECT b.id AS "id!: Uuid", b.language FROM locations l JOIN libraries b ON b.id = l.library_id WHERE l.id = ?1"#,
        location
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(Library { id: row.id, language: row.language, location })
}

/// The library of the location `file` is in.
pub(crate) async fn library_of_file(
    tx: &mut Transaction<'static, Sqlite>,
    file: Uuid,
) -> Result<Library, CatalogError> {
    let location = sqlx::query_scalar!(r#"SELECT location_id AS "l!: Uuid" FROM files WHERE id = ?1"#, file)
        .fetch_one(&mut **tx)
        .await?;
    library_of(tx, location).await
}

async fn drives_of(tx: &mut Transaction<'static, Sqlite>, files: &[(Uuid, Option<Uuid>)]) -> Result<(), CatalogError> {
    for (file, drive) in files {
        sqlx::query!("UPDATE files SET drive_id = ?2 WHERE id = ?1", file, drive).execute(&mut **tx).await?;
    }
    Ok(())
}

async fn insert_file(
    tx: &mut Transaction<'static, Sqlite>,
    id: Uuid,
    location: Uuid,
    file: &FileFacts,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    sqlx::query!(
        "INSERT INTO files (id, location_id, path, size, modified, version, fingerprint, change_seq, added)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        id,
        location,
        file.path,
        file.size,
        file.modified,
        file.version,
        file.fingerprint,
        seq,
        now
    )
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

async fn insert_copy(
    tx: &mut Transaction<'static, Sqlite>,
    id: Uuid,
    work: Uuid,
    edition: Option<&str>,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    let key = edition_key(edition);
    sqlx::query!(
        "INSERT INTO copies (id, work_id, edition, edition_key, origin, added, seq)
         VALUES (?1, ?2, ?3, ?4, 'scanned', ?5, ?6)",
        id,
        work,
        edition,
        key,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// [`Catalog::let_go`], in `tx`.
pub(crate) async fn let_go(tx: &mut Transaction<'static, Sqlite>, ids: &[Uuid], now: i64) -> Result<(), CatalogError> {
    let mut works = Vec::new();
    for id in ids {
        sqlx::query!(
            "UPDATE files SET drive_id = NULL, missing_since = CASE WHEN missing_since IS NOT NULL THEN ?2 END
             WHERE id = ?1",
            id,
            now
        )
        .execute(&mut **tx)
        .await?;
        works.extend(works_of_file(tx, *id).await?);
    }
    works.sort_unstable();
    works.dedup();
    for work in works {
        availability(tx, work, now).await?;
    }
    Ok(())
}

/// Sets whether `location` holds its missing files
/// ([`Catalog::set_holding`]), counting its works with missing files again
/// when that changes, and says whether it did.
pub(crate) async fn hold(
    tx: &mut Transaction<'static, Sqlite>,
    location: Uuid,
    holding: bool,
    now: i64,
) -> Result<bool, CatalogError> {
    let changed = sqlx::query!("UPDATE locations SET holding = ?2 WHERE id = ?1 AND holding != ?2", location, holding)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    if changed > 0 {
        let works = sqlx::query_scalar!(
            r#"SELECT DISTINCT c.work_id AS "work!: Uuid" FROM files f
               JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               WHERE f.location_id = ?1 AND f.missing_since IS NOT NULL"#,
            location
        )
        .fetch_all(&mut **tx)
        .await?;
        for work in works {
            availability(tx, work, now).await?;
        }
    }
    Ok(changed > 0)
}

async fn works_of_file(tx: &mut Transaction<'static, Sqlite>, file: Uuid) -> Result<Vec<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT DISTINCT c.work_id AS "w!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?1"#,
        file
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// A copy a group could keep ([`Catalog::regroup`]).
struct Candidate {
    id: Uuid,
    work: Uuid,
    by_owner: bool,
    /// Its work has the title and year the group's name gives, whatever its
    /// case.
    named: bool,
    /// How many of the group's files it has, and whether one of them
    /// wasn't moved.
    ours: usize,
    kept: bool,
    /// It has none of them, only missing files of the group's name.
    left: bool,
}

impl Candidate {
    /// `copy` as a candidate for the group of `guess`, whose first file is
    /// `first`.
    async fn read(
        tx: &mut Transaction<'static, Sqlite>,
        library: &Library,
        first: Uuid,
        copy: Uuid,
        guess: &Guess,
    ) -> Result<Self, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", c.work_by_owner AS "by_owner!: bool", w.title,
                      w.title = ?2 COLLATE NOCASE AS "written!: bool", w.year IS ?3 AS "same_year!: bool"
               FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = ?1"#,
            copy,
            guess.title,
            guess.year
        )
        .fetch_one(&mut **tx)
        .await?;
        // An episode is still the name's while its numbers are, whatever
        // its show's folder is now called, unless the name is another
        // show's.
        let named = match &guess.episode {
            Some(episode) => crate::shows::names_episode(tx, library, first, row.work, guess, episode).await?,
            // In any script's capitals too, but not where another work
            // is written as the name is: the file was renamed to join that one.
            // SQLite takes I for i's capital alone, so that says nothing of a
            // work with an ı, which it may be too.
            None if row.written || !row.same_year => row.same_year,
            None => {
                let name = (guess.title.as_str(), guess.year);
                crate::same_but_case(&row.title, &guess.title)
                    && (row.title.contains('ı')
                        || written_as(tx, library, guess.kind, name, guess.ids.is_empty()).await?.is_none())
            }
        };
        Ok(Self { id: copy, work: row.work, by_owner: row.by_owner, named, ours: 0, kept: false, left: false })
    }
}

/// The titles the scanned file `file` is, a double episode's in order, each
/// with the date it was added to `library`: its copy's, or earlier where the
/// title has no other (moving in may have brought it).
pub(crate) async fn titles_of(
    tx: &mut Transaction<'static, Sqlite>,
    file: Uuid,
    library: Uuid,
) -> Result<Vec<(Uuid, i64)>, CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT w.id AS "work!: Uuid",
                  COALESCE((SELECT min(lw.added, c.added) FROM library_works lw
                            WHERE lw.work_id = w.id AND lw.library_id = ?2 AND lw.copies = 1), c.added) AS "added!: i64"
           FROM copy_parts p JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
           LEFT JOIN works s ON s.id = w.parent_id
           WHERE p.file_id = ?1 AND c.origin = 'scanned'
           ORDER BY c.part_of IS NOT NULL, s."index", w."index", w.id"#,
        file,
        library
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|row| (row.work, row.added)).collect())
}

/// Which title each of `titles` that a file wasn't before comes from, of
/// those it was (`had`): as many as it left, each its own, in order; else
/// any of those it left, or of all it still is.
fn went(had: &[(Uuid, i64)], titles: &[Uuid]) -> Vec<((Uuid, i64), Uuid)> {
    let new: Vec<Uuid> = titles.iter().copied().filter(|t| !had.iter().any(|(h, _)| h == t)).collect();
    let mut left: Vec<(Uuid, i64)> = had.iter().copied().filter(|(h, _)| !titles.contains(h)).collect();
    if left.len() == new.len() {
        return left.into_iter().zip(new).collect();
    }
    if left.is_empty() {
        left = had.to_vec();
    }
    new.iter().flat_map(|to| left.iter().map(|from| (*from, *to))).collect()
}

/// The files of `copy` that are there.
async fn present_parts(tx: &mut Transaction<'static, Sqlite>, copy: Uuid) -> Result<Vec<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT p.file_id AS "f!: Uuid" FROM copy_parts p JOIN files f ON f.id = p.file_id
           WHERE p.copy_id = ?1 AND f.missing_since IS NULL"#,
        copy
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Removes the records of `files`, gone for good or taken out by an
/// administrator, and the copies left with none. What the NFOs of those
/// that went gave works that stay is let go, as when an NFO goes
/// (`name_of` as [`crate::NameOf`]), and the works' availability and
/// pictures follow. How many went.
pub(crate) async fn remove_files(
    tx: &mut Transaction<'static, Sqlite>,
    context: &context::Context,
    files: &[Uuid],
    name_of: crate::NameOf<'_>,
    now: i64,
) -> Result<u64, CatalogError> {
    if files.is_empty() {
        return Ok(0);
    }
    let ids = crate::ids_json(files);
    let rows = sqlx::query!(
        r#"SELECT w.id AS "work!: Uuid", w.kind, w.parent_id AS "parent?: Uuid", w.root_id AS "root!: Uuid", f.sidecars
           FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
           JOIN works w ON w.id = c.work_id
           WHERE f.id IN (SELECT unhex(value) FROM json_each(?1))"#,
        ids
    )
    .fetch_all(&mut **tx)
    .await?;
    // Each work, and whether an NFO of a file going gave it anything.
    let mut works: BTreeMap<Uuid, bool> = BTreeMap::new();
    // Their seasons, then their shows, counted once each at the end.
    let (mut seasons, mut shows) = (BTreeSet::new(), BTreeSet::new());
    for row in rows {
        *works.entry(row.work).or_default() |= nfo_of(&row.sidecars).is_some_and(|nfo| nfo.gave());
        if row.kind == "episode" {
            seasons.extend(row.parent.filter(|parent| *parent != row.root));
            shows.insert(row.root);
        }
    }
    let removed = sqlx::query!("DELETE FROM files WHERE id IN (SELECT unhex(value) FROM json_each(?1))", ids)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    if works.values().any(|gave| *gave) {
        let seq = next_seq(tx).await?;
        for (work, _) in works.iter().filter(|(_, gave)| **gave) {
            crate::local::forget_gone_nfos(tx, *work, name_of, seq).await?;
        }
    }
    for work in works.into_keys() {
        remove_empty_copies(tx, work).await?;
        episode_availability(tx, work, now).await?;
        local_artwork(tx, context, work).await?;
    }
    for tree in seasons.into_iter().chain(shows) {
        crate::shows::tree_availability(tx, tree, now).await?;
    }
    Ok(removed)
}

/// Copies of `work` with no files left go (catalog.md#copies).
async fn remove_empty_copies(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    sqlx::query!(
        "DELETE FROM copies WHERE work_id = ?1 AND NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.copy_id = copies.id)",
        work
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Numbers the rows of `work` in libraries made by this write
/// (`added_seq` still NULL) with a change number of the write's own: past
/// any read before it's written, and within those read after
/// (catalog.md#changes). Nothing is taken when none was made.
pub(crate) async fn stamp_added(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    let made = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM library_works WHERE work_id = ?1 AND added_seq IS NULL) AS "made!: bool""#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    if made {
        let seq = next_seq(tx).await?;
        sqlx::query!("UPDATE library_works SET added_seq = ?2 WHERE work_id = ?1 AND added_seq IS NULL", work, seq)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Brings `work`'s rows in `library_works` up to date with its copies: in
/// each library, how many it has and how many play now (every part's file
/// there, in a reachable location; a stack's discs numbered 1 to n, its
/// missing disc kept while the others are there; a file alone plays
/// whole); and when it first had one. A copy with a file missing from a
/// location that isn't holding its missing files doesn't count: it's
/// hidden as if it had gone, until its file is back or it's removed
/// (scanning.md#finding-changes). A work with no copies left is marked
/// so, for removing it later (catalog.md#when-works-go).
pub(crate) async fn availability(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    availability_of(tx, work, |_| true, now).await
}

/// [`availability`] for an episode alone, leaving its season's and show's
/// rows to the caller: for many episodes of one show at once.
pub(crate) async fn episode_availability(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    availability_of(tx, work, |_| false, now).await
}

async fn availability_of(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    mut count_parent: impl FnMut(Uuid) -> bool,
    now: i64,
) -> Result<(), CatalogError> {
    let Some(tree) = sqlx::query!(
        r#"SELECT kind, parent_id AS "parent?: Uuid", root_id AS "root!: Uuid" FROM works WHERE id = ?1"#,
        work
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    // A show and its seasons count their episodes.
    if tree.kind == "show" || tree.kind == "season" {
        return crate::shows::tree_availability(tx, work, now).await;
    }
    let rows = sqlx::query!(
        r#"WITH per_copy AS (
               SELECT c.id, c.added, l.library_id,
                      CASE WHEN c.origin = 'scanned' AND COUNT(*) > 1
                                AND (MIN(p.position) <> 1 OR MAX(p.position) <> COUNT(*)) THEN 0
                           ELSE MIN(CASE WHEN f.missing_since IS NULL AND l.reachable = 1 THEN 1 ELSE 0 END) END AS ok,
                      MAX(f.missing_since IS NOT NULL) AS gone
               FROM visible_copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
               JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1
               GROUP BY c.id, l.library_id)
           SELECT library_id AS "library!: Uuid", COUNT(*) AS "copies!: i64", SUM(ok) AS "reachable!: i64",
                  MIN(added) AS "added!: i64", SUM(gone = 0) AS "present!: i64",
                  NOT EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = ?1
                              AND lw.library_id = per_copy.library_id AND lw.reachable > 0) AS "fresh!: bool"
           FROM per_copy GROUP BY library_id"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in &rows {
        if row.reachable > 0 {
            crate::follows::playable(tx, work, &tree.kind, tree.root, row.library, row.fresh, now).await?;
        }
        sqlx::query!(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT ?1, id, parent_id, root_id, kind, ?3, ?4, ?5 FROM works WHERE id = ?2
             ON CONFLICT (library_id, work_id) DO UPDATE SET
                 parent_id = excluded.parent_id, root_id = excluded.root_id, copies = excluded.copies,
                 reachable = excluded.reachable, added = min(coalesce(added, excluded.added), excluded.added)",
            row.library,
            work,
            row.copies,
            row.reachable,
            row.added
        )
        .execute(&mut **tx)
        .await?;
    }
    stamp_added(tx, work).await?;
    // A copy arrived: every want of the work for its library still
    // open (a failed one too) is met (automation.md#wants). One held
    // while its files are missing meets none.
    for row in rows.iter().filter(|row| row.present > 0) {
        sqlx::query!(
            "UPDATE wants SET state = 'met', note = NULL, progress = NULL, done_at = NULL, ended = ?2,
                    seq = (SELECT value FROM catalog_seq WHERE id = 1)
             WHERE work_id = ?1 AND library_id = ?3 AND state NOT IN ('met', 'missed')",
            work,
            now,
            row.library
        )
        .execute(&mut **tx)
        .await?;
    }
    // Rows of libraries it has no copy in now, but those a request puts
    // it in (requested.rs). A recording's wanted work joins its library
    // when its copy arrives (wants.rs).
    sqlx::query!(
        "DELETE FROM library_works WHERE work_id = ?1 AND library_id NOT IN (
             SELECT l.library_id FROM visible_copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
             JOIN locations l ON l.id = f.location_id WHERE c.work_id = ?1)
           AND library_id NOT IN (SELECT library_id FROM requests WHERE work_id = ?1)",
        work
    )
    .execute(&mut **tx)
    .await?;
    none_left(tx, work, &rows.iter().map(|row| row.library).collect::<Vec<_>>()).await?;
    if tree.kind == "episode" {
        // Whether a double file's episode is seen, and on its own, goes by
        // which of its copies each library has (double_files.rs). One may move, go or come
        // back while the library keeps another, which no trigger sees.
        sqlx::query!(
            "DELETE FROM show_watch WHERE show_id = ?2
               AND EXISTS (SELECT 1 FROM copies c WHERE c.work_id = ?1
                           AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))",
            work,
            tree.root
        )
        .execute(&mut **tx)
        .await?;
    }
    let gone = if rows.is_empty() { Some(now) } else { None };
    sqlx::query!(
        "UPDATE works SET copies_gone = CASE WHEN ?2 IS NULL THEN NULL ELSE coalesce(copies_gone, ?2) END,
             added = coalesce(added, ?3)
         WHERE id = ?1",
        work,
        gone,
        now
    )
    .execute(&mut **tx)
    .await?;
    if tree.kind == "episode" {
        if let Some(parent) = tree.parent
            && parent != tree.root
            && count_parent(parent)
        {
            crate::shows::tree_availability(tx, parent, now).await?;
        }
        if count_parent(tree.root) {
            crate::shows::tree_availability(tx, tree.root, now).await?;
        }
    }
    Ok(())
}

/// `work`'s rows outside `libraries`, those it has copies in, are kept for a
/// request alone: they say none is left, and nothing arrived, so Recently
/// Added leaves it out and dates it anew once a file comes.
pub(crate) async fn none_left(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    libraries: &[Uuid],
) -> Result<(), CatalogError> {
    let libraries = crate::ids_json(libraries);
    sqlx::query!(
        "UPDATE library_works SET copies = 0, reachable = 0, added = NULL WHERE work_id = ?1 AND copies > 0
             AND library_id NOT IN (SELECT unhex(value) FROM json_each(?2))",
        work,
        libraries
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// An edition as compared: lower case, without spaces or punctuation, an
/// accent and its letter as one character (as a Mac writes "é" as two in
/// its names); '' for none (catalog.md#grouping-files-into-copies). Greek's
/// `ς` stays apart from `σ`: progress is kept by these keys, and a person's
/// places under two keys that became one would lose one of them.
pub fn edition_key(edition: Option<&str>) -> String {
    edition.unwrap_or_default().nfc().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The key a title sorts by: lower case ([`crate::alike`]), without a
/// leading English article, so "The Matrix" sorts under M.
pub fn sort_title(title: &str) -> String {
    let lower = crate::alike(title.trim());
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = lower.strip_prefix(article)
            && !rest.trim().is_empty()
        {
            return rest.trim_start().to_owned();
        }
    }
    lower
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_compare_without_case_spaces_or_punctuation() {
        assert_eq!(edition_key(Some("Director's Cut")), edition_key(Some("directors cut")));
        assert_eq!(edition_key(None), "");
        // As a Mac names it, "e" and its accent apart, and as one.
        assert_eq!(edition_key(Some("Cafe\u{301} Cut")), edition_key(Some("Caf\u{e9} cut")));
        assert_eq!(edition_key(Some("Cafe\u{301} Cut")), "caf\u{e9}cut");
        assert_ne!(edition_key(Some("Τελικός")), edition_key(Some("ΤΕΛΙΚΌΣ")), "as the keys stored are");
    }

    #[test]
    fn titles_sort_without_their_article() {
        assert_eq!(sort_title("The Matrix"), "matrix");
        assert_eq!(sort_title("A"), "a");
        assert_eq!(sort_title("The "), "the");
        assert_eq!(sort_title("Anatomy"), "anatomy");
        // Turkish's dotted capital İ sorts as an i, not an i with a dot above.
        assert_eq!(sort_title("İSTANBUL"), "istanbul");
    }
}
