//! The database ([overview.md](../../../specs/overview.md#data)): one SQLite
//! file in WAL mode, the only database.
//!
//! - **Reads** come from a pool of read-only connections, which never wait
//!   on the writer: WAL lets them run while it writes.
//! - **Writes** go through one connection, so they never contend for
//!   SQLite's write lock. A part's write operations take a transaction from
//!   [`Db::write`] rather than opening their own, so one short transaction
//!   can call several parts' interfaces, and commit all or none. Nothing
//!   waits on the network, a disk read or the transcoder inside one: whoever
//!   holds the writer holds up every other write.
//! - **Each part owns its tables** and the queries on them; this crate owns
//!   only the file, its connections and the migrations.
//!
//! Opening doesn't migrate: the program first copies a database that
//! migrations would change ([`Db::copy_to`], the before-upgrade backup),
//! then calls [`Db::migrate`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{ConnectOptions, Connection, Sqlite, Transaction};

#[cfg(any(test, feature = "test-util"))]
mod test_util;
#[cfg(any(test, feature = "test-util"))]
pub use test_util::migrated;

/// The schema, brought up to date by [`Db::migrate`].
static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// How long a write waits for the writer before it fails.
const WRITER_WAIT: Duration = Duration::from_secs(60);
/// How long a read waits for a free connection before it fails.
const READER_WAIT: Duration = Duration::from_secs(30);
/// Page caches, in KiB (negative, as SQLite takes them): the writer's
/// larger, the readers' small, as there can be 16 of them (about 160 MB in
/// all at most, within what a 1 GB Raspberry Pi can spare).
const WRITER_CACHE: &str = "-32768";
const READER_CACHE: &str = "-8192";
/// How long SQLite itself waits on a lock held by another process (the
/// command line's commands, beside a running server).
const BUSY_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("can't open the database {0}: {1}")]
    Open(PathBuf, #[source] sqlx::Error),
    #[error("the database's schema can't be brought up to date: {0}")]
    Migrate(#[source] MigrateError),
    #[error(
        "the database was changed by a newer version of Bosh (its step {0} is unknown to this one): \
         use that version, or restore the backup made before it upgraded"
    )]
    Newer(i64),
    #[error(
        "the database is from a build before this one's first schema (its step {0} came before it), which isn't \
         brought up to date: start again from an empty data folder"
    )]
    BeforeBaseline(i64),
    #[error("can't copy the database to {0}: {1}")]
    Copy(PathBuf, #[source] sqlx::Error),
    #[error("the copy of the database at {0} is damaged: {1}")]
    CopyDamaged(PathBuf, String),
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
}

/// The migrations this version knows, by version: a database (or a
/// backup) that has applied one not among them was made by a newer
/// version.
pub fn known_migrations() -> Vec<i64> {
    MIGRATOR.iter().filter(|m| m.migration_type.is_up_migration()).map(|m| m.version).collect()
}

/// The database, cheap to clone.
#[derive(Clone, Debug)]
pub struct Db {
    read: SqlitePool,
    write: SqlitePool,
    migrator: &'static Migrator,
    #[cfg(any(test, feature = "test-util"))]
    waiting: test_util::Waiting,
}

/// What [`Db::migrate`] would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    /// A database made just now, or never migrated: nothing in it to keep.
    New,
    /// Up to date.
    Current,
    /// Made by an older version: migrating will change it.
    Older,
}

