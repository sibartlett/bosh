//! Wants and recorded copies (catalog.md#availability-and-wants,
//! automation.md#wants): the catalog stores wants, and automation (Live
//! TV's recording rules, in version 1) makes and changes them. Also what
//! recordings need of works: the work a guide's program is of, found among
//! the works here, and a finished recording added as a copy of it.
//!
//! A recording's wanted work joins its library when its copy arrives (a
//! request's joins at once: requested.rs): listings don't read wants yet,
//! so a recording's work with no copy isn't listed.

use std::collections::HashSet;

use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::scanned::{FileFacts, Guess, Library, availability, edition_key};
use crate::shows::EpisodeGuess;
use crate::{Catalog, CatalogError, NewLocation, next_seq};

/// The states a recording's want can be in.
pub const WANT_STATES: &[&str] = &["wanted", "recording", "met", "missed"];

/// How long met, missed and failed wants are kept.
pub const WANTS_KEPT_MS: i64 = 30 * crate::covers::DAY_MS;

/// A want to make (automation.md#wants).
#[derive(Debug, Clone)]
pub struct NewWant<'a> {
    /// The work, where it's known; else the one `guess` names, found or
    /// made in `library`.
    pub work: Option<Uuid>,
    pub guess: &'a Guess,
    /// The work's summary, for one made here (a guide's description).
    pub summary: Option<&'a str>,
    pub library: Uuid,
    /// `recording` in version 1.
    pub reason: &'static str,
    /// The recording rule that made it.
    pub rule: Option<Uuid>,
    /// The profile that made the rule.
    pub by: Option<Uuid>,
    /// When it stops being wanted (its airing's end), ms since 1970.
    pub until: Option<i64>,
}

/// A want made ([`Catalog::want`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantMade {
    pub work: Uuid,
    pub want: Uuid,
    /// The works made for it, none found: its work, and an episode's
    /// season and show where they're new too; the latest made first.
    pub made: Vec<Uuid>,
}

/// What a guide's program is, found among the works here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Work(Uuid),
    /// Its show, without the episode.
    Show(Uuid),
}

