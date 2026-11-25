//! What scanning writes (scanning.md#a-files-way-in, steps 1 to 5): files
//! as their location's source reports them, grouped into copies of works
//! by catalog.md#grouping-files-into-copies, and the availability that
//! follows (catalog.md#availability-and-wants).
//!
//! Each call is one short transaction, and reads nothing from outside: the
//! scanner reads files first and hands over what it found.

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::{Catalog, CatalogError, next_seq, now_ms};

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
    /// The copy it's a part of (the first, when it's in several), and its
    /// place there: its disc's number in a stack, else 0.
    pub copy: Option<Uuid>,
    pub position: Option<i64>,
}

/// Whether [`Catalog::add_part`] placed a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// The copy is gone, or a file that's there holds the place.
    Taken,
    Added,
    /// It took the place of this missing file, which went.
    Replaced(Uuid),
}

/// How a moved file is placed ([`Catalog::file_moved`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Move {
    /// Every part of its copy moved, to one stack.
    pub whole: bool,
    /// Its place as its new name numbers it (0 for a whole file).
    pub position: i64,
    /// Copies of the stack its new name is in, to join in this order.
    pub into: Vec<Uuid>,
    /// With `whole`: each moved part of the copy and its new place, so a
    /// stack renamed with its discs renumbered plays in its new order.
    pub renumber: Vec<(Uuid, i64)>,
}