impl Db {
    /// Open the database at `path`, made if it's missing, with as many
    /// readers as the computer has processors (4 to 16).
    pub async fn open(path: &Path) -> Result<Self, DbError> {
        let readers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 16);
        Self::open_with(path, u32::try_from(readers).unwrap_or(4), &MIGRATOR).await
    }

    async fn open_with(path: &Path, readers: u32, migrator: &'static Migrator) -> Result<Self, DbError> {
        let fail = |err| DbError::Open(path.to_owned(), err);
        let base = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            // In WAL mode, NORMAL loses no commit to a crash of the server,
            // only to a power cut since the last checkpoint.
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(BUSY_WAIT)
            .foreign_keys(true)
            .pragma("temp_store", "memory")
            // So a REPLACE fires the delete triggers of the row it replaces,
            // which keep search's indexes (the catalog's migration).
            .pragma("recursive_triggers", "ON")
            // Statements are logged by the parts that make them, if at all.
            .disable_statement_logging();
        // The writer first: it makes the file and its WAL, which read-only
        // connections can't.
        let write = SqlitePoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .acquire_timeout(WRITER_WAIT)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(base.clone().pragma("cache_size", WRITER_CACHE))
            .await
            .map_err(fail)?;
        let read = SqlitePoolOptions::new()
            .max_connections(readers)
            .acquire_timeout(READER_WAIT)
            .connect_with(base.read_only(true).pragma("cache_size", READER_CACHE))
            .await
            .map_err(fail)?;
        Ok(Self {
            read,
            write,
            migrator,
            #[cfg(any(test, feature = "test-util"))]
            waiting: test_util::Waiting::default(),
        })
    }

    /// The readers, for queries.
    pub fn read(&self) -> &SqlitePool {
        &self.read
    }

    /// A transaction on the writer, waiting for it if another holds it.
    /// Dropped without [`Transaction::commit`], it rolls back.
    ///
    /// It takes SQLite's write lock at once (`BEGIN IMMEDIATE`): a deferred
    /// one that read first would fail, not wait, if a command beside the
    /// server wrote before its own first write.
    pub async fn write(&self) -> Result<Transaction<'static, Sqlite>, DbError> {
        #[cfg(any(test, feature = "test-util"))]
        let _waiting = self.waiting.one_more();
        Ok(self.write.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Whether migrating would change the database.
    pub async fn schema(&self) -> Result<Schema, DbError> {
        let applied = self.applied().await?;
        // Steps from before the first, the baseline the schema starts from
        // (practices.md#the-database): no migration brings those up to date.
        let first = self.migrator.iter().map(|m| m.version).min();
        if let Some(before) = applied.iter().find(|version| first.is_some_and(|first| **version < first)) {
            return Err(DbError::BeforeBaseline(*before));
        }
        if let Some(newer) = applied.iter().find(|version| self.migrator.iter().all(|m| m.version != **version)) {
            return Err(DbError::Newer(*newer));
        }
        let pending = self.migrator.iter().any(|m| m.migration_type.is_up_migration() && !applied.contains(&m.version));
        Ok(match (applied.is_empty(), pending) {
            (true, _) => Schema::New,
            (false, false) => Schema::Current,
            (false, true) => Schema::Older,
        })
    }

    /// The migrations applied so far.
    async fn applied(&self) -> Result<Vec<i64>, DbError> {
        let migrated: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
        )
        .fetch_one(&self.write)
        .await?;
        if !migrated {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&self.write)
            .await?)
    }

    /// Bring the schema up to date. Refuses a database a newer version
    /// changed, rather than running on a schema it doesn't know.
    pub async fn migrate(&self) -> Result<(), DbError> {
        self.schema().await?;
        self.migrator.run(&self.write).await.map_err(DbError::Migrate)
    }

    /// Copy the database to `to` (a new file) while it's in use, then check
    /// the copy, so a copy that's kept is one that can be restored.
    pub async fn copy_to(&self, to: &Path) -> Result<(), DbError> {
        let fail = |err| DbError::Copy(to.to_owned(), err);
        let Some(target) = to.to_str() else {
            return Err(fail(sqlx::Error::Configuration("the path isn't valid Unicode".into())));
        };
        sqlx::query("VACUUM INTO ?").bind(target).execute(&self.write).await.map_err(fail)?;
        let mut copy = SqliteConnectOptions::new().filename(to).read_only(true).connect().await.map_err(fail)?;
        let check = sqlx::query_scalar::<_, String>("PRAGMA integrity_check").fetch_all(&mut copy).await;
        // Closed before returning, not dropped: a dropped connection closes
        // later on its own thread, and Windows can't rename a file still open.
        copy.close().await.map_err(fail)?;
        let check = check.map_err(fail)?;
        if check != ["ok"] {
            return Err(DbError::CopyDamaged(to.to_owned(), check.join("; ")));
        }
        Ok(())
    }

    /// Copy the database to `to` (a new file) while it's in use, without
    /// checking the copy: for a backup, which adds to the copy and checks
    /// it whole once it's done.
    pub async fn snapshot_to(&self, to: &Path) -> Result<(), DbError> {
        let fail = |err| DbError::Copy(to.to_owned(), err);
        let Some(target) = to.to_str() else {
            return Err(fail(sqlx::Error::Configuration("the path isn't valid Unicode".into())));
        };
        // From a reader: `VACUUM INTO` reads one snapshot, and holds up no
        // write meanwhile.
        sqlx::query("VACUUM INTO ?").bind(target).execute(&self.read).await.map_err(fail)?;
        Ok(())
    }

    /// Gathers the query planner's statistics (`sqlite_stat1`) for the
    /// tables that need them: those never measured, and those whose rows
    /// grew or shrank tenfold since (SQLite's `PRAGMA optimize`). Without
    /// them SQLite guesses each index's worth, and on a large library
    /// guesses some queries' order badly enough to cost hundreds of
    /// milliseconds. Each index is read only so far ([`ANALYSIS_LIMIT`]
    /// rows), so a large database takes milliseconds, not minutes.
    ///
    /// It holds the writer while it runs, so it's for a background job,
    /// never a request. Says which tables' statistics changed, by name.
    pub async fn gather_statistics(&self) -> Result<Vec<String>, DbError> {
        let mut conn = self.write.acquire().await?;
        sqlx::query(ANALYSIS_LIMIT).execute(&mut *conn).await?;
        // One transaction: the figures and the change that has readers load
        // them commit together, or neither does.
        let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
        let before = statistics(&mut tx).await?;
        // 0x10000: every table, not only those this connection has queried;
        // 0x2: analyze those that need it.
        sqlx::query("PRAGMA optimize = 0x10002").execute(&mut *tx).await?;
        let after = statistics(&mut tx).await?;
        // Rows written, changed or removed (a table emptied has none).
        let mut changed: Vec<String> = after
            .iter()
            .filter(|row| !before.contains(row))
            .chain(before.iter().filter(|row| !after.contains(row)))
            .map(|(table, _, _)| table.clone())
            .collect();
        changed.sort();
        changed.dedup();
        if !changed.is_empty() {
            // Other connections read `sqlite_stat1` only as they load the
            // schema, which a new ANALYZE doesn't change: a change to it
            // (a view made and dropped) has the readers load it again, and
            // with it the new figures, at their next query.
            sqlx::query("CREATE VIEW statistics_gathered AS SELECT 1").execute(&mut *tx).await?;
            sqlx::query("DROP VIEW statistics_gathered").execute(&mut *tx).await?;
        }
        tx.commit().await?;
        // The writer's later ANALYZEs, if any, read every row again.
        sqlx::query("PRAGMA analysis_limit = 0").execute(&mut *conn).await?;
        Ok(changed)
    }

    /// Whether the database answers a read: for the server's readiness.
    pub async fn ping(&self) -> Result<(), DbError> {
        sqlx::query("SELECT 1").execute(&self.read).await?;
        Ok(())
    }

    /// Close every connection, letting SQLite fold the WAL back into the
    /// file. Writes already begun finish first.
    pub async fn close(&self) {
        self.write.close().await;
        self.read.close().await;
    }
}

