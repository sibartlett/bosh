//! A change to a shared copy in any library can affect a page. Track
//! whole tables on our one writer, and treat all other writers as unknown.

use super::Db;

// Keep in step with Catalog::library_keys, silent_episodes, copies_seen
// and the views they use. Access and today's date are part of the key.
const TABLES: &[&str] = &[
    "libraries",
    "library_works",
    "works",
    "work_tags",
    "copies",
    "copy_parts",
    "files",
    "locations",
    "work_states",
    "progress",
    "show_watch",
];

const EVENTS: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];

#[derive(Debug)]
pub(super) struct Stamp {
    observed: i64,
    writer: i64,
    schema: i64,
    version: i64,
}

impl Db {
    /// Like [Self::data_version], but allow library pages to survive
    /// local commits that left all their inputs alone.
    pub async fn library_version(&self) -> Result<i64, sqlx::Error> {
        // sqlx returns a committed transaction's connection on a spawned
        // task. Let it start while the observer checks for commits.
        if self.write.num_idle() == 0 {
            tokio::task::yield_now().await;
        }
        let mut last = self.library.lock().await;
        let observed = self.data_version().await?;
        if let Some(stamp) = last.as_ref()
            && stamp.observed == observed
        {
            return Ok(stamp.version);
        }

        self.refresh_library_version(&mut last, observed).await
    }

    async fn refresh_library_version(&self, last: &mut Option<Stamp>, observed: i64) -> Result<i64, sqlx::Error> {
        // Never wait for a write. Take the old stamp before rearming the
        // marker so cancellation or an error can't leave old pages valid.
        let previous = last.take();
        let Some(mut tx) = self.write.try_begin().await? else {
            return Ok(observed);
        };
        // This connection ignores its own commits. A fresh connection
        // also starts with a fresh counter, but has no marker.
        let writer: i64 = sqlx::query_scalar("PRAGMA main.data_version").fetch_one(&mut *tx).await?;
        let schema: i64 = sqlx::query_scalar("PRAGMA main.schema_version").fetch_one(&mut *tx).await?;
        let triggers: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_temp_master WHERE type = 'trigger' AND name GLOB 'library_page_*'",
        )
        .fetch_one(&mut *tx)
        .await?;
        let installed = triggers == (EVENTS.len() * TABLES.len()) as i64;
        if !installed {
            install(&mut tx).await?;
        }
        let marker = sqlx::query("INSERT OR IGNORE INTO temp.library_page_marker VALUES (1)").execute(&mut *tx).await?;
        tx.commit().await?;
        // With no stamp, a page may already be cached under the version
        // we saw while the writer was busy. A commit between that reading
        // and arming the marker would otherwise go unnoticed.
        let observed = if previous.is_none() { self.data_version().await? } else { observed };
        let version = previous
            .filter(|stamp| {
                installed && marker.rows_affected() == 0 && stamp.writer == writer && stamp.schema == schema
            })
            .map_or(observed, |stamp| stamp.version);
        *last = Some(Stamp { observed, writer, schema, version });
        Ok(version)
    }
}

// A TEMP trigger follows a transaction's rollback, including changes
// through other triggers and cascades. Unlike SQLite's update hook it
// also sees WITHOUT ROWID tables. Only the first change removes a row.
async fn install(conn: &mut sqlx::SqliteConnection) -> Result<(), sqlx::Error> {
    let mut sql =
        String::from("CREATE TEMP TABLE IF NOT EXISTS library_page_marker (id INTEGER PRIMARY KEY) WITHOUT ROWID;");
    for table in TABLES {
        for event in EVENTS {
            sql.push_str(&format!(
                "CREATE TEMP TRIGGER IF NOT EXISTS library_page_{table}_{event} AFTER {event} ON main.{table}
                 BEGIN DELETE FROM library_page_marker; END;"
            ));
        }
    }
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(conn).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADD: &str = "INSERT INTO works(id, kind, root_id, language, title, sort_title, origin, seq)
                       VALUES (x'01', 'movie', x'01', 'en', 'Movie', 'Movie', 'provider', 1)";

    async fn write(db: &Db, sql: &'static str) {
        let mut tx = db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    // sqlx returns a committed connection on a separate task. Exercise
    // the idle-writer path deterministically, apart from the busy test.
    async fn version(db: &Db) -> i64 {
        while db.write.num_idle() == 0 {
            tokio::task::yield_now().await;
        }
        db.library_version().await.unwrap()
    }

    #[tokio::test]
    async fn only_local_unrelated_commits_preserve_the_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let db = crate::migrated(&path).await;
        let other = Db::open(&path).await.unwrap();
        write(&db, "INSERT INTO accounts(id, name, created) VALUES (x'01', 'A', 0)").await;
        let first = version(&db).await;
        let all = db.data_version().await.unwrap();
        const ACCOUNT: &str = "UPDATE accounts SET created = created + 1";
        write(&db, ACCOUNT).await;
        assert_ne!(db.data_version().await.unwrap(), all);
        assert_eq!(version(&db.clone()).await, first);
        // Roll back the marker deletion too.
        let mut tx = db.write().await.unwrap();
        sqlx::query(ADD).execute(&mut *tx).await.unwrap();
        assert_eq!(db.library_version().await.unwrap(), first);
        tx.rollback().await.unwrap();
        write(&db, ACCOUNT).await;
        assert_eq!(version(&db).await, first);

        write(&db, ADD).await;
        write(&db, ACCOUNT).await;
        let added = version(&db).await;
        assert_ne!(added, first);
        // Another connection has no TEMP triggers. A local commit after
        // its change must not hide the change.
        write(&other, "UPDATE works SET sort_title = 'New'").await;
        write(&db, ACCOUNT).await;
        let renamed = version(&db).await;
        assert_ne!(renamed, added);
        write(&other, ACCOUNT).await;
        let external = version(&db).await;
        assert_ne!(external, renamed);
        write(&db, "CREATE VIEW example AS SELECT 1").await;
        assert_ne!(version(&db).await, external);
        other.close().await;
        db.close().await;
    }

    #[tokio::test]
    async fn a_commit_between_observing_and_arming_cannot_preserve_a_busy_page() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::migrated(&dir.path().join("library.db")).await;
        let mut tx = db.write().await.unwrap();
        let busy = db.library_version().await.unwrap();

        // A second page observes the same version. The writer commits
        // before that page can install its marker.
        let mut last = db.library.lock().await;
        let observed = db.data_version().await.unwrap();
        assert_eq!(observed, busy);
        sqlx::query(ADD).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        while db.write.num_idle() == 0 {
            tokio::task::yield_now().await;
        }
        let fresh = db.refresh_library_version(&mut last, observed).await.unwrap();
        drop(last);
        assert_ne!(fresh, busy);
        assert_eq!(version(&db).await, fresh);
        db.close().await;
    }

    #[tokio::test]
    async fn a_busy_or_replaced_writer_loses_the_proof() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::migrated(&dir.path().join("library.db")).await;
        let first = version(&db).await;
        write(&db, "INSERT INTO accounts(id, name, created) VALUES (x'01', 'A', 0)").await;
        let tx = db.write().await.unwrap();
        let busy = db.library_version().await.unwrap();
        assert_ne!(busy, first);
        tx.rollback().await.unwrap();
        assert_eq!(version(&db).await, busy);

        db.write.acquire().await.unwrap().close().await.unwrap();
        write(&db, "UPDATE accounts SET name = 'B'").await;
        assert_ne!(version(&db).await, busy);
        db.close().await;
        assert!(db.library_version().await.is_err());
    }
}