/// Where a moved file went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub copy: Uuid,
    /// A missing file whose place it took, which went.
    pub replaced: Option<Uuid>,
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
    /// The work's kind: `movie` so far.
    pub kind: &'static str,
    pub title: String,
    pub year: Option<i32>,
    /// Provider ids, taken as certain: (`tmdb`, `949`), (`imdb`, `tt0113277`).
    pub ids: Vec<(&'static str, String)>,
    pub edition: Option<String>,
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
                      l.root, l.reachable AS "reachable!: bool"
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
        }))
    }

    /// Every file the catalog has in a location.
    pub async fn location_files(&self, location: Uuid) -> Result<Vec<KnownFile>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", f.path, f.size, f.version, f.fingerprint, f.modified,
                      f.missing_since IS NOT NULL AS "missing!: bool",
                      p.copy_id AS "copy?: Uuid", p.position AS "position?: i64"
               FROM files f LEFT JOIN copy_parts p ON p.copy_id = (
                   SELECT q.copy_id FROM copy_parts q WHERE q.file_id = f.id ORDER BY q.copy_id LIMIT 1) AND p.file_id = f.id
               WHERE f.location_id = ?1"#,
            location
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| KnownFile {
                id: r.id,
                path: r.path,
                size: r.size,
                version: r.version,
                fingerprint: r.fingerprint,
                modified: r.modified,
                missing: r.missing,
                copy: r.copy,
                position: r.position,
            })
            .collect())
    }

    /// Whether a location's files can be read now. Its works' availability
    /// follows.
    pub async fn set_reachable(&self, location: Uuid, reachable: bool) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        let changed =
            sqlx::query!("UPDATE locations SET reachable = ?2 WHERE id = ?1 AND reachable != ?2", location, reachable)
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
            let now = now_ms(&self.context);
            for work in works {
                availability(&mut tx, work, now).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Adds new files as one copy of the work `guess` names, found or made.
    /// Returns the work.
    pub async fn add_copy(&self, location: Uuid, parts: Vec<NewPart>, guess: &Guess) -> Result<Uuid, CatalogError> {
        let now = now_ms(&self.context);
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
        availability(&mut tx, work, now).await?;
        tx.commit().await?;
        Ok(work)
    }

    /// Adds a new file to `copy` at its `position`: a disc of a stack that
    /// came later, or one written again under another name, which takes
    /// the place of the missing file there.
    pub async fn add_part(&self, location: Uuid, copy: Uuid, part: NewPart) -> Result<Placed, CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let Some(work) = sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM copies WHERE id = ?1"#, copy)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(Placed::Taken);
        };
        let Some(replaced) = free_place(&mut tx, copy, part.position).await? else {
            return Ok(Placed::Taken);
        };
        let seq = next_seq(&mut tx).await?;
        let file = insert_file(&mut tx, self.context.new_id(), location, &part.file, seq, now).await?;
        sqlx::query!(
            "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, ?2, ?3)",
            copy,
            part.position,
            file
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("UPDATE copies SET seq = ?2 WHERE id = ?1", copy, seq).execute(&mut *tx).await?;
        availability(&mut tx, work, now).await?;
        tx.commit().await?;
        Ok(match replaced {
            Some(id) => Placed::Replaced(id),
            None => Placed::Added,
        })
    }

    /// A file at the same path that changed: what it holds is read again
    /// later (its probe goes), and it stays in its copy. `same` when only
    /// its version moved, its time, size and fingerprint as they were (a
    /// chmod): its probe stays.
    pub async fn file_changed(&self, id: Uuid, facts: &FileFacts, same: bool) -> Result<(), CatalogError> {
        let now = now_ms(&self.context);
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
                "UPDATE files SET probe_error = NULL, container = NULL, video_codec = NULL, width = NULL,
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
        }
        tx.commit().await?;
        Ok(())
    }

    /// A file that went from one path and came at another, the same file
    /// by its fingerprint and size (scanning.md#finding-changes): it keeps
    /// its id. It stays in its copy while its new name says the same work
    /// and edition, at the place its new name numbers when that's free. A
    /// copy of several parts goes with it when they all moved together
    /// (`how.whole`). Else it leaves its copy for a stack's copy its new
    /// name joins (`how.into`, at its number), or a copy of its own.
    pub async fn file_moved(
        &self,
        id: Uuid,
        facts: &FileFacts,
        guess: &Guess,
        how: &Move,
    ) -> Result<Moved, CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!(
            "UPDATE files SET path = ?2, size = ?3, modified = ?4, version = ?5, missing_since = NULL, change_seq = ?6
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
        let location = sqlx::query_scalar!(r#"SELECT location_id AS "l!: Uuid" FROM files WHERE id = ?1"#, id)
            .fetch_one(&mut *tx)
            .await?;
        let library = library_of(&mut tx, location).await?;
        let current = sqlx::query!(
            r#"SELECT c.id AS "copy!: Uuid", c.work_id AS "work!: Uuid", c.edition_key, c.work_by_owner AS "by_owner!: bool",
                      p.position AS "position!: i64",
                      (SELECT COUNT(*) FROM copy_parts q WHERE q.copy_id = c.id) AS "parts!: i64"
               FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?1 ORDER BY c.id LIMIT 1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?;
        let fingerprint = facts.fingerprint.as_deref().map(|f| (f, facts.size));
        let work = self.work_for(&mut tx, &library, guess, fingerprint, Some(id), seq, now).await?;
        let edition_key = edition_key(guess.edition.as_deref());
        let mut replaced = None;
        let copy = match current {
            // A copy matched by hand stays where the owner put it; one its
            // new name still names stays too, renumbered if it can be.
            Some(c) if c.by_owner || (c.work == work && c.edition_key == edition_key) => {
                // A disc of a stack renamed without a number keeps its
                // place: 0 isn't a place in a stack.
                if c.position != how.position
                    && (how.position > 0 || c.parts == 1)
                    && let Some(r) = free_place(&mut tx, c.copy, how.position).await?
                {
                    replaced = r;
                    sqlx::query!(
                        "UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2",
                        c.copy,
                        id,
                        how.position
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                availability(&mut tx, c.work, now).await?;
                c.copy
            }
            // A stack renamed: the whole copy goes, its parts together
            // (its missing ones too); its other parts find it there.
            Some(c) if how.whole && c.parts > 1 => {
                sqlx::query!(
                    "UPDATE copies SET work_id = ?2, edition = ?3, edition_key = ?4, seq = ?5 WHERE id = ?1",
                    c.copy,
                    work,
                    guess.edition,
                    edition_key,
                    seq
                )
                .execute(&mut *tx)
                .await?;
                renumber(&mut tx, c.copy, &how.renumber).await?;
                availability(&mut tx, c.work, now).await?;
                availability(&mut tx, work, now).await?;
                c.copy
            }
            current => {
                if let Some(c) = &current {
                    sqlx::query!("DELETE FROM copy_parts WHERE file_id = ?1", id).execute(&mut *tx).await?;
                    remove_empty_copies(&mut tx, c.work).await?;
                    availability(&mut tx, c.work, now).await?;
                }
                let mut joined = None;
                for into in &how.into {
                    let into_work =
                        sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM copies WHERE id = ?1"#, into)
                            .fetch_optional(&mut *tx)
                            .await?;
                    if let Some(into_work) = into_work
                        && let Some(r) = free_place(&mut tx, *into, how.position).await?
                    {
                        replaced = r;
                        joined = Some((*into, into_work));
                        break;
                    }
                }
                let (copy, copy_work) = match joined {
                    Some(joined) => joined,
                    None => {
                        let copy =
                            insert_copy(&mut tx, self.context.new_id(), work, guess.edition.as_deref(), seq, now)
                                .await?;
                        (copy, work)
                    }
                };
                sqlx::query!(
                    "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, ?2, ?3)",
                    copy,
                    how.position,
                    id
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query!("UPDATE copies SET seq = ?2 WHERE id = ?1", copy, seq).execute(&mut *tx).await?;
                availability(&mut tx, copy_work, now).await?;
                copy
            }
        };
        // A work its name was found or made for that it didn't go to:
        // marked so, if it has no copies, for removing later.
        availability(&mut tx, work, now).await?;
        tx.commit().await?;
        Ok(Moved { copy, replaced })
    }

    /// Files the source no longer has: their copies show as unavailable
    /// until they return or [`Catalog::remove_missing`] removes them.
    pub async fn files_missing(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        self.set_missing(ids, true).await
    }

    /// Missing files the source has again.
    pub async fn files_returned(&self, ids: &[Uuid]) -> Result<(), CatalogError> {
        self.set_missing(ids, false).await
    }

    async fn set_missing(&self, ids: &[Uuid], missing: bool) -> Result<(), CatalogError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_ms(&self.context);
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
        }
        tx.commit().await?;
        Ok(())
    }

    /// Removes a location's files missing for longer than [`MISSING_FOR`],
    /// and copies left with no files. Their works stay
    /// (catalog.md#when-works-go). A stack's missing disc stays while
    /// another of its parts is there, so that the copy shows it can't play
    /// whole. Returns how many files went.
    pub async fn remove_missing(&self, location: Uuid) -> Result<u64, CatalogError> {
        let now = now_ms(&self.context);
        let before = now.saturating_sub(MISSING_FOR);
        let mut tx = self.db.write().await?;
        let works = sqlx::query_scalar!(
            r#"SELECT DISTINCT c.work_id AS "work!: Uuid" FROM files f
               JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               WHERE f.location_id = ?1 AND f.missing_since <= ?2"#,
            location,
            before
        )
        .fetch_all(&mut *tx)
        .await?;
        let removed = sqlx::query!(
            "DELETE FROM files WHERE location_id = ?1 AND missing_since <= ?2 AND NOT EXISTS (
                     SELECT 1 FROM copy_parts p JOIN copy_parts q ON q.copy_id = p.copy_id
                     JOIN files g ON g.id = q.file_id
                     WHERE p.file_id = files.id AND (g.missing_since IS NULL OR g.missing_since > ?2))",
            location,
            before
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if removed > 0 {
            next_seq(&mut tx).await?;
        }
        for work in works {
            remove_empty_copies(&mut tx, work).await?;
            availability(&mut tx, work, now).await?;
        }
        tx.commit().await?;
        Ok(removed)
    }

    /// A page of a library's top-level works (movies, shows…), by title.
    /// Which ones a profile may see comes with profiles' limits (phase 1b).
    pub async fn library_works(
        &self,
        library: Uuid,
        after: Option<(String, Uuid)>,
        limit: u32,
    ) -> Result<WorksPage, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let (after_title, after_id) = match after {
            Some((title, id)) => (Some(title), Some(id)),
            None => (None, None),
        };
        // One more than asked, to tell whether there's a next page.
        let asked = i64::from(limit).saturating_add(1);
        let mut items: Vec<WorkSummary> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year, lw.copies, lw.reachable
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL
                 AND (?2 IS NULL OR (w.sort_title, w.id) > (?2, ?3))
               ORDER BY w.sort_title, w.id LIMIT ?4"#,
            library,
            after_title,
            after_id,
            asked
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|r| WorkSummary {
            id: r.id,
            kind: r.kind,
            title: r.title,
            sort_title: r.sort_title,
            year: r.year,
            copies: r.copies,
            reachable: r.reachable,
        })
        .collect();
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM library_works WHERE library_id = ?1 AND parent_id IS NULL"#,
            library
        )
        .fetch_one(&mut *read)
        .await?;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let next = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|w| (w.sort_title.clone(), w.id))
        } else {
            None
        };
        Ok(WorksPage { items, next, total })
    }

    /// The work a new copy belongs to, by catalog.md#grouping-files-into-copies:
    /// a work with one of the ids the name gives; without ids, the work of
    /// another file (not `except`) with the same fingerprint and size; a
    /// work not yet identified in the library with the same title and year
    /// (one without ids, when the name gives some, which it then has too);
    /// else a new one.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn work_for(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        library: &Library,
        guess: &Guess,
        fingerprint: Option<(&[u8], i64)>,
        except: Option<Uuid>,
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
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
        let found = sqlx::query_scalar!(
            r#"SELECT w.id AS "w!: Uuid" FROM works w JOIN library_works lw ON lw.work_id = w.id
               WHERE lw.library_id = ?1 AND w.kind = ?2 AND w.origin = 'unidentified'
                 AND w.title = ?3 COLLATE NOCASE AND w.year IS ?4
                 AND NOT (?5 AND EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id))
               LIMIT 1"#,
            library.id,
            guess.kind,
            guess.title,
            guess.year,
            has_ids
        )
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(work) = found {
            add_ids(tx, work, guess).await?;
            return Ok(work);
        }
        let id = self.context.new_id();
        let sort = sort_title(&guess.title);
        sqlx::query!(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, field_sources, added, seq)
             VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, 'unidentified', '{\"title\":\"generated\",\"year\":\"generated\"}', ?7, ?8)",
            id,
            guess.kind,
            library.language,
            guess.title,
            sort,
            guess.year,
            now,
            seq
        )
        .execute(&mut **tx)
        .await?;
        add_ids(tx, id, guess).await?;
        Ok(id)
    }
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
struct Library {
    id: Uuid,
    language: String,
}