/// The rows of each index [`Db::gather_statistics`] reads, at most, as
/// SQLite suggests: a run stays milliseconds on any library. Figures for an
/// index whose first column has few values (a library, a kind) come out
/// smaller than they are; on the benchmark's library
/// (`crates/api/tests/it/bench.rs`) the pages are as quick or quicker with
/// them than with a full `ANALYZE`.
const ANALYSIS_LIMIT: &str = "PRAGMA analysis_limit = 1000";

/// What `sqlite_stat1` holds, by table, index and figures, in order; none
/// before the first `ANALYZE`.
async fn statistics(conn: &mut sqlx::SqliteConnection) -> Result<Vec<(String, String, String)>, DbError> {
    let made: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_stat1')",
    )
    .fetch_one(&mut *conn)
    .await?;
    if !made {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as("SELECT tbl, coalesce(idx, ''), coalesce(stat, '') FROM sqlite_stat1 ORDER BY tbl, idx")
        .fetch_all(&mut *conn)
        .await?)
}

#[cfg(test)]
mod tests {
    use sqlx::Row;

    use super::*;

    /// The crate's own migrations.
    async fn open(dir: &tempfile::TempDir) -> Db {
        Db::open_with(&dir.path().join("bosh.db"), 2, &MIGRATOR).await.unwrap()
    }

