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

#![cfg_attr(not(all(windows, feature = "test-util")), forbid(unsafe_code))]

mod library;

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

/// Fails a build that didn't read `.cargo/config.toml` and has no flags of
/// its own for SQLite: nothing else would say why it's slow.
const _: () = assert!(
    option_env!("LIBSQLITE3_FLAGS").is_some(),
    "SQLite's flags aren't set: build from the repository, or set LIBSQLITE3_FLAGS to those in its .cargo/config.toml"
);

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
        "the database is from a build before the first release's schema (its step {0} came before it), which isn't \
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
    observer: std::sync::Arc<tokio::sync::Mutex<Option<sqlx::SqliteConnection>>>,
    library: std::sync::Arc<tokio::sync::Mutex<Option<library::Stamp>>>,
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
            observer: Default::default(),
            library: Default::default(),
            migrator,
            #[cfg(any(test, feature = "test-util"))]
            waiting: test_util::Waiting::default(),
        })
    }

    /// The readers, for queries.
    pub fn read(&self) -> &SqlitePool {
        &self.read
    }

    /// Equal readings on this database mean no commits in between. SQLite's
    /// data_version is local to a connection and ignores its own writes, so
    /// use one read-only connection for the lifetime of the database. Never
    /// hold a pooled reader while waiting for the next page.
    pub async fn data_version(&self) -> Result<i64, sqlx::Error> {
        let mut observer = self.observer.lock().await;
        if self.read.is_closed() {
            return Err(sqlx::Error::PoolClosed);
        }
        let conn = match observer.as_mut() {
            Some(conn) => conn,
            None => observer.insert(self.read.connect_options().connect().await?),
        };
        sqlx::query_scalar("PRAGMA main.data_version").fetch_one(conn).await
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
        if let Some(conn) = self.observer.lock().await.take() {
            let _ = conn.close().await;
        }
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
    }

    /// As `.cargo/config.toml` has it compiled.
    #[tokio::test]
    async fn sqlite_counts_no_memory() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let options: Vec<String> = sqlx::query_scalar("PRAGMA compile_options").fetch_all(db.read()).await.unwrap();
        for option in ["DEFAULT_MEMSTATUS=0", "DISABLE_PAGECACHE_OVERFLOW_STATS"] {
            assert!(options.iter().any(|o| o == option), "{option}: {options:?}");
        }
    }

    /// A database from before the baseline, as the builds before the first
    /// release made it, says so, and is left as it was.
    #[tokio::test]
    async fn a_database_from_before_the_baseline_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.db");
        let steps = [
            ("20270500000000_baseline.sql", "CREATE TABLE works (id BLOB PRIMARY KEY);"),
            ("20270648000000_accounts_proxies.sql", "INSERT INTO works (id) VALUES (X'01');"),
        ];
        let old = migrator(&dir.path().join("old"), &steps).await;
        let db = Db::open_with(&path, 2, old).await.unwrap();
        db.migrate().await.unwrap();
        db.close().await;

        let db = open(&dir).await;
        assert!(matches!(db.schema().await, Err(DbError::BeforeBaseline(20_270_500_000_000))));
        let refused = db.migrate().await.unwrap_err();
        assert!(refused.to_string().contains("start again from an empty data folder"), "{refused}");
        let works: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works").fetch_one(db.read()).await.unwrap();
        let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(db.read())
            .await
            .unwrap();
        assert_eq!((works, applied), (1, vec![20_270_500_000_000, 20_270_648_000_000]));
        db.close().await;
    }

    /// Search's indexes hold each name as search spells it
    /// (catalog.md#search), and a name changed leaves nothing behind.
    #[tokio::test]
    async fn names_are_kept_as_search_spells_them() {
        let dir = tempfile::tempdir().unwrap();
        let db = migrated(&dir.path().join("bosh.db")).await;
        let mut tx = db.write().await.unwrap();
        for (id, title) in [(0x0A, "Un c\u{153}ur en hiver"), (0x0B, "Die Stra\u{df}e")] {
            sqlx::query(
                "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (?1, 'movie', ?1, 'fr', ?2, ?2, 'provider', 1)",
            )
            .bind(vec![id])
            .bind(title)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        for (index, query, found) in
            [("search_words", "coeur", 0x0A), ("search_words", "strasse", 0x0B), ("search_chars", "coeur", 0x0A)]
        {
            let sql = format!(
                "SELECT DISTINCT n.id FROM {index} f JOIN search_names n ON n.rowid = f.rowid WHERE {index} MATCH ?"
            );
            let works: Vec<Vec<u8>> =
                sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(query).fetch_all(&mut *tx).await.unwrap();
            assert_eq!(works, [[found]], "{query} in {index}");
        }
        sqlx::query("UPDATE works SET title = 'L\u{e6}ra', sort_title = 'L\u{e6}ra' WHERE id = X'0A'")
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
    async fn data_version_follows_commits_even_from_another_writer() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir).await;
        let other = open(&dir).await;
        for writer in [&db, &other] {
            let before = db.data_version().await.unwrap();
            let mut tx = writer.write().await.unwrap();
            sqlx::query("CREATE TABLE IF NOT EXISTS t (n INTEGER)").execute(&mut *tx).await.unwrap();
            sqlx::query("INSERT INTO t VALUES (1)").execute(&mut *tx).await.unwrap();
            assert_eq!(db.clone().data_version().await.unwrap(), before);
            tx.commit().await.unwrap();
            assert_ne!(db.data_version().await.unwrap(), before);
        }
        other.close().await;
        db.close().await;
        assert!(db.data_version().await.is_err());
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

    /// A copy that goes to another work leaves its close call behind.
    #[tokio::test]
    async fn a_close_call_goes_as_its_copy_goes_to_another_work() {
        let dir = tempfile::tempdir().unwrap();
        let db = migrated(&dir.path().join("bosh.db")).await;
        let mut tx = db.write().await.unwrap();
        for sql in [
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (X'01', 'movie', X'01', 'en', 'W', 'w', 'provider', 0), (X'02', 'movie', X'02', 'en', 'W', 'w', 'provider', 0)",
            "INSERT INTO copies (id, work_id, origin, work_by_owner, added, seq)
             VALUES (X'0A', X'01', 'scanned', 0, 0, 0), (X'0B', X'01', 'scanned', 0, 0, 0)",
            "INSERT INTO match_close_calls (id, copy_id, decided, provider, settled, chosen, asked_title, revisit)
             VALUES (X'0A', X'0A', 1, 'tmdb', 'votes', '{}', 'W', 1), (X'0B', X'0B', 1, 'tmdb', 'votes', '{}', 'W', 1)",
            "UPDATE copies SET work_id = X'02' WHERE id = X'0A'",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        let left: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT id FROM match_close_calls").fetch_all(&mut *tx).await.unwrap();
        assert_eq!(left, [[0x0B]]);
        drop(tx);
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