async fn library_of(tx: &mut Transaction<'static, Sqlite>, location: Uuid) -> Result<Library, CatalogError> {
    let row = sqlx::query!(
        r#"SELECT b.id AS "id!: Uuid", b.language FROM locations l JOIN libraries b ON b.id = l.library_id WHERE l.id = ?1"#,
        location
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(Library { id: row.id, language: row.language })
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

async fn works_of_file(tx: &mut Transaction<'static, Sqlite>, file: Uuid) -> Result<Vec<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT DISTINCT c.work_id AS "w!: Uuid" FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?1"#,
        file
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Makes `position` in `copy` free for a file: `None` when a file that's
/// there holds it; else whether a missing file held it, which goes.
async fn free_place(
    tx: &mut Transaction<'static, Sqlite>,
    copy: Uuid,
    position: i64,
) -> Result<Option<Option<Uuid>>, CatalogError> {
    let holder = sqlx::query!(
        r#"SELECT f.id AS "id!: Uuid", f.missing_since IS NOT NULL AS "missing!: bool"
           FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE p.copy_id = ?1 AND p.position = ?2"#,
        copy,
        position
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(match holder {
        None => Some(None),
        Some(h) if h.missing => {
            sqlx::query!("DELETE FROM files WHERE id = ?1", h.id).execute(&mut **tx).await?;
            Some(Some(h.id))
        }
        Some(_) => None,
    })
}

/// Gives parts of `copy` new places, all at once: first each to a place
/// of its own below 0, then each to its new place unless another part
/// holds it; any left go after the rest, in order.
async fn renumber(
    tx: &mut Transaction<'static, Sqlite>,
    copy: Uuid,
    places: &[(Uuid, i64)],
) -> Result<(), CatalogError> {
    let mut parked = Vec::new();
    for (n, (file, place)) in places.iter().enumerate() {
        let temp = -1 - i64::try_from(n).unwrap_or(0);
        let done =
            sqlx::query!("UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2", copy, file, temp)
                .execute(&mut **tx)
                .await?
                .rows_affected();
        if done > 0 {
            parked.push((*file, *place));
        }
    }
    for (file, place) in parked {
        sqlx::query!(
            "UPDATE copy_parts SET position = ?3 WHERE copy_id = ?1 AND file_id = ?2
                 AND NOT EXISTS (SELECT 1 FROM copy_parts q WHERE q.copy_id = ?1 AND q.position = ?3)",
            copy,
            file,
            place
        )
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query!(
        "UPDATE copy_parts SET position = (SELECT max(0, max(position)) FROM copy_parts WHERE copy_id = ?1) - position
         WHERE copy_id = ?1 AND position < 0",
        copy
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Copies of `work` with no files left go (catalog.md#copies).
pub(crate) async fn remove_empty_copies(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    sqlx::query!(
        "DELETE FROM copies WHERE work_id = ?1 AND NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.copy_id = copies.id)",
        work
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Brings `work`'s rows in `library_works` up to date with its copies: in
/// each library, how many it has and how many play now (every part's file
/// there, in a reachable location; a stack's discs numbered 1 to n, its
/// missing disc kept while the others are there; a file alone plays
/// whole); and when it first had one. A work with
/// no copies left is marked so, for removing it later
/// (catalog.md#when-works-go).
pub(crate) async fn availability(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    let rows = sqlx::query!(
        r#"WITH per_copy AS (
               SELECT c.id, c.added, l.library_id,
                      CASE WHEN c.origin = 'scanned' AND COUNT(*) > 1
                                AND (MIN(p.position) <> 1 OR MAX(p.position) <> COUNT(*)) THEN 0
                           ELSE MIN(CASE WHEN f.missing_since IS NULL AND l.reachable = 1 THEN 1 ELSE 0 END) END AS ok
               FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
               JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1 GROUP BY c.id, l.library_id)
           SELECT library_id AS "library!: Uuid", COUNT(*) AS "copies!: i64", SUM(ok) AS "reachable!: i64",
                  MIN(added) AS "added!: i64"
           FROM per_copy GROUP BY library_id"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in &rows {
        sqlx::query!(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT ?1, id, parent_id, root_id, kind, ?3, ?4, ?5 FROM works WHERE id = ?2
             ON CONFLICT (library_id, work_id) DO UPDATE SET
                 copies = excluded.copies, reachable = excluded.reachable, added = min(coalesce(added, excluded.added), excluded.added)",
            row.library,
            work,
            row.copies,
            row.reachable,
            row.added
        )
        .execute(&mut **tx)
        .await?;
    }
    // Rows of libraries it has no copy in now. Wants keep rows too, once
    // there are wants (catalog.md#availability-and-wants).
    sqlx::query!(
        "DELETE FROM library_works WHERE work_id = ?1 AND library_id NOT IN (
             SELECT l.library_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
             JOIN locations l ON l.id = f.location_id WHERE c.work_id = ?1)",
        work
    )
    .execute(&mut **tx)
    .await?;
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
    Ok(())
}

/// An edition as compared: lower case, without spaces or punctuation; ''
/// for none (catalog.md#grouping-files-into-copies).
pub fn edition_key(edition: Option<&str>) -> String {
    edition.unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The key a title sorts by: lower case, without a leading English article,
/// so "The Matrix" sorts under M.
pub fn sort_title(title: &str) -> String {
    let lower = title.trim().to_lowercase();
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
    }

    #[test]
    fn titles_sort_without_their_article() {
        assert_eq!(sort_title("The Matrix"), "matrix");
        assert_eq!(sort_title("A"), "a");
        assert_eq!(sort_title("The "), "the");
        assert_eq!(sort_title("Anatomy"), "anatomy");
    }
}