impl Catalog {
    /// The work a program of `guess` is of, among the works here: a movie
    /// by its title (or another it's known by) and year, an episode by its
    /// show's title, then its numbers, air date or title. Identified works
    /// first.
    pub async fn find_work(&self, guess: &Guess) -> Result<Option<Uuid>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        Ok(match find(&mut read, guess).await? {
            Some(Found::Work(work)) => Some(work),
            _ => None,
        })
    }

    /// Makes a want of a work, the work found or made as `new` says.
    pub async fn want(&self, new: &NewWant<'_>) -> Result<WantMade, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        // Works are only added: those after the last now are made here.
        let before: i64 =
            sqlx::query_scalar!(r#"SELECT IFNULL(MAX(rowid), 0) AS "n!: i64" FROM works"#).fetch_one(&mut *tx).await?;
        let language = sqlx::query_scalar!("SELECT language FROM libraries WHERE id = ?1", new.library)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(CatalogError::Db(sqlx::Error::RowNotFound))?;
        // Not a location's: what's found or made isn't of a folder.
        let library = Library { id: new.library, language, location: Uuid::nil() };
        let known = match new.work {
            Some(work) => sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM works WHERE id = ?1"#, work)
                .fetch_optional(&mut *tx)
                .await?
                .map(Found::Work),
            None => None,
        };
        let known = match known {
            Some(found) => Some(found),
            None => find(&mut tx, new.guess).await?,
        };
        let work = match (known, &new.guess.episode) {
            (Some(Found::Work(work)), _) => work,
            (Some(Found::Show(show)), Some(episode)) => {
                let episode = EpisodeGuess { show_folder: String::new(), folder: String::new(), ..episode.clone() };
                let found =
                    crate::shows::episodes_in(&mut tx, &self.context, &library, show, new.guess, &episode, seq, now)
                        .await?;
                found.first().copied().ok_or(CatalogError::Db(sqlx::Error::RowNotFound))?
            }
            _ => self.work_for(&mut tx, &library, new.guess, None, None, seq, now).await?,
        };
        if let Some(summary) = new.summary.filter(|s| !s.trim().is_empty()) {
            // A work made here, or one no provider gave a summary: the
            // guide's, until matching brings one.
            sqlx::query!(
                "UPDATE works SET summary = ?2, seq = ?3,
                     field_sources = json_set(field_sources, '$.summary', 'generated')
                 WHERE id = ?1 AND summary IS NULL",
                work,
                summary,
                seq
            )
            .execute(&mut *tx)
            .await?;
        }
        let id = self.context.new_id();
        sqlx::query!(
            r#"INSERT INTO wants (id, work_id, reason, rule_id, library_id, by_profile, state, since, "until", seq)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'wanted', ?7, ?8, ?9)"#,
            id,
            work,
            new.reason,
            new.rule,
            new.library,
            new.by,
            now,
            new.until,
            seq
        )
        .execute(&mut *tx)
        .await?;
        let made =
            sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM works WHERE rowid > ?1 ORDER BY rowid DESC"#, before)
                .fetch_all(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(WantMade { work, want: id, made })
    }

    /// Undoes a want and what was made for it ([`WantMade::made`]): the
    /// want, unless it's met or missed, and each work made for it that
    /// nothing else keeps (catalog.md#when-works-go): no copy, no other
    /// want, no child, nobody's data, in no collection or playlist. For a
    /// recording deleted as it was imported, whose work was new.
    pub async fn undo_want(&self, want: Uuid, made: &[Uuid]) -> Result<(), CatalogError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("DELETE FROM wants WHERE id = ?1 AND state IN ('wanted', 'recording')", want)
            .execute(&mut *tx)
            .await?;
        // An episode before its season, a season before its show.
        for work in made {
            sqlx::query!(
                "DELETE FROM works WHERE id = ?1
                   AND NOT EXISTS (SELECT 1 FROM copies WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM wants WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM works c WHERE (c.parent_id = ?1 OR c.root_id = ?1) AND c.id != ?1)
                   AND NOT EXISTS (SELECT 1 FROM work_states WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM progress WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM history WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM collection_works WHERE work_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM playlist_entries WHERE work_id = ?1)",
                work
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Changes a want's state (one of [`WANT_STATES`]), its note and when
    /// it stops being wanted. A met or missed want is ended now.
    pub async fn change_want(
        &self,
        want: Uuid,
        state: &str,
        note: Option<&str>,
        until: Option<i64>,
    ) -> Result<(), CatalogError> {
        if !WANT_STATES.contains(&state) {
            return Err(crate::invalid("state", "catalog.invalid.wantState"));
        }
        let now = self.context.now_ms();
        let ended = matches!(state, "met" | "missed").then_some(now);
        let mut tx = self.db.write().await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!(
            r#"UPDATE wants SET state = ?2, note = ?3, "until" = COALESCE(?4, "until"), ended = ?5, seq = ?6
               WHERE id = ?1"#,
            want,
            state,
            note,
            until,
            ended,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forgets a want: its rule no longer wants the work.
    pub async fn drop_want(&self, want: Uuid) -> Result<(), CatalogError> {
        // One met or missed stays, for the work's history.
        self.undo_want(want, &[]).await
    }

    /// A want's state, if it's still kept.
    pub async fn want_state(&self, want: Uuid) -> Result<Option<String>, CatalogError> {
        Ok(sqlx::query_scalar!("SELECT state FROM wants WHERE id = ?1", want).fetch_optional(self.db.read()).await?)
    }

    /// Met and missed wants ended before `before` (ms since 1970) go:
    /// they're kept 30 days for the calendar and the work's history. A
    /// running show's requests let go of what arrived for them, but the want
    /// itself is kept while one is there ([`Self::arrived_for`]).
    pub async fn forget_wants(&self, before: i64) -> Result<u64, CatalogError> {
        let mut tx = self.db.write().await?;
        // Only a request that follows a running show lets go of its met
        // wants. Any other keeps them till it goes itself
        // (`forget_requests`), so it reads the same, whichever of its
        // episodes a profile sees. Live TV calls this too, at its own hour,
        // so it can't count on those requests having gone first.
        sqlx::query!(
            "DELETE FROM want_requests
             WHERE EXISTS (SELECT 1 FROM wants d WHERE d.id = want_id AND d.state = 'met' AND d.ended < ?1)
               AND NOT EXISTS (SELECT 1 FROM want_requests wr JOIN requests r ON r.id = wr.request_id
                               JOIN works w ON w.id = r.work_id
                               WHERE wr.want_id = want_requests.want_id
                                 AND NOT (w.kind = 'show' AND r.episodes <> 'seasons'
                                          AND IFNULL(w.status, '') NOT IN ('ended', 'canceled')))",
            before
        )
        .execute(&mut *tx)
        .await?;
        // One a request still has stays: a failed one too, so the episode
        // isn't asked for again unbidden.
        let done = sqlx::query!(
            "DELETE FROM wants WHERE ended < ?1
               AND NOT EXISTS (SELECT 1 FROM want_requests WHERE want_id = wants.id)
               AND NOT (reason = 'request' AND state = 'met' AND EXISTS (
                        SELECT 1 FROM requests r JOIN works w ON w.root_id = r.work_id
                        WHERE w.id = wants.work_id AND r.library_id = wants.library_id AND r.made <= wants.ended))",
            before
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(done)
    }

    /// Whether `work` has a copy in `library`.
    pub async fn has_copy_in(&self, work: Uuid, library: Uuid) -> Result<bool, CatalogError> {
        let copies = sqlx::query_scalar!(
            r#"SELECT copies AS "copies!: i64" FROM library_works WHERE library_id = ?1 AND work_id = ?2"#,
            library,
            work
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(copies.is_some_and(|c| c > 0))
    }

    /// Of `works`, those `profile` has watched.
    pub async fn watched_of(&self, profile: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let ids = crate::ids_json(works);
        let rows = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM work_states
               WHERE profile_id = ?1 AND watched = 1 AND work_id IN (SELECT unhex(value) FROM json_each(?2))"#,
            profile,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// The location of `library` at `root` on `connection`, added last
    /// when it has none: where recordings into it are imported. And
    /// whether it was added now. None when the library is gone.
    pub async fn location_at(
        &self,
        library: Uuid,
        connection: Uuid,
        root: &str,
    ) -> Result<Option<(Uuid, bool)>, CatalogError> {
        let found = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM locations WHERE library_id = ?1 AND connection_id = ?2 AND root = ?3"#,
            library,
            connection,
            root
        )
        .fetch_optional(self.db.read())
        .await?;
        if let Some(found) = found {
            return Ok(Some((found, false)));
        }
        match self.add_location(library, NewLocation { connection, root: root.to_owned() }).await {
            Ok(added) => Ok(added.map(|l| (l.id, true))),
            // Another import added it meanwhile.
            Err(CatalogError::Invalid { why: "catalog.invalid.folderAlready", .. }) => Ok(sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM locations WHERE library_id = ?1 AND connection_id = ?2 AND root = ?3"#,
                library,
                connection,
                root
            )
            .fetch_optional(self.db.read())
            .await?
            .map(|found| (found, false))),
            Err(err) => Err(err),
        }
    }

    /// Whether `work` is still kept.
    pub async fn work_exists(&self, work: Uuid) -> Result<bool, CatalogError> {
        let found = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM works WHERE id = ?1"#, work)
            .fetch_optional(self.db.read())
            .await?;
        Ok(found.is_some())
    }

    /// Adds a finished recording, `file` in `location`, as a copy of
    /// `work`, its work kept whatever later scans of its name find. Every
    /// want of the work is met. Returns the copy. In the caller's
    /// transaction, so what the recording writes of itself goes with it,
    /// or neither does.
    pub async fn add_recorded_copy(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        location: Uuid,
        file: &FileFacts,
        work: Uuid,
    ) -> Result<Uuid, CatalogError> {
        let now = self.context.now_ms();
        let seq = next_seq(tx).await?;
        let file_id = self.context.new_id();
        sqlx::query!(
            "INSERT INTO files (id, location_id, path, size, modified, version, fingerprint, change_seq, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            file_id,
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
        let copy = self.context.new_id();
        let key = edition_key(None);
        sqlx::query!(
            "INSERT INTO copies (id, work_id, edition_key, origin, work_by_owner, added, seq)
             VALUES (?1, ?2, ?3, 'recorded', 1, ?4, ?5)",
            copy,
            work,
            key,
            now,
            seq
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 1, ?2)", copy, file_id)
            .execute(&mut **tx)
            .await?;
        meet(tx, work, now, seq).await?;
        availability(tx, work, now).await?;
        Ok(copy)
    }

    /// Removes a recorded copy and its files' rows (the files themselves
    /// are the caller's to delete). Returns the work it was a copy of, if
    /// there was one. In the caller's transaction, so what deletes its
    /// recording goes with it.
    pub async fn remove_recorded_copy(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        copy: Uuid,
    ) -> Result<Option<Uuid>, CatalogError> {
        let now = self.context.now_ms();
        let Some(work) = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM copies WHERE id = ?1 AND origin = 'recorded'"#,
            copy
        )
        .fetch_optional(&mut **tx)
        .await?
        else {
            return Ok(None);
        };
        let files: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT file_id AS "f!: Uuid" FROM copy_parts WHERE copy_id = ?1"#, copy)
                .fetch_all(&mut **tx)
                .await?;
        sqlx::query!("DELETE FROM copies WHERE id = ?1", copy).execute(&mut **tx).await?;
        for file in files {
            sqlx::query!(
                "DELETE FROM files WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM copy_parts WHERE file_id = ?1)",
                file
            )
            .execute(&mut **tx)
            .await?;
        }
        availability(tx, work, now).await?;
        Ok(Some(work))
    }
}

/// Meets every want of `work` still open (a failed one too): its copy
/// arrived, by any means (automation.md#wants).
pub(crate) async fn meet(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
    seq: i64,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "UPDATE wants SET state = 'met', note = NULL, progress = NULL, done_at = NULL, ended = ?2, seq = ?3
         WHERE work_id = ?1 AND state NOT IN ('met', 'missed')",
        work,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The work or show `guess` names, among the works here.
async fn find(conn: &mut sqlx::SqliteConnection, guess: &Guess) -> Result<Option<Found>, CatalogError> {
    let title = guess.title.trim();
    if title.is_empty() {
        return Ok(None);
    }
    let kind = if guess.episode.is_some() { "show" } else { "movie" };
    for (provider, value) in &guess.ids {
        let found = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = ?2 AND value = ?3"#,
            provider,
            kind,
            value
        )
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(work) = found {
            return Ok(Some(if kind == "show" { Found::Show(work) } else { Found::Work(work) }));
        }
    }
    // By title, or another it's known by; a year within one of the
    // guess's (a guide's year can be its country's release); identified
    // works first, then the closest year.
    let year = guess.year.map(i64::from);
    let top = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.kind = ?1
             AND (w.title = ?2 COLLATE NOCASE OR w.original_title = ?2 COLLATE NOCASE
                  OR EXISTS (SELECT 1 FROM work_aliases a WHERE a.work_id = w.id AND a.title = ?2 COLLATE NOCASE))
             AND (?3 IS NULL OR w.year IS NULL OR abs(w.year - ?3) <= 1)
           ORDER BY w.origin = 'unidentified', abs(COALESCE(w.year - ?3, 0)), w.id
           LIMIT 1"#,
        kind,
        title,
        year
    )
    .fetch_optional(&mut *conn)
    .await?;
    let Some(top) = top else { return Ok(None) };
    let Some(episode) = &guess.episode else { return Ok(Some(Found::Work(top))) };
    Ok(Some(match episode_in(conn, top, episode).await? {
        Some(work) => Found::Work(work),
        None => Found::Show(top),
    }))
}

/// The episode of `show` that `episode` names: by its season's and its
/// own number in the aired order, its air date, or its title.
async fn episode_in(
    conn: &mut sqlx::SqliteConnection,
    show: Uuid,
    episode: &EpisodeGuess,
) -> Result<Option<Uuid>, CatalogError> {
    if let (Some(season), Some(&number)) = (episode.season, episode.numbers.first()) {
        // A provider's numbers, else those a file's name gave.
        let found = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!: Uuid" FROM works e
               LEFT JOIN episode_numbers n ON n.work_id = e.id AND n."order" = 'aired'
               LEFT JOIN works s ON s.id = e.parent_id
               WHERE e.root_id = ?1 AND e.kind = 'episode'
                 AND ((n.season = ?2 AND n.number = ?3) OR (n.work_id IS NULL AND s."index" = ?2 AND e."index" = ?3))
               ORDER BY n.work_id IS NULL, e.id LIMIT 1"#,
            show,
            season,
            number
        )
        .fetch_optional(&mut *conn)
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    if let Some(date) = &episode.date {
        let found = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE root_id = ?1 AND kind = 'episode' AND date = ?2
               ORDER BY id LIMIT 1"#,
            show,
            date
        )
        .fetch_optional(&mut *conn)
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    if let Some(title) = episode.title.as_deref().filter(|t| !t.trim().is_empty()) {
        return Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE root_id = ?1 AND kind = 'episode' AND title = ?2 COLLATE NOCASE
               ORDER BY id LIMIT 1"#,
            show,
            title
        )
        .fetch_optional(&mut *conn)
        .await?);
    }
    Ok(None)
}
