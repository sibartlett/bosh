//! An empty, migrated database for other crates' tests.

use std::path::{Path, PathBuf};

use crate::Db;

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
    let template = folder.filter(|_| !path.exists()).map(|folder| folder.join("migrated.db"));
    let ready = template.as_ref().is_some_and(|file| file.exists());
    if let Some(file) = template.as_ref().filter(|_| ready) {
        std::fs::copy(file, path).expect("the empty database is copied");
    }
    let db = Db::open(path).await.expect("the test's database opens");
    // A folder kept between runs can hold an older schema.
    db.migrate().await.expect("the test's database is migrated");
    if !ready && let Some(template) = template {
        share(&db, &template).await;
    }
    db
}

/// Leaves a copy of `db` at `template`, whole or not at all, keeping the
/// first if several tests start together.
#[allow(clippy::expect_used)]
async fn share(db: &Db, template: &Path) {
    // A folder that can't be written to is a mistake in the setup.
    let file = tempfile::NamedTempFile::new_in(template.parent().expect("a file in the folder"))
        .expect("the tests' folder is writable")
        .into_temp_path();
    // A snapshot includes changes still in the WAL.
    if let Err(err) = db.snapshot_to(&file).await {
        // The next test makes its own.
        eprintln!("couldn't share the empty database: {err}");
        return;
    }
    if let Err(err) = file.persist_noclobber(template)
        && err.error.kind() != std::io::ErrorKind::AlreadyExists
    {
        eprintln!("couldn't share the empty database: {err}");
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
        assert!(!dir.path().join("migrated.db").exists(), "none is left without a folder");

        // The first leaves the copy, empty whatever it writes itself.
        let first = migrated_from(&dir.path().join("first.db"), folder).await;
        assert!(dir.path().join("migrated.db").exists());
        add_account(&first).await;
        let second = migrated_from(&dir.path().join("second.db"), folder).await;
        assert_eq!(accounts(&second).await, 0);
        assert_eq!(schema(&second).await, schema(&scratch).await, "as one migrated from nothing");
        add_account(&second).await;
        assert_eq!(accounts(&migrated_from(&dir.path().join("third.db"), folder).await).await, 0);

        // One opened again is the test's as it left it, and is never what
        // others start from.
        std::fs::remove_file(dir.path().join("migrated.db")).unwrap();
        assert_eq!(accounts(&migrated_from(&dir.path().join("second.db"), folder).await).await, 1);
        assert!(!dir.path().join("migrated.db").exists());
    }
}
