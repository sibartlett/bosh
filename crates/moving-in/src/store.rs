//! The move's tables (`moving_in_*` in crates/db/migrations): its runs, what a run
//! read of Plex until it's brought, and who and where each Plex person and
//! library went, for moving in again.

use std::collections::{HashMap, HashSet};

use db::Db;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::types::{Becomes, Bring, PlanLimits, Progress};

/// A section's works whose dates moved and copies given markers.
#[derive(Default)]
pub(crate) struct Written {
    pub dates: HashSet<Uuid>,
    pub markers: HashSet<Uuid>,
}

/// A Plex library brought, as the move keeps the choice.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LibraryChoice {
    pub section: String,
    pub title: String,
    /// `movies`, `shows` or `music`.
    pub kind: String,
    /// The library it goes into; none for a new one.
    pub into: Option<Uuid>,
    /// A new library's name.
    pub name: String,
    /// Its folders: Plex's, and where this server sees each.
    pub folders: Vec<(String, String)>,
}

/// A Plex person, as the move keeps the choice. Never a PIN: only its hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PersonChoice {
    pub plex_user: String,
    /// Plex's uuid for them, to switch to them.
    pub uuid: String,
    pub name: String,
    /// The Plex account's own name, for an account of their own.
    pub username: Option<String>,
    pub owner: bool,
    pub protected: bool,
    pub becomes: Becomes,
    /// The profile they join, or an earlier move made.
    pub profile: Option<Uuid>,
    pub pin_hash: Option<String>,
    pub limits: PlanLimits,
}

/// What a run was started with.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Choices {
    pub libraries: Vec<LibraryChoice>,
    pub people: Vec<PersonChoice>,
    pub bring: Bring,
    /// The administrator's own profile's new PIN, hashed.
    pub admin_pin: Option<String>,
}

/// A run, as kept.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub id: Uuid,
    pub kind: String,
    pub state: String,
    pub step: String,
    pub server_id: String,
    pub server_name: String,
    pub address: String,
    pub account: Uuid,
    pub profile: Uuid,
    pub choices: Choices,
    pub backup: Option<String>,
    pub why: Option<String>,
    pub progress: Progress,
    pub has_report: bool,
    pub started: i64,
    pub ended: Option<i64>,
    /// How many runs were begun or picked up while the server ran, as the
    /// job reading this one began: not kept, set by the job
    /// ([`crate::MovingIn`]'s `picked_up`). None for a run read outside its
    /// job, which writes and tells nothing as the job does.
    pub picked_up: Option<u64>,
}

pub(crate) const RUNNING: &str = "running";
pub(crate) const STOPPED: &str = "stopped";

/// A Plex title, as read.
#[derive(Debug, Clone, Default)]
pub(crate) struct Title {
    pub rating_key: String,
    pub section: String,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub ids: Vec<String>,
    pub show_ids: Vec<String>,
    pub show_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub files: Vec<(String, i64)>,
    /// An episode's show and season, by Plex's rating keys.
    pub show_key: Option<String>,
    pub season_key: Option<String>,
}

/// A title found: Plex's rating keys for it (and its show's and season's,
/// for an episode), and the work and copy it is here. One merged into
/// another since is the work its copy went to.
#[derive(Debug, Clone)]
pub(crate) struct FoundTitle {
    pub rating_key: String,
    pub show_key: Option<String>,
    pub season_key: Option<String>,
    pub work: Uuid,
    /// Whether that's another than it was found as.
    pub merged: bool,
    pub copy: Option<Uuid>,
    /// Its season's and its show's works, unless it's gone from here.
    pub parent: Option<Uuid>,
    pub root: Option<Uuid>,
}

/// Something a move brought from a Plex server, as kept for moving in
/// again.
#[derive(Debug, Clone)]
pub(crate) struct BroughtThing {
    pub target: Option<Uuid>,
    pub value: Option<String>,
}

/// A person's state on a title, as read.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub rating_key: String,
    pub views: i64,
    pub last_viewed: Option<i64>,
    pub position: Option<i64>,
    pub rating: Option<i64>,
}

