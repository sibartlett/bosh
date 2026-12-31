//! For tests, this crate's and others': an empty, migrated database, and who
//! is waiting to write to one.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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
    #[cfg(all(windows, feature = "test-util"))]
    if std::env::var_os("BOSH_TRIAL_NO_HOOK").is_none() { leaving::at_once(); }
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

/// Ends a test's process on Windows without its libraries' own endings.
///
/// A test can pass with threads still running, as SQLite's are until its
/// database is closed. Windows stops them where they are as the process
/// ends, then lets each library clean up. One stopped while it allocated can
/// leave the heap unusable, and Windows' certificate library, which allocates
/// as it's unloaded, then never returns: the test had passed, and nextest
/// ended it 10 minutes later.
///
/// Set by [`migrated`], which only tests call, and not by [`Db::open`]: the
/// server's own program is built with this feature beside the tests, and
/// what it returns from `main` would be lost.
#[cfg(all(windows, feature = "test-util"))]
#[allow(unsafe_code)]
mod leaving {
    use std::ffi::c_int;
    use std::sync::Once;

    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

    unsafe extern "C" {
        /// The C runtime's: calls `end` once `main` has returned.
        fn atexit(end: extern "C" fn()) -> c_int;
    }

    pub(super) fn at_once() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: `end` is a function of the program's own, there until
            // it ends, takes nothing and doesn't unwind. Refused (not 0), the
            // process ends as it did.
            unsafe { atexit(end) };
        });
    }

    /// Only a run that passed gets here, so its code is 0: Rust's test
    /// harness leaves a failed one with `process::exit`, which on Windows
    /// doesn't call what `atexit` was given (tests/it/leaving.rs). What was
    /// printed is flushed by then.
    extern "C" fn end() {
        // SAFETY: the handle is this process's own, always valid, and
        // nothing of the process is used after.
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    }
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

/// How many are waiting for the writer.
#[derive(Clone, Debug, Default)]
pub(crate) struct Waiting(Arc<AtomicUsize>);

impl Waiting {
    /// Counts one more, until what's returned is dropped.
    pub(crate) fn one_more(&self) -> OneWaiting {
        self.0.fetch_add(1, Ordering::SeqCst);
        OneWaiting(self.clone())
    }
}

pub(crate) struct OneWaiting(Waiting);

impl Drop for OneWaiting {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Db {
    /// How many have asked for the writer ([`Db::write`]) and don't have it
    /// yet.
    ///
    /// A test that holds the writer learns from it that another change has
    /// done all it does before it writes, and can only wait, so what the
    /// test commits then comes exactly in between.
    pub fn waiting_to_write(&self) -> usize {
        self.waiting.0.load(Ordering::SeqCst)
    }

    /// Whether any connection is in use, so an answer may be on its way.
    pub fn busy(&self) -> bool {
        self.observer.try_lock().is_err()
            || [&self.read, &self.write].iter().any(|pool| pool.num_idle() < pool.size() as usize)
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

    #[tokio::test]
    async fn those_waiting_for_the_writer_are_counted_until_they_have_it_or_give_up() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
        let held = db.write().await.unwrap();
        assert_eq!(db.waiting_to_write(), 0, "one that has it isn't waiting");

        let mut second = Box::pin(db.write());
        let mut third = Box::pin(db.write());
        assert_eq!(db.waiting_to_write(), 0, "nor one that hasn't asked yet");
        for waiting in [&mut second, &mut third] {
            tokio::select! {
                biased;
                _ = waiting => panic!("the writer is held"),
                () = std::future::ready(()) => {}
            }
        }
        assert_eq!(db.clone().waiting_to_write(), 2, "the same from every clone");
        drop(third);
        assert_eq!(db.waiting_to_write(), 1);
        held.rollback().await.unwrap();
        let second = second.await.unwrap();
        assert_eq!(db.waiting_to_write(), 0);
        second.rollback().await.unwrap();
    }
}