    /// Migrations from `steps` (name, SQL), as a release would carry them.
    async fn migrator(dir: &Path, steps: &[(&str, &str)]) -> &'static Migrator {
        std::fs::create_dir_all(dir).unwrap();
        for (name, sql) in steps {
            std::fs::write(dir.join(name), sql).unwrap();
        }
        Box::leak(Box::new(Migrator::new(dir).await.unwrap()))
    }

    #[tokio::test]
    async fn new_then_current_then_older_after_an_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let first = [("1_catalog_works.sql", "CREATE TABLE works (id BLOB PRIMARY KEY);")];
        let v1 = migrator(&dir.path().join("v1"), &first).await;
        let db = Db::open_with(&path, 2, v1).await.unwrap();
        assert_eq!(db.schema().await.unwrap(), Schema::New);
        db.migrate().await.unwrap();
        assert_eq!(db.schema().await.unwrap(), Schema::Current);
        db.close().await;

        let second = [first[0], ("2_catalog_titles.sql", "ALTER TABLE works ADD COLUMN title TEXT;")];
        let v2 = migrator(&dir.path().join("v2"), &second).await;
        let db = Db::open_with(&path, 2, v2).await.unwrap();
        assert_eq!(db.schema().await.unwrap(), Schema::Older);
        db.migrate().await.unwrap();
        sqlx::query("SELECT title FROM works").fetch_all(db.read()).await.unwrap();
        db.close().await;

        // Back to the first version: refused, not run on a schema it doesn't know.
        let db = Db::open_with(&path, 2, v1).await.unwrap();
        assert!(matches!(db.schema().await, Err(DbError::Newer(2))));
        db.close().await;

        // A schema rebased on a later baseline: the database's steps come
        // before it, and it says so rather than calling them newer.
        let rebased = [("3_baseline.sql", "CREATE TABLE works (id BLOB PRIMARY KEY, title TEXT);")];
        let v3 = migrator(&dir.path().join("v3"), &rebased).await;
        let db = Db::open_with(&path, 2, v3).await.unwrap();
        assert!(matches!(db.schema().await, Err(DbError::BeforeBaseline(1))));
        db.close().await;
    }

    /// The crate's migrations before `version`, as a release before it
    /// carried them.
    async fn before(dir: &Path, version: i64) -> &'static Migrator {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let mut steps: Vec<(String, String)> = std::fs::read_dir(&source)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.split_once('_').and_then(|(v, _)| v.parse::<i64>().ok()).is_some_and(|v| v < version))
            .map(|name| {
                let sql = std::fs::read_to_string(source.join(&name)).unwrap();
                (name, sql)
            })
            .collect();
        steps.sort();
        let steps: Vec<(&str, &str)> = steps.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
        migrator(dir, &steps).await
    }

    /// A server from before pictures waited to be cleared away
    /// (catalog.md#artwork) keeps every picture it names, and none is noted
    /// as waiting: each wait starts at its first look.
    #[tokio::test]
    async fn pictures_wait_from_the_first_look_after_an_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_641_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (X'01', 'movie', X'01', 'en', 'W', 'w', 'provider', 0);
             INSERT INTO artwork (id, work_id, kind, source, blob, chosen)
                 VALUES (X'02', X'01', 'poster', 'provider', 'blob:shown', 1);
             INSERT INTO composed_covers (key, posters, blob, seen) VALUES ('k', '[\"shown\"]', 'blob:made', 5);
             INSERT INTO candidate_posters (provider, file, blob) VALUES ('tmdb', 'a.jpg', 'candidate');",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        assert_eq!(db.schema().await.unwrap(), Schema::Older);
        db.migrate().await.unwrap();
        let kept: Vec<String> = sqlx::query_scalar(
            "SELECT blob FROM artwork UNION ALL SELECT posters FROM composed_covers
             UNION ALL SELECT blob FROM composed_covers UNION ALL SELECT blob FROM candidate_posters",
        )
        .fetch_all(db.read())
        .await
        .unwrap();
        assert_eq!(kept, ["blob:shown", "[\"shown\"]", "blob:made", "candidate"]);
        // Every cover made until then was a collection's or a box set's.
        let shape: String = sqlx::query_scalar("SELECT shape FROM composed_covers").fetch_one(db.read()).await.unwrap();
        assert_eq!(shape, "poster");
        let waiting: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM pictures_waiting").fetch_one(db.read()).await.unwrap();
        assert_eq!(waiting, 0);
        db.close().await;
    }

    /// Top Unwatched goes on Home once for a server from before RQ10, after
    /// its library's Recently Added (catalog.md#built-in-collections); the
    /// job's runs follow its new name; TMDB's lists are kept.
    #[tokio::test]
    async fn a_server_from_before_gets_top_unwatched_on_home_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_609_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        let id = |n: u8| {
            let mut id = vec![0u8; 16];
            id[15] = n;
            id
        };
        for (n, kind) in [(1u8, "movies"), (2, "shows"), (3, "movies"), (4, "music")] {
            sqlx::query(
                "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
                 VALUES (?1, 'L', ?2, ?3, 'en', 'US', 0, 0)",
            )
            .bind(id(n))
            .bind(kind)
            .bind(i64::from(n))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        // (collection, library, built-in, place on Home)
        let collections: [(u8, u8, Option<&str>, Option<i64>); 8] = [
            (10, 1, Some("recently_added"), Some(1)),
            (11, 1, Some("top_unwatched"), None),
            (20, 2, Some("recently_added"), Some(2)),
            (21, 2, Some("top_unwatched"), None),
            (30, 3, Some("recently_added"), None),
            (31, 3, Some("top_unwatched"), None),
            (40, 4, Some("top_unwatched"), None),
            (50, 1, None, Some(3)),
        ];
        for (n, library, builtin, home) in collections {
            sqlx::query(
                "INSERT INTO collections (id, library_id, builtin, title, sort_title, kind, home_position, created, seq)
                 VALUES (?1, ?2, ?3, 'C', 'c', 'smart', ?4, 0, 0)",
            )
            .bind(id(n))
            .bind(id(library))
            .bind(builtin)
            .bind(home)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO schedule_runs (name, last_run) VALUES ('discover.lists', 5)")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO discover_lists (list, name) VALUES ('trending', NULL), ('genre_1', 'Drama')")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO discover_entries (list, position, kind, tmdb) VALUES ('trending', 0, 'movie', '7')")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE discover_state SET fetched = 9, asked = 9").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        db.migrate().await.unwrap();
        let home: Vec<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT id, home_position FROM collections WHERE home_position IS NOT NULL ORDER BY home_position",
        )
        .fetch_all(db.read())
        .await
        .unwrap();
        let order: Vec<(u8, i64)> = home.into_iter().map(|(id, at)| (id[15], at)).collect();
        // Each after its library's Recently Added, or last with that off
        // Home; never a music library's.
        assert_eq!(order, [(10, 1), (11, 2), (20, 3), (21, 4), (50, 5), (31, 6)]);
        let renamed: String = sqlx::query_scalar("SELECT name FROM schedule_runs").fetch_one(db.read()).await.unwrap();
        assert_eq!(renamed, "tmdb.lists");
        let kept: Vec<(String, String)> =
            sqlx::query_as("SELECT list, tmdb FROM tmdb_list_entries").fetch_all(db.read()).await.unwrap();
        assert_eq!(kept, [("trending".to_owned(), "7".to_owned())]);
        let when: (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT fetched, asked FROM tmdb_lists").fetch_one(db.read()).await.unwrap();
        assert_eq!(when, (Some(9), Some(9)));
        db.close().await;
    }

    /// A server (or a backup) from before WQ4: its download devices become
    /// the account's devices, and the names given its browsers under
    /// Account move into them (playback.md#an-accounts-devices).
    #[tokio::test]
    async fn a_server_from_before_keeps_one_name_per_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_613_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        let id = |n: u8| {
            let mut id = vec![0u8; 16];
            id[15] = n;
            id
        };
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
            .bind(id(1))
            .execute(&mut *tx)
            .await
            .unwrap();
        // (device, own name, chosen, an app's)
        let devices: [(u8, &str, Option<&str>, Option<&str>); 3] = [
            (10, "Mac · Chrome", Some("Kitchen"), None),
            (11, "iPhone · Bosh app", None, None),
            (12, "iPad", None, Some("Swiftfin")),
        ];
        for (device, name, chosen, app) in devices {
            sqlx::query(
                "INSERT INTO download_devices (account_id, id, name, keeps, seen, chosen, app) VALUES (?1, ?2, ?3, 1, 5, ?4, ?5)",
            )
            .bind(id(1))
            .bind(id(device))
            .bind(name)
            .bind(chosen)
            .bind(app)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        let long = "A name longer than forty characters, well past it";
        for (device, name) in [(10u8, "Studio"), (11, "Sam's phone"), (12, "Not an app's"), (13, long)] {
            sqlx::query("INSERT INTO browser_names (account_id, id, name, named) VALUES (?1, ?2, ?3, 7)")
                .bind(id(1))
                .bind(id(device))
                .bind(name)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        db.migrate().await.unwrap();
        type Row = (Vec<u8>, String, Option<String>, i64, bool);
        let rows: Vec<Row> = sqlx::query_as("SELECT id, name, chosen, seen, keeps FROM account_devices ORDER BY id")
            .fetch_all(db.read())
            .await
            .unwrap();
        let rows: Vec<_> =
            rows.into_iter().map(|(id, name, chosen, seen, keeps)| (id[15], name, chosen, seen, keeps)).collect();
        let row = |n, name: &str, chosen: Option<&str>, seen, keeps| {
            (n, name.to_owned(), chosen.map(str::to_owned), seen, keeps)
        };
        assert_eq!(
            rows,
            [
                // Named in both: the name it had kept.
                row(10, "Mac · Chrome", Some("Kitchen"), 5, true),
                row(11, "iPhone · Bosh app", Some("Sam's phone"), 5, true),
                // An app's is never a browser's.
                row(12, "iPad", None, 5, true),
                // Known only by its name: none of its own until it connects.
                row(13, "", Some("A name longer than forty characters, wel"), 7, false),
            ]
        );
        let gone: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name = 'browser_names'")
            .fetch_one(db.read())
            .await
            .unwrap();
        assert_eq!(gone, 0);
        db.close().await;
    }

    /// Names already here are searched by the new spelling, and files
    /// missing or there stay as they were
    /// (20270640000000_catalog_drives_and_spellings.sql).
    #[tokio::test]
    async fn names_already_here_are_spelled_as_search_spells_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_640_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        let id = |n: u8| {
            let mut id = vec![0u8; 16];
            id[15] = n;
            id
        };
        for (sql, ids) in [
            (
                "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
                 VALUES (?, 'Films', 'movies', 0, 'fr', 'FR', 0, 1)",
                &[1][..],
            ),
            (
                "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?, ?, ?, '/f', 0)",
                &[2, 1, 3],
            ),
        ] {
            let query = ids.iter().fold(sqlx::query(sql), |query, n| query.bind(id(*n)));
            query.execute(&mut *tx).await.unwrap();
        }
        // The first there, the second missing: hidden, and to be removed.
        for (n, title, missing) in [(10u8, "Un c\u{153}ur en hiver", None), (11, "Die Stra\u{df}e", Some(5))] {
            sqlx::query(
                "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (?1, 'movie', ?1, 'fr', ?2, ?2, 'provider', 1)",
            )
            .bind(id(n))
            .bind(title)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query("INSERT INTO files (id, location_id, path, size, change_seq, added, missing_since) VALUES (?1, ?2, ?3, 1, 1, 0, ?4)")
                .bind(id(n + 10))
                .bind(id(2))
                .bind(title)
                .bind(missing)
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'scanned', 0, 1)")
                .bind(id(n + 20))
                .bind(id(n))
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 0, ?2)")
                .bind(id(n + 20))
                .bind(id(n + 10))
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        for (n, name, folded) in
            [(40u8, "Mads J\u{f8}rgensen", " mads j\u{f8}rgensen "), (41, "Zoe Saldana", " zoe saldana ")]
        {
            sqlx::query(
                "INSERT INTO people (id, name, sort_name, folded, language, seq) VALUES (?1, ?2, ?2, ?3, 'fr', 1)",
            )
            .bind(id(n))
            .bind(name)
            .bind(folded)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        db.migrate().await.unwrap();
        for (query, found) in [("coeur", 10), ("strasse", 11)] {
            let works: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT DISTINCT n.id FROM search_words f JOIN search_names n ON n.rowid = f.rowid WHERE search_words MATCH ?",
            )
            .bind(query)
            .fetch_all(db.read())
            .await
            .unwrap();
            assert_eq!(works, [id(found)], "{query}");
        }
        let chars: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT n.id) FROM search_chars f JOIN search_names n ON n.rowid = f.rowid WHERE search_chars MATCH 'coeur'")
            .fetch_one(db.read())
            .await
            .unwrap();
        assert_eq!(chars, 1);
        let folded: Vec<String> =
            sqlx::query_scalar("SELECT folded FROM people ORDER BY id").fetch_all(db.read()).await.unwrap();
        assert_eq!(folded, [" mads jorgensen ", " zoe saldana "]);
        let files: Vec<(Option<i64>, Option<Vec<u8>>)> =
            sqlx::query_as("SELECT missing_since, drive_id FROM files ORDER BY id").fetch_all(db.read()).await.unwrap();
        assert_eq!(files, [(None, None), (Some(5), None)]);
        let hidden: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT copy_id FROM hidden_copies").fetch_all(db.read()).await.unwrap();
        assert_eq!(hidden, [id(31)]);
        // The triggers are the new ones: a name changed leaves nothing behind.
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE works SET title = 'L\u{e6}ra', sort_title = 'L\u{e6}ra' WHERE id = ?")
            .bind(id(10))
            .execute(&mut *tx)
            .await
            .unwrap();
        for index in ["search_words", "search_chars"] {
            let check = format!("INSERT INTO {index} ({index}, rank) VALUES ('integrity-check', 1)");
            sqlx::query(sqlx::AssertSqlSafe(check)).execute(&mut *tx).await.unwrap();
        }
        let found: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT words FROM search_words WHERE search_words MATCH 'coeur OR laera'")
                .fetch_all(&mut *tx)
                .await
                .unwrap();
        assert_eq!(found, ["Laera"]);
        tx.commit().await.unwrap();
        let broken: Vec<(String,)> =
            sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check").fetch_all(db.read()).await.unwrap();
        assert!(broken.is_empty(), "{broken:?}");
        db.close().await;
    }

    /// A server (or a backup) from before DV1 keeps its devices and the
    /// names given them, which the next naming comes after.
    #[tokio::test]
    async fn a_server_from_before_keeps_its_devices_names_older_than_any_since() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_642_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        for sql in [
            "INSERT INTO accounts (id, name, created) VALUES (X'01', 'sam', 0)",
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, chosen, remove_watched)
             VALUES (X'01', X'0A', 'Mac · Chrome', 1, 5, 'Studio', 1)",
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, app, app_device_id)
             VALUES (X'01', X'0B', 'Swiftfin · iPad', 0, 6, 'Swiftfin', 'ipad-1')",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        db.migrate().await.unwrap();
        type Row = (Vec<u8>, String, bool, i64, Option<String>, bool, Option<String>, Option<String>, i64);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT id, name, keeps, seen, chosen, remove_watched, app, app_device_id, version
             FROM account_devices ORDER BY id",
        )
        .fetch_all(db.read())
        .await
        .unwrap();
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(
            rows,
            [
                (vec![0x0A], "Mac · Chrome".into(), true, 5, some("Studio"), true, None, None, 0),
                (vec![0x0B], "Swiftfin · iPad".into(), false, 6, None, false, some("Swiftfin"), some("ipad-1"), 0),
            ]
        );
        let version: i64 =
            sqlx::query_scalar("SELECT version FROM account_device_names").fetch_one(db.read()).await.unwrap();
        assert_eq!(version, 0, "the next naming is 1");
        db.close().await;
    }

    /// A server from before where HTTPS pages came from was kept
    /// (accounts.md#password-sign-in) starts with none, its list as it was.
    #[tokio::test]
    async fn a_server_from_before_keeps_its_trusted_proxies_and_knows_no_https_pages() {
        let dir = tempfile::tempdir().unwrap();
        let older = before(&dir.path().join("older"), 20_270_645_000_000).await;
        let db = Db::open_with(&dir.path().join("bosh.db"), 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO proxies_trusted (network, added) VALUES ('127.0.0.1', 1)")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        assert_eq!(db.schema().await.unwrap(), Schema::Older);
        db.migrate().await.unwrap();
        let counts: (i64, i64) =
            sqlx::query_as("SELECT (SELECT COUNT(*) FROM proxies_trusted), (SELECT COUNT(*) FROM proxies_https)")
                .fetch_one(db.read())
                .await
                .unwrap();
        assert_eq!(counts, (1, 0));
        db.close().await;
    }

    /// Search needs FTS5, with its trigram tokenizer for Chinese and
    /// Japanese (catalog.md#search), in the SQLite sqlx builds in.
    #[tokio::test]
    async fn fts5_and_its_trigram_tokenizer_are_built_in() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("CREATE VIRTUAL TABLE words USING fts5(name)").execute(&mut *tx).await.unwrap();
        sqlx::query("CREATE VIRTUAL TABLE chars USING fts5(name, tokenize = 'trigram')")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chars VALUES ('千と千尋の神隠し')").execute(&mut *tx).await.unwrap();
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM chars WHERE chars MATCH '千尋の'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(found, 1);
        drop(tx);
        db.close().await;
    }

    #[tokio::test]
    async fn connections_are_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        db.migrate().await.unwrap();
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode").fetch_one(db.read()).await.unwrap();
        assert_eq!(mode, "wal");
        let keys: bool = sqlx::query_scalar("PRAGMA foreign_keys").fetch_one(db.read()).await.unwrap();
        assert!(keys);
        db.close().await;
    }

    #[tokio::test]
    async fn readers_cant_write_and_the_writer_commits_or_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("CREATE TABLE t (n INTEGER)").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO t VALUES (1)").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO t VALUES (2)").execute(&mut *tx).await.unwrap();
        drop(tx);

        let rows = sqlx::query("SELECT n FROM t").fetch_all(db.read()).await.unwrap();
        assert_eq!(rows.iter().map(|r| r.get::<i64, _>(0)).collect::<Vec<_>>(), [1], "the dropped one rolled back");
        assert!(sqlx::query("INSERT INTO t VALUES (3)").execute(db.read()).await.is_err(), "readers are read-only");
        db.close().await;
    }

    #[tokio::test]
    async fn reads_go_on_while_a_write_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("CREATE TABLE t (n INTEGER)").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO t VALUES (1)").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO t VALUES (2)").execute(&mut *tx).await.unwrap();
        let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM t").fetch_one(db.read()).await.unwrap();
        assert_eq!(seen, 1, "a reader sees what's committed, without waiting");
        tx.commit().await.unwrap();
        db.close().await;
    }

    #[tokio::test]
    async fn the_writer_is_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let first = db.write().await.unwrap();
        let second = tokio::time::timeout(Duration::from_millis(100), db.write()).await;
        assert!(second.is_err(), "the second waits while the first is open");
        drop(first);
        db.write().await.unwrap();
        db.close().await;
    }

    #[tokio::test]
    async fn statistics_are_gathered_for_tables_that_grew_and_only_then() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("CREATE TABLE t (n INTEGER, kind TEXT)").execute(&mut *tx).await.unwrap();
        sqlx::query("CREATE INDEX t_by_kind ON t (kind)").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        assert!(db.gather_statistics().await.unwrap().is_empty(), "an empty table has nothing to measure");

        let mut tx = db.write().await.unwrap();
        sqlx::query(
            "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 5000)
             INSERT INTO t SELECT n, 'k' || (n % 10) FROM c",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(db.gather_statistics().await.unwrap(), ["t"]);
        let stat: String = sqlx::query_scalar("SELECT stat FROM sqlite_stat1 WHERE idx = 't_by_kind'")
            .fetch_one(db.read())
            .await
            .unwrap();
        assert!(stat.starts_with("5000 "), "{stat}");
        assert!(db.gather_statistics().await.unwrap().is_empty(), "unchanged since: nothing to do");
        db.close().await;
    }

    /// A reader already open plans with figures gathered since, not the
    /// ones it loaded with its schema.
    #[tokio::test]
    async fn readers_already_open_plan_with_new_statistics() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_with(&dir.path().join("bosh.db"), 1, &MIGRATOR).await.unwrap();
        let mut tx = db.write().await.unwrap();
        for sql in [
            "CREATE TABLE t (a INTEGER, b INTEGER)",
            "CREATE INDEX t_a ON t (a)",
            "CREATE INDEX t_b ON t (b)",
            "CREATE TABLE u (x INTEGER)",
            "INSERT INTO u VALUES (1)",
            "ANALYZE u",
            // Within what a run reads of each index, so its figures are exact.
            "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 900)
             INSERT INTO t SELECT n % 2, n FROM c",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        let plan = async || {
            sqlx::query("SELECT count(*) FROM u").execute(db.read()).await.unwrap();
            let rows: Vec<(i64, i64, i64, String)> =
                sqlx::query_as("EXPLAIN QUERY PLAN SELECT * FROM t WHERE a = 1 AND b > 100")
                    // Prepared each time: an EXPLAIN opens no transaction, so
                    // one kept prepared is never checked against the schema.
                    // A query is, and is prepared again once it changed.
                    .persistent(false)
                    .fetch_all(db.read())
                    .await
                    .unwrap();
            rows.into_iter().map(|r| r.3).collect::<Vec<_>>().join("; ")
        };
        let before = plan().await;
        assert!(before.contains("USING INDEX t_a"), "without figures, `a` looks selective: {before}");
        assert_eq!(db.gather_statistics().await.unwrap(), ["t"]);
        let after = plan().await;
        assert!(!after.contains("USING INDEX t_a"), "half the rows have `a = 1`: {after}");
        db.close().await;
    }

    /// The steps SQLite takes for `sql`.
    async fn plan(db: &Db, sql: &str) -> Vec<String> {
        let rows: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
                .fetch_all(db.read())
                .await
                .unwrap();
        rows.into_iter().map(|r| r.3).collect()
    }

    /// The hidden copies, which every listing leaves out, are found from
    /// the few missing files, not by reading every copy's parts: also
    /// before statistics are gathered, as during a first scan.
    #[tokio::test]
    async fn hidden_copies_are_found_from_the_missing_files_without_statistics() {
        let dir = tempfile::tempdir().unwrap();
        let db = migrated(&dir.path().join("bosh.db")).await;
        for sql in ["SELECT copy_id FROM hidden_copies", "SELECT id FROM visible_copies WHERE work_id = x'01'"] {
            let plan = plan(&db, sql).await.join("; ");
            assert!(plan.contains("SEARCH f USING COVERING INDEX files_hidden"), "{sql}: {plan}");
            assert!(plan.contains("SEARCH p USING COVERING INDEX copy_parts_by_file"), "{sql}: {plan}");
        }
        db.close().await;
    }

    /// A place's duration reads its copy last and row by row, so a show's
    /// episodes don't look up a copy of everything a profile has begun.
    #[tokio::test]
    async fn a_places_copy_is_read_only_for_the_rows_kept() {
        let dir = tempfile::tempdir().unwrap();
        let db = migrated(&dir.path().join("bosh.db")).await;
        let sql = "SELECT p.position, p.duration FROM resume_places p JOIN works w ON w.id = p.work_id
                   WHERE p.profile_id = x'01' AND w.root_id = x'02' ORDER BY p.updated";
        let plan = plan(&db, sql).await;
        let at = |step: &str| plan.iter().position(|s| s.starts_with(step));
        let (place, work, copy) = (at("SEARCH p "), at("SEARCH w "), at("CORRELATED SCALAR SUBQUERY"));
        assert!(place.is_some() && place < work && work < copy, "{plan:?}");
        db.close().await;
    }

    /// A server from before close calls were kept per copy keeps each of a
    /// movie's on its copies (not one the owner placed), and a show's on
    /// the show (scanning.md#needs-a-match).
    #[tokio::test]
    async fn a_servers_close_calls_from_before_go_to_their_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let older = before(&dir.path().join("older"), 20_270_616_000_000).await;
        let db = Db::open_with(&path, 2, older).await.unwrap();
        db.migrate().await.unwrap();
        let id = |n: u8| {
            let mut id = vec![0u8; 16];
            id[15] = n;
            id
        };
        let mut tx = db.write().await.unwrap();
        for (work, kind) in [(1u8, "movie"), (2, "show"), (3, "movie")] {
            sqlx::query(
                "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (?1, ?2, ?1, 'en', 'W', 'w', 'provider', 0)",
            )
            .bind(id(work))
            .bind(kind)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO match_close_calls (work_id, decided, provider, settled, chosen, asked_title, revisit)
                 VALUES (?1, ?2, 'tmdb', 'votes', '{}', 'W', 1)",
            )
            .bind(id(work))
            .bind(i64::from(work))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        // The movie's copies: two, and one the owner placed; the other movie has none.
        for (copy, by_owner) in [(10u8, 0), (11, 0), (12, 1)] {
            sqlx::query(
                "INSERT INTO copies (id, work_id, origin, work_by_owner, added, seq) VALUES (?1, ?2, 'scanned', ?3, 0, 0)",
            )
            .bind(id(copy))
            .bind(id(1))
            .bind(by_owner)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        db.migrate().await.unwrap();
        // Each id's last byte, as the ids above are made: the close call,
        // its copy or work, when it was decided, and whether it's revisited.
        type Row = (i64, Option<i64>, Option<i64>, i64, bool);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT unicode(substr(id, 16)), unicode(substr(copy_id, 16)), unicode(substr(work_id, 16)), decided, revisit
             FROM match_close_calls ORDER BY id",
        )
        .fetch_all(db.read())
        .await
        .unwrap();
        assert_eq!(rows, [(2, None, Some(2), 2, true), (10, Some(10), None, 1, true), (11, Some(11), None, 1, true)]);

        // A copy that goes to another work leaves its close call behind.
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE copies SET work_id = ?1 WHERE id = ?2")
            .bind(id(3))
            .bind(id(10))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let left: Vec<i64> = sqlx::query_scalar("SELECT unicode(substr(id, 16)) FROM match_close_calls ORDER BY id")
            .fetch_all(db.read())
            .await
            .unwrap();
        assert_eq!(left, [2, 11]);
        db.close().await;
    }

    #[tokio::test]
    async fn a_copy_is_checked_and_holds_what_was_committed() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let mut tx = db.write().await.unwrap();
        sqlx::query("CREATE TABLE t (n INTEGER)").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO t VALUES (7)").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();

        let to = dir.path().join("copy.db");
        db.copy_to(&to).await.unwrap();
        let copy = Db::open_with(&to, 1, &MIGRATOR).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT n FROM t").fetch_one(copy.read()).await.unwrap();
        assert_eq!(n, 7);
        assert!(db.copy_to(&to).await.is_err(), "never over an existing file");
        db.close().await;
    }
}