/// A title found, with the states still to bring to it.
#[derive(Debug, Clone)]
pub(crate) struct ToBring {
    pub rating_key: String,
    pub person: String,
    pub work: Uuid,
    pub copy: Option<Uuid>,
    pub views: i64,
    pub last_viewed: Option<i64>,
    pub position: Option<i64>,
    pub rating: Option<i64>,
}

/// A title not found, for the report.
#[derive(Debug, Clone)]
pub(crate) struct NotFound {
    pub section: String,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub show_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub had_files: bool,
    pub had_ids: bool,
}

/// A movie found by its file, or the show an episode's file was found in,
/// with the match Plex gives it.
#[derive(Debug, Clone)]
pub(crate) struct Matchable {
    /// Plex's rating key: the movie's or the show's.
    pub key: String,
    pub show: bool,
    pub title: String,
    pub year: Option<i64>,
    /// As `provider:value`; none for one Plex didn't match.
    pub ids: Vec<String>,
    /// The movie or show it is here.
    pub work: Uuid,
    /// A movie's files, and the copy the first of them found is.
    pub files: Vec<(String, i64)>,
    pub copy: Option<Uuid>,
}

/// A title read, as a play finds it.
#[derive(Debug, Clone)]
pub(crate) struct TitleFound {
    pub section: String,
    pub work: Option<Uuid>,
    pub copy: Option<Uuid>,
}

#[derive(Clone)]
pub(crate) struct Store {
    db: Db,
}

/// Ids as SQL takes a list of them, from JSON.
fn hex(ids: &[Uuid]) -> Vec<String> {
    ids.iter().map(|id| id.simple().to_string()).collect()
}

pub(crate) fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

impl Store {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    #[expect(clippy::too_many_arguments, reason = "a run's columns")]
    pub async fn add_run(
        &self,
        id: Uuid,
        kind: &str,
        server_id: &str,
        server_name: &str,
        address: &str,
        account: Uuid,
        profile: Uuid,
        choices: &Choices,
        first_step: &str,
        now: i64,
    ) -> Result<bool, db::DbError> {
        let choices = json(choices);
        let progress = json(&Progress::default());
        // One writer: the check and the insert are one step, so two starts
        // at once make one run.
        let mut tx = self.db.write().await?;
        let added = sqlx::query!(
            "INSERT INTO moving_in_runs (id, kind, state, step, server_id, server_name, address, account_id,
                 profile_id, choices, progress, started)
             SELECT ?1, ?2, 'running', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
             WHERE NOT EXISTS (SELECT 1 FROM moving_in_runs WHERE state = 'running')",
            id,
            kind,
            first_step,
            server_id,
            server_name,
            address,
            account,
            profile,
            choices,
            progress,
            now
        )
        .execute(&mut *tx)
        .await?;
        // What a stopped run read, never picked up, goes with the new one.
        if added.rows_affected() > 0 {
            sqlx::query!("DELETE FROM moving_in_states WHERE run_id <> ?1", id).execute(&mut *tx).await?;
            sqlx::query!("DELETE FROM moving_in_titles WHERE run_id <> ?1", id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(added.rows_affected() > 0)
    }

    /// Picks up a stopped run, while no other runs: whether it did. It goes
    /// on at `step`, with `progress` and `choices` (PINs typed again).
    pub async fn resume(
        &self,
        id: Uuid,
        step: &str,
        progress: &Progress,
        choices: &Choices,
    ) -> Result<bool, db::DbError> {
        let progress = json(progress);
        let choices = json(choices);
        let mut tx = self.db.write().await?;
        let set = sqlx::query!(
            "UPDATE moving_in_runs SET state = 'running', why = NULL, ended = NULL, step = ?2, progress = ?3,
                 choices = ?4
             WHERE id = ?1 AND state = 'stopped'
                 AND NOT EXISTS (SELECT 1 FROM moving_in_runs WHERE state = 'running')",
            id,
            step,
            progress,
            choices
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(set.rows_affected() > 0)
    }

    /// The latest run, if any.
    pub async fn latest(&self) -> Result<Option<Run>, db::DbError> {
        let id = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM moving_in_runs ORDER BY started DESC, rowid DESC LIMIT 1"#
        )
        .fetch_optional(self.db.read())
        .await?;
        match id {
            Some(id) => self.run(id).await,
            None => Ok(None),
        }
    }

    pub async fn run(&self, id: Uuid) -> Result<Option<Run>, db::DbError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, state, step, server_id, server_name, address,
                      account_id AS "account!: Uuid", profile_id AS "profile!: Uuid", choices, backup, why,
                      progress, report IS NOT NULL AS "has_report!: bool", started, ended
               FROM moving_in_runs WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        let Some(r) = row else { return Ok(None) };
        let Ok(choices) = serde_json::from_str(&r.choices) else {
            tracing::error!(run = %r.id, "a move's choices can't be read");
            return Ok(None);
        };
        Ok(Some(Run {
            id: r.id,
            kind: r.kind,
            state: r.state,
            step: r.step,
            server_id: r.server_id,
            server_name: r.server_name,
            address: r.address,
            account: r.account,
            profile: r.profile,
            choices,
            backup: r.backup,
            why: r.why,
            progress: serde_json::from_str(&r.progress).unwrap_or_default(),
            has_report: r.has_report,
            started: r.started,
            ended: r.ended,
            picked_up: None,
        }))
    }

