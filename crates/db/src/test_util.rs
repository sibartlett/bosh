//! An empty, migrated database for tests, this crate's and others'.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::Db;

/// The copy in the run's `folder`: one for each set of migrations, as a
/// folder kept between runs can hold another branch's.
fn copy_in(folder: &Path) -> PathBuf {
    let mut migrations = DefaultHasher::new();
    for migration in crate::MIGRATOR.iter() {
        (migration.version, &migration.checksum).hash(&mut migrations);
    }
    folder.join(format!("migrated-{:016x}.db", migrations.finish()))
}

/// The database at `path`, open and migrated: one of the test's own, that
/// no other test sees.
///
/// Migrating takes many times longer than copying a file, and nextest runs
/// each test in a process of its own. So where a run gives its tests a
/// folder (`BOSH_TEST_DB_DIR`, specs/practices.md#ci), the first one leaves
/// a copy of the empty database there, and the rest start from it. A test
/// of migrating itself opens and migrates its own.
///
/// # Panics
///
/// If the database can't be made.
pub async fn migrated(path: &Path) -> Db {
    let folder = std::env::var_os("BOSH_TEST_DB_DIR").filter(|dir| !dir.is_empty());
    migrated_from(path, folder.map(PathBuf::from).as_deref()).await
}

/// [`migrated`], from the copy in `folder`.
#[allow(clippy::expect_used)]
async fn migrated_from(path: &Path, folder: Option<&Path>) -> Db {
    // One the test opens again keeps what's in it, and isn't shared.
    let to_share = match folder.filter(|_| !path.exists()) {
        Some(folder) if copy_in(folder).exists() => {
            std::fs::copy(copy_in(folder), path).expect("the empty database is copied");
            None
        }
        folder => folder,
    };
    let db = Db::open(path).await.expect("the test's database opens");
    // Which does nothing to a copy.
    db.migrate().await.expect("the test's database is migrated");
    if let Some(folder) = to_share {
        // A folder that can't be written to is a mistake in the setup.
        let file = tempfile::NamedTempFile::new_in(folder).expect("the tests' folder is writable").into_temp_path();
        if let Err(err) = share(&db, file, &copy_in(folder)).await {
            // The next test makes its own.
            eprintln!("couldn't share the empty database: {err}");
        }
    }
    db
}

/// Leaves a copy of `db` at `to`, whole or not at all, keeping the first if
/// several tests start together.
async fn share(db: &Db, file: tempfile::TempPath, to: &Path) -> Result<(), Box<dyn std::error::Error>> {
    // A snapshot includes changes still in the WAL.
    db.snapshot_to(&file).await?;
    match file.persist_noclobber(to) {
        Err(err) if err.error.kind() != std::io::ErrorKind::AlreadyExists => Err(err.error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Everything the schema is made of, and the migrations applied.
    async fn schema(db: &Db) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT IFNULL(sql, name) FROM sqlite_schema
             UNION ALL SELECT version || hex(checksum) FROM _sqlx_migrations ORDER BY 1",
        )
        .fetch_all(db.read())
        .await
        .unwrap()
    }

    async fn accounts(db: &Db) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM accounts").fetch_one(db.read()).await.unwrap()
    }

    async fn add_account(db: &Db) {
        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (X'01', 'sam', 0)")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn each_copy_is_whole_and_a_tests_own() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Some(dir.path());
        let scratch = migrated_from(&dir.path().join("scratch.db"), None).await;
        assert!(!copy_in(dir.path()).exists(), "none is left without a folder");

        // The first leaves the copy, empty whatever it writes itself.
        let first = migrated_from(&dir.path().join("first.db"), folder).await;
        assert!(copy_in(dir.path()).exists());
        add_account(&first).await;
        let second = migrated_from(&dir.path().join("second.db"), folder).await;
        assert_eq!(accounts(&second).await, 0);
        assert_eq!(schema(&second).await, schema(&scratch).await, "as one migrated from nothing");
        add_account(&second).await;
        assert_eq!(accounts(&migrated_from(&dir.path().join("third.db"), folder).await).await, 0);

        // They do start from it: what's in it is in theirs.
        std::fs::remove_file(copy_in(dir.path())).unwrap();
        second.snapshot_to(&copy_in(dir.path())).await.unwrap();
        assert_eq!(accounts(&migrated_from(&dir.path().join("fourth.db"), folder).await).await, 1);

        // One opened again is the test's as it left it, and is never what
        // others start from.
        std::fs::remove_file(copy_in(dir.path())).unwrap();
        assert_eq!(accounts(&migrated_from(&dir.path().join("second.db"), folder).await).await, 1);
        assert!(!copy_in(dir.path()).exists());
    }
}