    pub async fn save_progress(&self, id: Uuid, step: &str, progress: &Progress) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        Self::save_progress_in(&mut tx, id, step, progress).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn save_progress_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        id: Uuid,
        step: &str,
        progress: &Progress,
    ) -> Result<(), db::DbError> {
        let progress = json(progress);
        sqlx::query!("UPDATE moving_in_runs SET step = ?2, progress = ?3 WHERE id = ?1", id, step, progress)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    /// Keeps the backup a run made, with its progress, at once.
    pub async fn set_backup(&self, id: Uuid, backup: &str, progress: &Progress) -> Result<(), db::DbError> {
        let progress = json(progress);
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE moving_in_runs SET backup = ?2, progress = ?3 WHERE id = ?1", id, backup, progress)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Keeps `backup` as the run's if it has none yet: one a job made as the
    /// run was stopped and picked up, so the picked-up run uses it rather
    /// than make another.
    pub async fn keep_backup_if_none(&self, id: Uuid, backup: &str) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE moving_in_runs SET backup = ?2 WHERE id = ?1 AND backup IS NULL", id, backup)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Stops `id` if it's running: whether it was.
    pub async fn stop_running(&self, id: Uuid, why: &str, now: i64) -> Result<bool, db::DbError> {
        let mut tx = self.db.write().await?;
        let set = sqlx::query!(
            "UPDATE moving_in_runs SET state = 'stopped', why = ?2, ended = ?3 WHERE id = ?1 AND state = 'running'",
            id,
            why,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(set.rows_affected() > 0)
    }

    /// Ends a run with its report ([`Self::forget_finished`] then lets go of
    /// what it read). Whether it finished: not when it was stopped
    /// meanwhile.
    pub async fn finish(&self, id: Uuid, report: &serde_json::Value, now: i64) -> Result<bool, db::DbError> {
        let report = report.to_string();
        let mut tx = self.db.write().await?;
        let set = sqlx::query!(
            "UPDATE moving_in_runs SET state = 'finished', why = NULL, step = 'report', report = ?2, ended = ?3
             WHERE id = ?1 AND state = 'running'",
            id,
            report,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(set.rows_affected() > 0)
    }

    /// Lets go of what finished runs read: their titles and people's
    /// states. A stopped run keeps its, to be picked up.
    pub async fn forget_finished(&self) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "DELETE FROM moving_in_states WHERE run_id IN (SELECT id FROM moving_in_runs WHERE state = 'finished')"
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "DELETE FROM moving_in_titles WHERE run_id IN (SELECT id FROM moving_in_runs WHERE state = 'finished')"
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether a move from `server` finished before: the next is a
    /// catch-up.
    pub async fn finished_from(&self, server: &str) -> Result<bool, db::DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM moving_in_runs WHERE server_id = ?1 AND state = 'finished') AS "x!: bool""#,
            server
        )
        .fetch_one(self.db.read())
        .await?)
    }

    /// The run's report, unless it ended before `since`.
    pub async fn report(&self, id: Uuid, since: i64) -> Result<Option<serde_json::Value>, db::DbError> {
        let row = sqlx::query!("SELECT report, ended FROM moving_in_runs WHERE id = ?1", id)
            .fetch_optional(self.db.read())
            .await?;
        Ok(row
            .filter(|r| r.ended.is_some_and(|e| e >= since))
            .and_then(|r| r.report)
            .and_then(|r| serde_json::from_str(&r).ok()))
    }

    /// Clears reports of runs that ended before `before`: kept a week.
    pub async fn forget_reports(&self, before: i64) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE moving_in_runs SET report = NULL WHERE report IS NOT NULL AND ended < ?1", before)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    // What was read -----------------------------------------------------------

    pub async fn add_titles(&self, run: Uuid, titles: &[Title]) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        for t in titles {
            let (ids, show_ids, files) = (json(&t.ids), json(&t.show_ids), json(&t.files));
            sqlx::query!(
                "INSERT INTO moving_in_titles (run_id, rating_key, section, kind, title, year, ids, show_ids,
                     show_title, season, episode, files, show_key, season_key)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT (run_id, rating_key) DO UPDATE SET
                     section = excluded.section, kind = excluded.kind, title = excluded.title,
                     year = excluded.year, ids = excluded.ids, show_ids = excluded.show_ids,
                     show_title = excluded.show_title, season = excluded.season, episode = excluded.episode,
                     files = excluded.files, show_key = excluded.show_key, season_key = excluded.season_key",
                run,
                t.rating_key,
                t.section,
                t.kind,
                t.title,
                t.year,
                ids,
                show_ids,
                t.show_title,
                t.season,
                t.episode,
                files,
                t.show_key,
                t.season_key
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Keeps `person`'s states; one read again replaces the one before,
    /// unless it was brought.
    pub async fn add_states(&self, run: Uuid, person: &str, states: &[State]) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        for s in states {
            sqlx::query!(
                "INSERT INTO moving_in_states (run_id, rating_key, person, views, last_viewed, position, rating)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (run_id, rating_key, person) DO UPDATE SET
                     views = excluded.views, last_viewed = excluded.last_viewed,
                     position = excluded.position, rating = excluded.rating
                 WHERE brought = 0",
                run,
                s.rating_key,
                person,
                s.views,
                s.last_viewed,
                s.position,
                s.rating
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Titles still to find, a batch at a time.
    pub async fn pending(&self, run: Uuid, after: &str, limit: i64) -> Result<Vec<Title>, db::DbError> {
        let rows = sqlx::query!(
            "SELECT rating_key, section, kind, title, year, ids, show_ids, show_title, season, episode, files
             FROM moving_in_titles WHERE run_id = ?1 AND found = 'pending' AND rating_key > ?2
             ORDER BY rating_key LIMIT ?3",
            run,
            after,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Title {
                rating_key: r.rating_key,
                section: r.section,
                kind: r.kind,
                title: r.title,
                year: r.year,
                ids: serde_json::from_str(&r.ids).unwrap_or_default(),
                show_ids: serde_json::from_str(&r.show_ids).unwrap_or_default(),
                show_title: r.show_title,
                season: r.season,
                episode: r.episode,
                files: serde_json::from_str(&r.files).unwrap_or_default(),
                show_key: None,
                season_key: None,
            })
            .collect())
    }

    /// Dates and markers already committed, by Plex section.
    pub async fn written(&self, run: Uuid) -> Result<HashMap<String, Written>, db::DbError> {
        let rows = sqlx::query!(
            r#"SELECT section, CASE WHEN date_moved THEN work_id END AS "work?: Uuid",
                      CASE WHEN markers_written THEN copy_id END AS "copy?: Uuid"
               FROM moving_in_titles WHERE run_id = ?1 AND (date_moved OR markers_written)"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        let mut sections = HashMap::<String, Written>::new();
        for row in rows {
            let written = sections.entry(row.section).or_default();
            written.dates.extend(row.work);
            written.markers.extend(row.copy);
        }
        Ok(sections)
    }

    /// Record the titles that supplied earlier dates in the same transaction.
    pub async fn record_dates(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        run: Uuid,
        keys: &[&str],
    ) -> Result<(), db::DbError> {
        let keys = json(&keys);
        sqlx::query!(
            "UPDATE moving_in_titles SET date_moved = 1 WHERE run_id = ?1 AND rating_key IN (SELECT value FROM json_each(?2))",
            run, keys
        ).execute(&mut **tx).await?;
        Ok(())
    }

    pub async fn record_markers(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        run: Uuid,
        key: &str,
    ) -> Result<(), db::DbError> {
        sqlx::query!("UPDATE moving_in_titles SET markers_written = 1 WHERE run_id = ?1 AND rating_key = ?2", run, key)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    /// Every title the run found, with its work and copy.
    pub async fn found_titles(&self, run: Uuid) -> Result<Vec<FoundTitle>, db::DbError> {
        let rows = sqlx::query!(
            r#"SELECT t.rating_key, t.show_key, t.season_key, t.copy_id AS "copy: Uuid",
                      IFNULL(w.id, t.work_id) AS "work!: Uuid", w.id IS NOT t.work_id AS "merged!: bool", w.parent_id AS "parent?: Uuid", w.root_id AS "root?: Uuid"
               FROM moving_in_titles t
               LEFT JOIN works w ON w.id = IFNULL((SELECT id FROM works WHERE id = t.work_id),
                                                  (SELECT work_id FROM copies WHERE id = t.copy_id))
               WHERE t.run_id = ?1 AND t.found = 'found' AND t.work_id IS NOT NULL"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| FoundTitle {
                rating_key: r.rating_key,
                show_key: r.show_key,
                season_key: r.season_key,
                work: r.work,
                merged: r.merged,
                copy: r.copy,
                parent: r.parent,
                root: r.root,
            })
            .collect())
    }

    /// The movies and shows the run found by their files: a show once for
    /// each it's in here, by its episodes.
    pub async fn matchable(&self, run: Uuid) -> Result<Vec<Matchable>, db::DbError> {
        let movies = sqlx::query!(
            r#"SELECT t.rating_key, t.title, t.year, t.ids, t.files, c.id AS "copy!: Uuid", c.work_id AS "work!: Uuid"
               FROM moving_in_titles t JOIN copies c ON c.id = t.copy_id
               WHERE t.run_id = ?1 AND t.found = 'found' AND t.kind = 'movie' AND t.how = 'file'
               ORDER BY t.rating_key"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        // An older agent names a show in its episodes too: the fullest list.
        let shows = sqlx::query!(
            r#"SELECT t.show_key AS "key!", MAX(t.show_title) AS "title?: String",
                      MIN(t.show_ids) AS "ids!: String", w.root_id AS "work!: Uuid"
               FROM moving_in_titles t JOIN copies c ON c.id = t.copy_id JOIN works w ON w.id = c.work_id
               WHERE t.run_id = ?1 AND t.found = 'found' AND t.kind = 'episode' AND t.how = 'file'
                 AND t.show_key IS NOT NULL AND w.kind = 'episode'
               GROUP BY t.show_key, w.root_id ORDER BY t.show_key, w.root_id"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        let movies = movies.into_iter().map(|r| Matchable {
            key: r.rating_key,
            show: false,
            title: r.title,
            year: r.year,
            ids: serde_json::from_str(&r.ids).unwrap_or_default(),
            work: r.work,
            files: serde_json::from_str(&r.files).unwrap_or_default(),
            copy: Some(r.copy),
        });
        let shows = shows.into_iter().map(|r| Matchable {
            key: r.key,
            show: true,
            title: r.title.unwrap_or_default(),
            year: None,
            ids: serde_json::from_str(&r.ids).unwrap_or_default(),
            work: r.work,
            files: Vec::new(),
            copy: None,
        });
        Ok(movies.chain(shows).collect())
    }

    /// The movies and shows titles were found in by their ids alone.
    pub async fn works_by_ids(&self, run: Uuid) -> Result<HashSet<Uuid>, db::DbError> {
        let works = sqlx::query_scalar!(
            r#"SELECT DISTINCT w.root_id AS "work!: Uuid" FROM moving_in_titles t JOIN works w ON w.id = t.work_id
               WHERE t.run_id = ?1 AND t.found = 'found' AND t.how = 'ids'"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(works.into_iter().collect())
    }

    /// Titles found by their ids in `works`, movies and shows whose match
    /// changes, are looked for again.
    pub async fn look_again_by_ids_in(tx: &mut catalog::Tx, run: Uuid, works: &[Uuid]) -> Result<(), db::DbError> {
        let works = json(&hex(works));
        sqlx::query!(
            "UPDATE moving_in_titles SET found = 'pending', work_id = NULL, copy_id = NULL, how = NULL
             WHERE run_id = ?1 AND found = 'found' AND how = 'ids'
               AND work_id IN (SELECT id FROM works WHERE root_id IN (SELECT unhex(value) FROM json_each(?2)))",
            run,
            works
        )
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Titles found by a file whose copy went to another work, the one it
    /// was in staying: found as the work it's in now. One whose work was merged into
    /// another keeps it, as [`Self::to_bring`] and [`Self::found_titles`]
    /// tell those apart.
    pub async fn follow_copies(&self, run: Uuid) -> Result<(), db::DbError> {
        // Seldom any: looked for without holding the writer.
        let any = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM moving_in_titles t JOIN copies c ON c.id = t.copy_id
               WHERE t.run_id = ?1 AND t.found = 'found' AND t.how = 'file' AND c.work_id IS NOT t.work_id
                 AND EXISTS (SELECT 1 FROM works w WHERE w.id = t.work_id) LIMIT 1"#,
            run
        )
        .fetch_optional(self.db.read())
        .await?;
        if any.is_none() {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE moving_in_titles AS t SET work_id = c.work_id FROM copies c
             WHERE t.run_id = ?1 AND t.found = 'found' AND t.how = 'file' AND c.id = t.copy_id
               AND c.work_id IS NOT t.work_id
               AND EXISTS (SELECT 1 FROM works w WHERE w.id = t.work_id)",
            run
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn found(
        &self,
        run: Uuid,
        rating_key: &str,
        work: Uuid,
        copy: Option<Uuid>,
        how: &str,
    ) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "UPDATE moving_in_titles SET found = 'found', work_id = ?3, copy_id = ?4, how = ?5
             WHERE run_id = ?1 AND rating_key = ?2",
            run,
            rating_key,
            work,
            copy,
            how
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Titles read, by their rating keys: each one's Plex library, and the
    /// work and copy found for it, if one was.
    pub async fn titles(&self, run: Uuid, rating_keys: &[&str]) -> Result<HashMap<String, TitleFound>, db::DbError> {
        let keys = json(&rating_keys);
        let rows = sqlx::query!(
            r#"SELECT rating_key, section, work_id AS "work?: Uuid", copy_id AS "copy?: Uuid", found
               FROM moving_in_titles WHERE run_id = ?1 AND rating_key IN (SELECT value FROM json_each(?2))"#,
            run,
            keys
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let found = r.found == "found";
                let title =
                    TitleFound { section: r.section, work: r.work.filter(|_| found), copy: r.copy.filter(|_| found) };
                (r.rating_key, title)
            })
            .collect())
    }

    /// Titles still pending are not found: what they wait for won't come.
    pub async fn not_found_rest(&self, run: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE moving_in_titles SET found = 'not_found' WHERE run_id = ?1 AND found = 'pending'", run)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// How many titles were read, found, and are still pending.
    pub async fn title_counts(&self, run: Uuid) -> Result<(u64, u64, u64), db::DbError> {
        let r = sqlx::query!(
            r#"SELECT COUNT(*) AS "all!: i64",
                      COALESCE(SUM(found = 'found'), 0) AS "found!: i64",
                      COALESCE(SUM(found = 'pending'), 0) AS "pending!: i64"
               FROM moving_in_titles WHERE run_id = ?1"#,
            run
        )
        .fetch_one(self.db.read())
        .await?;
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        Ok((n(r.all), n(r.found), n(r.pending)))
    }

    /// Per Plex library: titles read and found.
    pub async fn section_counts(&self, run: Uuid) -> Result<Vec<(String, u64, u64)>, db::DbError> {
        let rows = sqlx::query!(
            r#"SELECT section, COUNT(*) AS "all!: i64", COALESCE(SUM(found = 'found'), 0) AS "found!: i64"
               FROM moving_in_titles WHERE run_id = ?1 GROUP BY section"#,
            run
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.section, u64::try_from(r.all).unwrap_or(0), u64::try_from(r.found).unwrap_or(0)))
            .collect())
    }

    pub async fn not_found(&self, run: Uuid, limit: i64) -> Result<Vec<NotFound>, db::DbError> {
        let rows = sqlx::query!(
            "SELECT section, kind, title, year, show_title, season, episode, files, ids, show_ids
             FROM moving_in_titles WHERE run_id = ?1 AND found = 'not_found'
             ORDER BY section, show_title, title, season, episode LIMIT ?2",
            run,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| NotFound {
                section: r.section,
                kind: r.kind,
                title: r.title,
                year: r.year,
                show_title: r.show_title,
                season: r.season,
                episode: r.episode,
                had_files: r.files != "[]",
                had_ids: r.ids != "[]" || r.show_ids != "[]",
            })
            .collect())
    }

    /// States on titles found that aren't brought yet, a batch at a time:
    /// each person's on titles merged into another since last, as what Plex
    /// has for that other itself comes first. `CROSS JOIN` has SQLite look
    /// each title's states up, not go through every state for each batch.
    /// None on `held`, movies and shows still to be matched to something
    /// else.
    pub async fn to_bring(&self, run: Uuid, held: &[Uuid], limit: i64) -> Result<Vec<ToBring>, db::DbError> {
        let held = json(&hex(held));
        let rows = sqlx::query!(
            r#"SELECT s.rating_key, s.person, t.work_id AS "work!: Uuid", t.copy_id AS "copy: Uuid",
                      s.views, s.last_viewed, s.position, s.rating
               FROM moving_in_titles t CROSS JOIN moving_in_states s
                 ON t.run_id = s.run_id AND t.rating_key = s.rating_key
               WHERE s.run_id = ?1 AND s.brought = 0 AND t.found = 'found' AND t.work_id IS NOT NULL
                 AND (?3 = '[]' OR NOT EXISTS (SELECT 1 FROM works w
                                               WHERE w.id = IFNULL((SELECT id FROM works WHERE id = t.work_id),
                                                                   (SELECT work_id FROM copies WHERE id = t.copy_id))
                                                 AND w.root_id IN (SELECT unhex(value) FROM json_each(?3))))
               ORDER BY s.person, NOT EXISTS (SELECT 1 FROM works w WHERE w.id = t.work_id) LIMIT ?2"#,
            run,
            limit,
            held
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ToBring {
                rating_key: r.rating_key,
                person: r.person,
                work: r.work,
                copy: r.copy,
                views: r.views,
                last_viewed: r.last_viewed,
                position: r.position,
                rating: r.rating,
            })
            .collect())
    }

    /// Marks a person's `items` brought and saves the run's `step` and
    /// `progress`, which count them, in the transaction that brings them.
    pub async fn set_states_brought_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        run: Uuid,
        items: &[(String, String)],
        step: &str,
        progress: &Progress,
    ) -> Result<(), db::DbError> {
        Self::save_progress_in(tx, run, step, progress).await?;
        for (rating_key, person) in items {
            sqlx::query!(
                "UPDATE moving_in_states SET brought = 1 WHERE run_id = ?1 AND rating_key = ?2 AND person = ?3",
                run,
                rating_key,
                person
            )
            .execute(&mut **tx)
            .await?;
        }
        Ok(())
    }

    /// Whether any of `person`'s states are still to bring, in a running
    /// run: what Home's quiet line says.
    pub async fn coming_for(&self, run: Uuid, person: &str) -> Result<bool, db::DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM moving_in_states WHERE run_id = ?1 AND person = ?2 AND brought = 0)
               AS "x!: bool""#,
            run,
            person
        )
        .fetch_one(self.db.read())
        .await?)
    }

    // Who and where, for moving in again --------------------------------------

    pub async fn person(&self, server: &str, plex_user: &str) -> Result<Option<(Uuid, Uuid)>, db::DbError> {
        let row = sqlx::query!(
            r#"SELECT account_id AS "account!: Uuid", profile_id AS "profile!: Uuid" FROM moving_in_people
               WHERE server_id = ?1 AND plex_user = ?2"#,
            server,
            plex_user
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| (r.account, r.profile)))
    }

    pub async fn set_person(
        &self,
        server: &str,
        plex_user: &str,
        account: Uuid,
        profile: Uuid,
    ) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO moving_in_people (server_id, plex_user, account_id, profile_id) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (server_id, plex_user) DO UPDATE SET
                 account_id = excluded.account_id, profile_id = excluded.profile_id",
            server,
            plex_user,
            account,
            profile
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    // What a move brought, for moving in again ------------------------------

    pub async fn brought_thing(
        &self,
        server: &str,
        kind: &str,
        plex_key: &str,
    ) -> Result<Option<BroughtThing>, db::DbError> {
        let row = sqlx::query!(
            r#"SELECT target AS "target: Uuid", value FROM moving_in_brought
               WHERE server_id = ?1 AND kind = ?2 AND plex_key = ?3"#,
            server,
            kind,
            plex_key
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| BroughtThing { target: r.target, value: r.value }))
    }

    /// All of `kind` brought from `server`, by what each is on Plex.
    pub async fn all_brought(&self, server: &str, kind: &str) -> Result<HashMap<String, BroughtThing>, db::DbError> {
        let rows = sqlx::query!(
            r#"SELECT plex_key, target AS "target: Uuid", value FROM moving_in_brought
               WHERE server_id = ?1 AND kind = ?2"#,
            server,
            kind
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.plex_key, BroughtThing { target: r.target, value: r.value })).collect())
    }

    pub async fn set_brought(
        &self,
        server: &str,
        kind: &str,
        plex_key: &str,
        target: Option<Uuid>,
        value: Option<&str>,
    ) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        Self::set_brought_in(&mut tx, server, kind, plex_key, target, value).await?;
        tx.commit().await?;
        Ok(())
    }

    /// [`Self::set_brought`] in the transaction that writes what it records.
    pub async fn set_brought_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        server: &str,
        kind: &str,
        plex_key: &str,
        target: Option<Uuid>,
        value: Option<&str>,
    ) -> Result<(), db::DbError> {
        sqlx::query!(
            "INSERT INTO moving_in_brought (server_id, kind, plex_key, target, value) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (server_id, kind, plex_key) DO UPDATE SET target = excluded.target, value = excluded.value",
            server,
            kind,
            plex_key,
            target,
            value
        )
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Forgets, as a move ends, what only that move needed (the works it
    /// labeled, to count them again after a halt; the matches it couldn't
    /// bring) and what was brought to works gone since (their edits
    /// and pictures): what stays is what moving in again needs. How
    /// many records went.
    pub async fn prune_brought(&self, server: &str) -> Result<u64, db::DbError> {
        let mut tx = self.db.write().await?;
        let pruned = sqlx::query!(
            "DELETE FROM moving_in_brought WHERE server_id = ?1
               AND (kind IN ('labels', 'match_tried')
                    OR (kind IN ('edit', 'picture') AND target IS NOT NULL
                        AND NOT EXISTS (SELECT 1 FROM works w WHERE w.id = moving_in_brought.target)))",
            server
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(pruned)
    }

    pub async fn library(&self, server: &str, section: &str) -> Result<Option<Uuid>, db::DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT library_id AS "library!: Uuid" FROM moving_in_libraries WHERE server_id = ?1 AND section = ?2"#,
            server,
            section
        )
        .fetch_optional(self.db.read())
        .await?)
    }

    pub async fn set_library(&self, server: &str, section: &str, library: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO moving_in_libraries (server_id, section, library_id) VALUES (?1, ?2, ?3)
             ON CONFLICT (server_id, section) DO UPDATE SET library_id = excluded.library_id",
            server,
            section,
            library
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
