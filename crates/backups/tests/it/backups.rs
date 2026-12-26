//! Backups made from a real database: what they hold and leave out, the
//! files they refuse to restore, a backup while writes go on, and a backup
//! copied into place by hand.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use backups::restore::{self, Adopted, KeysChoice, RestoreError};
use backups::{BackupError, Backups, FileError, KeyPair, Kind, Passphrase, SettingsChange, Upload};
use context::{Context, ManualClock, SeededRandom};
use db::Db;
use sqlx::{ConnectOptions, Row};

const PASSPHRASE: &str = "a passphrase for the keys";

struct Server {
    dir: tempfile::TempDir,
    db: Db,
    clock: Arc<ManualClock>,
    backups: Backups,
}

fn keys() -> KeyPair {
    KeyPair::new([5; 32], [6; 32])
}

async fn server_with(keys: Option<KeyPair>, uploads: Vec<Upload>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let listed = Arc::new(move || {
        let uploads = uploads.clone();
        Box::pin(async move { Ok(uploads) }) as backups::BoxFuture<'static, Result<Vec<Upload>, backups::UploadsError>>
    });
    let backups = Backups::new(context, db.clone(), dir.path(), None, keys, listed);
    Server { dir, db, clock, backups }
}

async fn server() -> Server {
    server_with(Some(keys()), Vec::new()).await
}

async fn sql(db: &Db, query: &'static str) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(query).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

async fn open(path: &Path) -> sqlx::SqliteConnection {
    sqlx::sqlite::SqliteConnectOptions::new().filename(path).read_only(true).connect().await.unwrap()
}

fn copy_of(path: &Path, name: &str) -> PathBuf {
    let to = path.parent().unwrap().join(name);
    std::fs::copy(path, &to).unwrap();
    to
}

#[tokio::test]
async fn a_backup_holds_the_database_the_keys_and_uploads_but_no_sessions() {
    let blob = b"an uploaded poster".to_vec();
    let hash: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&blob).iter().map(|b| format!("{b:02x}")).collect()
    };
    let s = server_with(Some(keys()), vec![Upload::blob(&hash).unwrap()]).await;
    let blobs = s.dir.path().join("blobs").join(&hash[..2]);
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join(&hash), &blob).unwrap();
    sql(&s.db, "UPDATE server_name SET name = 'Home' WHERE id = 1").await;
    sql(&s.db, "INSERT INTO accounts (id, name, password_hash, created) VALUES (X'01', 'sam', 'hash', 1)").await;
    sql(
        &s.db,
        "INSERT INTO profiles (id, account_id, name, role, main, created, language, theme, fonts, text_size, autoplay)
         VALUES (X'02', X'01', 'Sam', 1, 1, 1, 'fr', 'plum', 'clear', 'larger', 0)",
    )
    .await;
    sql(
        &s.db,
        "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used)
         VALUES (X'03', X'0404', X'01', X'02', 1, 1)",
    )
    .await;
    sql(&s.db, "INSERT INTO composed_covers (key, posters, blob) VALUES ('k', '[\"p\"]', 'blob:made')").await;
    sql(&s.db, "INSERT INTO pictures_waiting (hash, unnamed) VALUES ('old', 1)").await;
    sql(&s.db, "INSERT INTO proxies_https (address, at) VALUES ('192.168.1.2', 1)").await;
    sql(
        &s.db,
        "INSERT INTO account_devices (account_id, id, name, keeps, seen, chosen)
         VALUES (X'01', X'05', 'Mac · Chrome', 1, 1, 'Studio')",
    )
    .await;
    sql(
        &s.db,
        "INSERT INTO push_subscriptions (profile_id, device_id, nonce, sealed, created) VALUES (X'02', X'05', X'00', X'00', 1)",
    )
    .await;
    sql(
        &s.db,
        "INSERT INTO notifications (id, profile, kind, detail, created, changed, amount, bell, urgent)
         VALUES (1, X'02', 'backup_failed', '', 1, 1, 1, 1, 0)",
    )
    .await;
    sql(&s.db, "INSERT INTO notification_outbox (story, service, shared, due) VALUES (1, 'email', 0, 1)").await;
    sql(&s.db, "INSERT INTO notification_push (story, profile, device, due) VALUES (1, X'02', X'05', 1)").await;
    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();

    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    assert_eq!(made, s.dir.path().join("backups").join("bosh-2026-11-18-1106.backup"));
    assert!(!made.with_extension("backup.partial").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&made), 0o600);
        assert_eq!(mode(made.parent().unwrap()), 0o700);
    }
    let checked = backups::file::check(&made, true).await.unwrap();
    assert_eq!(checked.info.kind, Some(Kind::Manual));
    assert_eq!(checked.info.server_name.as_deref(), Some("Home"));
    assert_eq!((checked.info.accounts, checked.info.uploads), (1, 1));
    assert!(checked.info.keys);
    let opened = backups::keys::open(checked.bundle.as_ref().unwrap(), &Passphrase::new(PASSPHRASE.into())).unwrap();
    assert_eq!(opened, keys());

    let mut conn = open(&made).await;
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&mut conn).await.unwrap();
    assert_eq!(sessions, 0, "no one's session is in a backup");
    let covers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM composed_covers").fetch_one(&mut conn).await.unwrap();
    assert_eq!(covers, 0, "covers are made again as they're asked for");
    let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pictures_waiting").fetch_one(&mut conn).await.unwrap();
    assert_eq!(waiting, 0, "a restored server starts each picture's wait again");
    let pushes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM push_subscriptions").fetch_one(&mut conn).await.unwrap();
    assert_eq!(pushes, 0, "browsers subscribe again");
    let waiting: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM notification_outbox) + (SELECT COUNT(*) FROM notification_push)",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(waiting, 0, "a restored server doesn't send old alerts again");
    let from: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM proxies_https").fetch_one(&mut conn).await.unwrap();
    assert_eq!(from, 0, "where a proxy is belongs to the network the server was on");
    let named: Option<String> =
        sqlx::query_scalar("SELECT chosen FROM account_devices").fetch_one(&mut conn).await.unwrap();
    assert_eq!(named.as_deref(), Some("Studio"), "the account's devices are kept, with the names people gave them");
    let own: (String, String, String, String, bool) =
        sqlx::query_as("SELECT language, theme, fonts, text_size, autoplay FROM profiles")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(
        own,
        ("fr".into(), "plum".into(), "clear".into(), "larger".into(), false),
        "a profile's own settings, its appearance and autoplay with them"
    );
    let row = sqlx::query("SELECT path, data FROM bosh_backup_files").fetch_one(&mut conn).await.unwrap();
    assert_eq!(row.get::<String, _>(0), format!("blobs/{}/{hash}", &hash[..2]));
    assert_eq!(row.get::<Vec<u8>, _>(1), blob);

    // Listed, with how it went.
    let listed = s.backups.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kept_as, backups::KeptAs::UntilNextBackup, "asked for: apart from the days'");
    assert!(s.backups.daily_due().await.unwrap(), "Back up now never stands in for the daily backup");
    let runs = s.backups.runs(10).await.unwrap();
    assert!(runs[0].ok);
    assert_eq!(s.backups.last_good().await.unwrap(), Some(1_795_000_000_000));
}

#[tokio::test]
async fn a_backup_never_replaces_one_made_the_same_minute() {
    let s = server().await;
    let folder = s.dir.path().join("backups");
    std::fs::create_dir_all(&folder).unwrap();
    // One a crash left goes, its lock with it; one another run is writing
    // (a `bosh backup` beside the server, holding its lock) stays.
    let stale = folder.join("bosh-2026-11-18-0906.backup.0123.partial");
    let fresh = folder.join("bosh-2026-11-18-1105.backup.4567.partial");
    std::fs::write(&stale, "cut short").unwrap();
    std::fs::write(folder.join("bosh-2026-11-18-0906.backup.0123.partial.lock"), "").unwrap();
    std::fs::write(&fresh, "being written").unwrap();
    let held = std::fs::File::create(folder.join("bosh-2026-11-18-1105.backup.4567.partial.lock")).unwrap();
    held.try_lock().unwrap();
    // A lock left with no partial goes; one this account can't open (a run
    // as another account) is taken as held.
    let stray = folder.join("bosh-2026-11-18-0800.backup.89ab.partial.lock");
    std::fs::File::create(&stray)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_795_000_000 - 7200))
        .unwrap();
    // One made a moment ago is a run about to make its partial: it stays.
    let new_lock = folder.join("bosh-2026-11-18-1106.backup.aaaa.partial.lock");
    std::fs::File::create(&new_lock)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_795_000_000 - 10))
        .unwrap();
    #[cfg(unix)]
    let other = {
        use std::os::unix::fs::PermissionsExt;
        let partial = folder.join("bosh-2026-11-18-1104.backup.cdef.partial");
        std::fs::write(&partial, "another account's").unwrap();
        let lock = folder.join("bosh-2026-11-18-1104.backup.cdef.partial.lock");
        std::fs::write(&lock, "").unwrap();
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000)).unwrap();
        (partial, lock)
    };
    let first = s.backups.back_up(Kind::Manual).await.unwrap();
    let second = s.backups.back_up_to(Kind::Manual, &folder).await.unwrap();
    assert_eq!(first, folder.join("bosh-2026-11-18-1106.backup"));
    assert_eq!(second, folder.join("bosh-2026-11-18-1106-2.backup"));
    assert!(first.exists() && second.exists());
    assert!(!stale.exists(), "what a crash left goes");
    assert!(!folder.join("bosh-2026-11-18-0906.backup.0123.partial.lock").exists());
    assert!(fresh.exists(), "another run's partial is never touched");
    assert!(!stray.exists(), "a lock left with no partial goes");
    assert!(new_lock.exists(), "a new lock with no partial yet stays");
    #[cfg(unix)]
    {
        // Root opens anything: then the check says nothing.
        let can_open = std::fs::File::open(&other.1).is_ok();
        assert!(can_open || other.0.exists(), "a partial whose lock can't be opened stays");
        std::fs::remove_file(&other.0).ok();
        std::fs::remove_file(&other.1).ok();
    }
    drop(held);
    let partials = std::fs::read_dir(&folder)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".partial"))
        .count();
    assert_eq!(partials, 1, "a backup leaves no partial file of its own");
}

#[tokio::test]
async fn a_backup_being_written_is_private_from_the_start() {
    let s = server().await;
    let shared = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(shared.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let source = backups::file::Source {
        db: &s.db,
        data: s.dir.path(),
        kind: Kind::Manual,
        made: 1,
        keys: None,
        uploads: &[],
        run: uuid::Uuid::from_u128(9),
    };
    let dir = shared.path().to_owned();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_in = seen.clone();
    let (made, _) = backups::file::write_staged(source, shared.path(), "bosh-x.backup", move || {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            // The run's lock, beside it, holds nothing.
            if entry.file_name().to_string_lossy().ends_with(".lock") {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
                seen_in.lock().unwrap().push((entry.file_name().to_string_lossy().into_owned(), mode));
            }
            #[cfg(not(unix))]
            seen_in.lock().unwrap().push((entry.file_name().to_string_lossy().into_owned(), 0o600));
        }
    })
    .await
    .unwrap();
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen, [("bosh-x.backup.00000000000000000000000000000009.partial".to_owned(), 0o600)]);
    assert!(made.exists());
    assert_eq!(std::fs::read_dir(shared.path()).unwrap().count(), 1, "only the backup is left");
}

#[tokio::test]
async fn without_a_passphrase_or_with_keys_replaced_the_keys_are_left_out() {
    let s = server().await;
    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    assert!(!backups::file::check(&made, true).await.unwrap().info.keys, "no passphrase: no keys");

    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();
    // The same database with other keys: the bundle isn't theirs.
    let other = Backups::new(
        Context::new(s.clock.clone(), Arc::new(SeededRandom::new(4))),
        s.db.clone(),
        s.dir.path(),
        None,
        Some(KeyPair::new([8; 32], [9; 32])),
        Backups::no_uploads(),
    );
    assert!(!other.passphrase().await.unwrap().unwrap().current);
    s.clock.advance(Duration::from_secs(60));
    let made = other.back_up(Kind::Manual).await.unwrap();
    let checked = backups::file::check(&made, true).await.unwrap();
    assert!(!checked.info.keys && checked.bundle.is_none(), "keys it doesn't have aren't held");
    assert!(matches!(
        other.set_passphrase(Passphrase::new("too short".into())).await,
        Err(backups::BackupError::Invalid(backups::Invalid::PassphraseTooShort))
    ));
}

#[tokio::test]
async fn damaged_cut_short_and_newer_backups_are_refused() {
    let s = server().await;
    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    let bytes = std::fs::read(&made).unwrap();

    let cut = made.with_file_name("cut.backup");
    std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(backups::file::check(&cut, true).await, Err(FileError::Damaged(_))), "cut short");

    let damaged = made.with_file_name("damaged.backup");
    let mut flipped = bytes.clone();
    for byte in &mut flipped[8192..12288] {
        *byte ^= 0x5a;
    }
    std::fs::write(&damaged, &flipped).unwrap();
    assert!(matches!(backups::file::check(&damaged, true).await, Err(FileError::Damaged(_))), "damaged");

    let text = made.with_file_name("text.backup");
    std::fs::write(&text, "not a database at all").unwrap();
    let not_one = backups::file::check(&text, true).await.unwrap_err();
    assert!(matches!(not_one, FileError::Damaged(_)));
    // Why, as a code, with SQLite's own words beside it and not the
    // server's (nor sqlx's) wrapping.
    let problem = not_one.problem();
    assert_eq!(problem.code, "unreadable", "{problem:?}");
    let said = &problem.values["said"];
    assert!(said.contains("not a database") && !said.contains("returned from database"), "{said}");

    // A SQLite database that isn't Bosh's: a code, and nothing said.
    let other = made.with_file_name("other.backup");
    let mut conn =
        sqlx::sqlite::SqliteConnectOptions::new().filename(&other).create_if_missing(true).connect().await.unwrap();
    sqlx::query("CREATE TABLE notes (text TEXT)").execute(&mut conn).await.unwrap();
    drop(conn);
    let problem = backups::file::check(&other, true).await.unwrap_err().problem();
    assert_eq!((problem.code.as_str(), problem.values.is_empty()), ("not_bosh", true));

    let newer = copy_of(&made, "newer.backup");
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new().filename(&newer).connect().await.unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (99991231000000, 'from the future', 1, X'00', 0)",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("UPDATE bosh_backup SET version = '9.0.0'").execute(&mut conn).await.unwrap();
    drop(conn);
    match backups::file::check(&newer, true).await {
        Err(err @ FileError::Newer { .. }) => {
            let FileError::Newer { version } = &err else { unreachable!() };
            assert_eq!(version.as_deref(), Some("9.0.0"));
            let problem = err.problem();
            assert_eq!((problem.code.as_str(), problem.values["version"].as_str()), ("newer", "9.0.0"));
        }
        other => panic!("{other:?}"),
    }

    let format = copy_of(&made, "format.backup");
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new().filename(&format).connect().await.unwrap();
    sqlx::query("UPDATE bosh_backup SET format = 2").execute(&mut conn).await.unwrap();
    drop(conn);
    assert!(matches!(backups::file::check(&format, true).await, Err(FileError::Newer { .. })));
    // The list reads what a backup says without checking it whole, and
    // still refuses a newer format.
    assert!(matches!(backups::file::read(&format).await, Err(FileError::Newer { .. })));
    assert_eq!(backups::file::read(&made).await.unwrap().kind, Some(Kind::Manual));

    // One that can't be read is listed as damaged, and never removed by
    // the rotation (one damaged inside is found by the check before a
    // restore, which reads it whole).
    std::fs::rename(&text, made.with_file_name("bosh-2000-01-01-0000.backup")).unwrap();
    let listed = s.backups.list().await.unwrap();
    let old = listed.iter().find(|l| l.name == "bosh-2000-01-01-0000.backup").unwrap();
    let problem = old.info.as_ref().unwrap_err();
    assert_eq!(problem.reason.code, "unreadable", "the list says why as a code");
    assert!(problem.error.starts_with("this file isn't a Bosh backup"), "and in English: {}", problem.error);
    assert_eq!(old.kept_as, backups::KeptAs::LeftAlone);
}

#[tokio::test]
async fn a_backup_from_before_the_baseline_is_refused_and_left_as_it_was() {
    let s = server().await;
    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    let before = copy_of(&made, "before.backup");
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new().filename(&before).connect().await.unwrap();
    // The last migration the baseline took in, in place of the baseline and
    // those after it.
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version > (SELECT MIN(version) FROM _sqlx_migrations)")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET version = 20270648000000, description = 'requests ready'")
        .execute(&mut conn)
        .await
        .unwrap();
    drop(conn);
    let bytes = std::fs::read(&before).unwrap();
    let refused = backups::file::check(&before, true).await.unwrap_err();
    assert!(matches!(refused, FileError::Newer { .. }), "{refused:?}");
    assert!(std::fs::read(&before).unwrap() == bytes, "checking it changes nothing");
}

#[tokio::test]
async fn an_older_backup_is_migrated_and_a_wrong_passphrase_refused() {
    let s = server().await;
    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();
    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    let older = copy_of(&made, "older.backup");
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new().filename(&older).connect().await.unwrap();
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = (SELECT MAX(version) FROM _sqlx_migrations)")
        .execute(&mut conn)
        .await
        .unwrap();
    drop(conn);
    let checked = backups::file::check(&older, true).await.unwrap();
    assert_eq!(checked.opens, backups::Opens::Older);

    let wrong = restore::check_passphrase(&checked, Some(Passphrase::new("not the passphrase".into())), false).await;
    assert!(matches!(wrong, Err(RestoreError::WrongPassphrase(_))));
    assert!(matches!(restore::check_passphrase(&checked, None, false).await, Err(RestoreError::PassphraseNeeded)));
    assert!(matches!(restore::check_passphrase(&checked, None, true).await, Ok(KeysChoice::Keep)));
    let right = restore::check_passphrase(&checked, Some(Passphrase::new(PASSPHRASE.into())), false).await.unwrap();
    assert!(matches!(right, KeysChoice::Unlock(k) if k == keys()));
}

#[tokio::test]
async fn a_backup_while_writes_go_on_is_one_moment_of_them() {
    let s = server().await;
    let db = s.db.clone();
    let (stop, stopping) = tokio::sync::watch::channel(false);
    let writer = tokio::spawn(async move {
        let mut n = 0_i64;
        while !*stopping.borrow() {
            let mut tx = db.write().await.unwrap();
            sqlx::query("INSERT INTO job_kinds_paused (kind, since) VALUES (?1, ?2)")
                .bind(format!("kind-{n:06}"))
                .bind(n)
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            n += 1;
            tokio::task::yield_now().await;
        }
        n
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let made = s.backups.back_up(Kind::Manual).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.send_replace(true);
    let written = writer.await.unwrap();

    backups::file::check(&made, true).await.unwrap();
    let mut conn = open(&made).await;
    let (count, highest): (i64, i64) =
        sqlx::query_as("SELECT COUNT(*), COALESCE(MAX(since), -1) FROM job_kinds_paused")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert!(count > 0 && count < written, "some writes before it, some after: {count} of {written}");
    assert_eq!(highest + 1, count, "every write up to its moment, and none after");
}

#[tokio::test]
async fn a_backup_copied_into_place_waits_for_its_keys() {
    let s = server().await;
    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();
    sql(&s.db, "UPDATE server_name SET name = 'Copied' WHERE id = 1").await;
    let made = s.backups.back_up(Kind::Daily).await.unwrap();

    let fresh = tempfile::tempdir().unwrap();
    std::fs::copy(&made, fresh.path().join("bosh.db")).unwrap();
    let Adopted::NeedsKeys(checked) = restore::adopt(fresh.path()).await.unwrap() else { panic!("it waits") };
    assert_eq!(checked.info.server_name.as_deref(), Some("Copied"));
    let wrong = restore::unlock(fresh.path(), &checked, Some(Passphrase::new("the wrong passphrase".into()))).await;
    assert!(matches!(wrong, Err(RestoreError::WrongPassphrase(_))));
    assert!(!fresh.path().join("identity.key").exists(), "nothing written for a wrong one");
    restore::unlock(fresh.path(), &checked, Some(Passphrase::new(PASSPHRASE.into()))).await.unwrap();
    assert_eq!(std::fs::read(fresh.path().join("identity.key")).unwrap(), [5; 32]);
    assert_eq!(std::fs::read(fresh.path().join("secret.key")).unwrap(), [6; 32]);
    assert!(matches!(restore::adopt(fresh.path()).await.unwrap(), Adopted::No), "taken up: a database again");
    let db = Db::open(&fresh.path().join("bosh.db")).await.unwrap();
    assert_eq!(db.schema().await.unwrap(), db::Schema::Current);
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM server_name").fetch_one(db.read()).await.unwrap();
    assert_eq!(name.as_deref(), Some("Copied"));
    let noted: i64 = sqlx::query_scalar("SELECT made FROM restored_backups").fetch_one(db.read()).await.unwrap();
    assert_eq!(noted, checked.info.made, "a backup copied into place is noted as restored too");
    db.close().await;

    // With the keys there, or the choice to go on without: no wait.
    let kept = tempfile::tempdir().unwrap();
    std::fs::copy(&made, kept.path().join("bosh.db")).unwrap();
    std::fs::write(kept.path().join("identity.key"), [1; 32]).unwrap();
    std::fs::write(kept.path().join("secret.key"), [2; 32]).unwrap();
    assert!(matches!(restore::adopt(kept.path()).await.unwrap(), Adopted::Done));
    assert_eq!(std::fs::read(kept.path().join("secret.key")).unwrap(), [2; 32], "its own keys stay");
}

#[tokio::test]
async fn a_restore_backs_up_first_and_is_put_in_place_at_the_next_start() {
    let blob = b"a poster uploaded then".to_vec();
    let hash: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&blob).iter().map(|b| format!("{b:02x}")).collect()
    };
    let s = server_with(Some(keys()), vec![Upload::blob(&hash).unwrap()]).await;
    let blob_path = s.dir.path().join("blobs").join(&hash[..2]).join(&hash);
    std::fs::create_dir_all(blob_path.parent().unwrap()).unwrap();
    std::fs::write(&blob_path, &blob).unwrap();
    sql(&s.db, "UPDATE server_name SET name = 'Then' WHERE id = 1").await;
    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();
    let made = s.backups.back_up(Kind::Daily).await.unwrap();
    sql(&s.db, "UPDATE server_name SET name = 'Now' WHERE id = 1").await;
    // Someone signed in now, whom the restore signs out.
    sql(&s.db, "INSERT INTO accounts (id, name, password_hash, created) VALUES (X'01', 'sam', 'hash', 1)").await;
    sql(
        &s.db,
        "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (X'02', X'01', 'Sam', 1, 1, 1)",
    )
    .await;
    sql(
        &s.db,
        "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used)
         VALUES (X'03', X'0404', X'01', X'02', 1, 7)",
    )
    .await;
    sql(
        &s.db,
        "INSERT INTO ended_sessions (token_hash, reason, created, last_used) VALUES (X'0505', 'server_restored', 2, 3)",
    )
    .await;
    std::fs::remove_file(&blob_path).unwrap();
    s.clock.advance(Duration::from_secs(3600));

    let checked = backups::file::check(&made, true).await.unwrap();
    let keys = restore::check_passphrase(&checked, Some(Passphrase::new(PASSPHRASE.into())), false).await.unwrap();
    let before = s.backups.prepare_restore(&made, &checked, keys, true).await.unwrap().unwrap();
    assert!(before.to_string_lossy().ends_with("-before-restore.backup"));
    let first = backups::file::check(&before, true).await.unwrap();
    assert_eq!(first.info.server_name.as_deref(), Some("Now"), "the present state, kept");
    assert!(s.dir.path().join(restore::READY).join("bosh.db").exists());
    assert!(!blob_path.exists(), "nothing the running server uses changes before the restart");
    s.db.close().await;

    assert!(restore::finish_pending(s.dir.path()).unwrap());
    assert_eq!(std::fs::read(&blob_path).unwrap(), blob, "the uploads are put in place at the next start");
    let db = Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM server_name").fetch_one(db.read()).await.unwrap();
    assert_eq!(name.as_deref(), Some("Then"));
    let tables: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'bosh_backup%'")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(tables, 0, "the backup's own tables are taken out");
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(db.read()).await.unwrap();
    assert_eq!(sessions, 0, "everyone signs in again");
    let ended: Vec<(Vec<u8>, String, i64, i64)> =
        sqlx::query_as("SELECT token_hash, reason, created, last_used FROM ended_sessions ORDER BY token_hash")
            .fetch_all(db.read())
            .await
            .unwrap();
    let why = "server_restored".to_owned();
    assert_eq!(
        ended,
        [(vec![4, 4], why.clone(), 1, 7), (vec![5, 5], why, 2, 3)],
        "their sign-in pages can say why, and those an earlier restore ended still do"
    );
    let noted: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT made, kind FROM restored_backups").fetch_all(db.read()).await.unwrap();
    assert_eq!(noted, [(checked.info.made, Some("daily".to_owned()))], "the restore is noted in it");
    db.close().await;
}

#[tokio::test]
async fn restoring_a_backup_the_rotation_would_remove_still_restores_it() {
    let s = server().await;
    let keep_one = backups::SettingsChange { keep_daily: Some(1), keep_weekly: Some(0), ..Default::default() };
    s.backups.change_settings(keep_one).await.unwrap();
    // Undoing a restore: the state before it is restored, and the backup
    // before this restore takes its place, so it's an ordinary backup of
    // its day, and that day's place is gone.
    sql(&s.db, "UPDATE server_name SET name = 'Then' WHERE id = 1").await;
    let made = s.backups.back_up(Kind::BeforeRestore).await.unwrap();
    s.clock.advance(Duration::from_secs(86_400));
    sql(&s.db, "UPDATE server_name SET name = 'Now' WHERE id = 1").await;
    s.backups.back_up(Kind::Daily).await.unwrap();
    assert!(made.exists(), "kept as the state before the last restore");

    let (_, before) = s.backups.check_and_prepare_restore(&made, None, false, true).await.unwrap();
    assert!(before.unwrap().exists());
    assert!(!made.exists(), "the before-restore backup's rotation took it");
    s.db.close().await;
    assert!(restore::finish_pending(s.dir.path()).unwrap());
    let db = Db::open(&s.dir.path().join("bosh.db")).await.unwrap();
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM server_name").fetch_one(db.read()).await.unwrap();
    assert_eq!(name.as_deref(), Some("Then"), "restored all the same");
    db.close().await;
}

/// Two administrators saving at once keep each other's change: one that
/// waited for the other's reads what it left.
#[tokio::test]
async fn settings_saved_at_once_keep_each_others_change() {
    let s = server().await;
    let mut others = s.db.write().await.unwrap();
    let mine = tokio::spawn({
        let backups = s.backups.clone();
        async move { backups.change_settings(backups::SettingsChange { keep_daily: Some(3), ..Default::default() }).await }
    });
    while s.db.waiting_to_write() < 1 {
        tokio::task::yield_now().await;
    }
    sqlx::query("UPDATE backup_settings SET daily_at = 90, folder = '/backups', keep_weekly = 9 WHERE id = 1")
        .execute(&mut *others)
        .await
        .unwrap();
    others.commit().await.unwrap();
    let answered = mine.await.unwrap().unwrap();
    for settings in [answered, s.backups.settings().await.unwrap()] {
        assert_eq!((settings.daily_at, settings.keep_daily, settings.keep_weekly), (90, 3, 9));
        assert_eq!(settings.folder.as_deref(), Some(std::path::Path::new("/backups")));
    }
}

#[tokio::test]
async fn a_chosen_folder_must_be_there_and_backups_rotate_in_it() {
    let s = server().await;
    let err = s
        .backups
        .change_settings(backups::SettingsChange {
            folder: Some(Some(s.dir.path().join("not-mounted"))),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(err, backups::BackupError::NoFolder(_)), "{err}");
    let relative = backups::SettingsChange { folder: Some(Some("backups".into())), ..Default::default() };
    assert!(matches!(s.backups.change_settings(relative).await, Err(backups::BackupError::Invalid(_))));

    let elsewhere = tempfile::tempdir().unwrap();
    let change = backups::SettingsChange {
        folder: Some(Some(elsewhere.path().to_owned())),
        keep_daily: Some(2),
        keep_weekly: Some(0),
        daily_at: Some(60),
    };
    let settings = s.backups.change_settings(change).await.unwrap();
    assert_eq!((settings.keep_daily, settings.keep_weekly, settings.daily_at), (2, 0, 60));
    for _ in 0..3 {
        s.backups.back_up(Kind::Daily).await.unwrap();
        s.clock.advance(Duration::from_secs(86_400));
    }
    let names: Vec<String> = s.backups.list().await.unwrap().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["bosh-2026-11-20-1106.backup", "bosh-2026-11-19-1106.backup"], "the oldest goes");

    // The folder taken away: the backup fails, and says so.
    let gone = elsewhere.path().to_owned();
    drop(elsewhere);
    assert!(matches!(s.backups.back_up(Kind::Daily).await, Err(backups::BackupError::NoFolder(_))));
    let run = s.backups.runs(1).await.unwrap().remove(0);
    assert!(!run.ok);
    // Kept as a code and what goes in its words, for the client to word.
    let reason = run.reason.unwrap();
    assert_eq!(reason.code, "no_folder");
    assert_eq!(reason.values.get("folder").map(String::as_str), Some(gone.to_string_lossy().as_ref()));
    assert!(run.error.unwrap().contains("isn't there"), "in English, for logs");
}

#[tokio::test]
async fn the_environments_folder_is_used_over_the_one_saved_which_stays() {
    let s = server().await;
    let (saved, set) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let to = |folder: &Path| SettingsChange { folder: Some(Some(folder.to_owned())), ..Default::default() };
    s.backups.change_settings(to(saved.path())).await.unwrap();

    let folder = Some(set.path().to_owned());
    let context = s.backups.context().clone();
    let configured = Backups::new(context, s.db.clone(), s.dir.path(), folder, None, Backups::no_uploads());
    assert!(configured.folder_problem().await.is_none());
    let made = configured.back_up(Kind::Daily).await.unwrap();
    assert_eq!(made.parent(), Some(set.path()));
    for folder in [to(saved.path()), SettingsChange { folder: Some(None), ..Default::default() }] {
        let refused = configured.change_settings(folder).await;
        assert!(matches!(refused, Err(BackupError::FolderConfigured)), "{refused:?}");
    }
    // The rest still changes, and leaves the folder saved alone.
    let keep_two = SettingsChange { keep_daily: Some(2), ..Default::default() };
    let settings = configured.change_settings(keep_two).await.unwrap();
    assert_eq!((settings.keep_daily, settings.folder.as_deref()), (2, Some(set.path())));
    assert_eq!(s.backups.settings().await.unwrap().folder.as_deref(), Some(saved.path()));

    let gone = set.path().to_owned();
    set.close().unwrap();
    assert!(matches!(configured.folder_problem().await, Some(BackupError::NoFolder(_))));
    assert!(matches!(configured.back_up(Kind::Daily).await, Err(BackupError::NoFolder(_))));
    assert!(!gone.exists(), "a share that isn't mounted isn't made");

    let own = Some(s.dir.path().join("backups"));
    let context = s.backups.context().clone();
    let own = Backups::new(context, s.db.clone(), s.dir.path(), own, None, Backups::no_uploads());
    assert!(own.folder_problem().await.is_none(), "the data folder's own is made as it's needed");
    own.back_up(Kind::Daily).await.unwrap();
    std::fs::remove_dir_all(s.dir.path().join("backups")).unwrap();
    std::fs::write(s.dir.path().join("backups"), "").unwrap();
    assert!(own.folder_problem().await.is_some(), "one that's there is checked as any other");
}

#[tokio::test]
async fn the_rotation_keeps_no_damaged_backup_in_place_of_a_good_one() {
    let s = server().await;
    let keep_two = backups::SettingsChange { keep_daily: Some(2), keep_weekly: Some(0), ..Default::default() };
    s.backups.change_settings(keep_two).await.unwrap();
    let oldest = s.backups.back_up(Kind::Daily).await.unwrap();
    s.clock.advance(Duration::from_secs(86_400));
    let damaged = s.backups.back_up(Kind::Daily).await.unwrap();
    // Listed (it reads) before it's damaged inside.
    assert_eq!(s.backups.list().await.unwrap().len(), 2);
    let mut bytes = std::fs::read(&damaged).unwrap();
    for byte in &mut bytes[8192..12288] {
        *byte ^= 0x5a;
    }
    std::fs::write(&damaged, &bytes).unwrap();
    s.clock.advance(Duration::from_secs(86_400));
    s.backups.back_up(Kind::Daily).await.unwrap();
    assert!(oldest.exists(), "the good one keeps its place");
    assert!(damaged.exists(), "the damaged one is left alone");
    let listed = s.backups.list().await.unwrap();
    let left = listed.iter().find(|l| damaged.ends_with(&l.name)).unwrap();
    assert_eq!(left.kept_as, backups::KeptAs::LeftAlone);
}

#[tokio::test]
async fn backups_made_together_rotate_as_one() {
    let s = server().await;
    let keep_one = backups::SettingsChange { keep_daily: Some(1), keep_weekly: Some(0), ..Default::default() };
    s.backups.change_settings(keep_one).await.unwrap();
    let yesterday = s.backups.back_up(Kind::Daily).await.unwrap();
    s.clock.advance(Duration::from_secs(86_400));
    // Each checks the folder unlocked, then removes with the lock held: a
    // rotation that finds a newer backup made leaves the folder to its.
    let (daily, manual) = tokio::join!(s.backups.back_up(Kind::Daily), s.backups.back_up(Kind::Manual));
    let (daily, manual) = (daily.unwrap(), manual.unwrap());
    assert!(!yesterday.exists(), "yesterday's place went to today's");
    assert!(daily.exists(), "Back up now never removes the daily backup");
    let listed = s.backups.list().await.unwrap();
    let daily_kept = listed.iter().find(|l| daily.ends_with(&l.name)).map(|l| l.kept_as);
    assert_eq!(daily_kept, Some(backups::KeptAs::Daily), "{listed:?}");
    // Made last, Back up now's is kept apart; made first, the daily one's
    // rotation took it. Never both rotations, never neither.
    assert_eq!(listed.len(), if manual.exists() { 2 } else { 1 }, "{listed:?}");
}

/// The restore stages told since `changes` began, with what each said of
/// the keys.
fn restore_stages(
    changes: &mut tokio::sync::broadcast::Receiver<backups::Change>,
) -> Vec<(&'static str, Option<bool>)> {
    let mut told = Vec::new();
    while let Ok(change) = changes.try_recv() {
        if let backups::Change::Restore(restoring) = change {
            told.push((restoring.stage.as_str(), restoring.keys));
        }
    }
    told
}

#[tokio::test]
async fn a_restore_tells_each_stage_it_reaches() {
    let s = server().await;
    s.backups.set_passphrase(Passphrase::new(PASSPHRASE.into())).await.unwrap();
    let made = s.backups.back_up(Kind::Daily).await.unwrap();
    assert_eq!(s.backups.restoring(), None);

    let mut changes = s.backups.changes();
    let wrong = Some(Passphrase::new("not the passphrase".into()));
    let refused = s.backups.check_and_prepare_restore(&made, wrong, false, true).await;
    assert!(matches!(refused, Err(RestoreError::WrongPassphrase(_))));
    assert_eq!(restore_stages(&mut changes), [("checking", None), ("unlocking", Some(true)), ("failed", None)]);
    assert_eq!(s.backups.restoring(), None, "stopped part-way, with nothing changed");

    let right = Some(Passphrase::new(PASSPHRASE.into()));
    s.backups.check_and_prepare_restore(&made, right, false, true).await.unwrap();
    // Whether it puts the keys in place is said from the unlocking on, for
    // a screen that opens part-way.
    assert_eq!(
        restore_stages(&mut changes),
        [
            ("checking", None),
            ("unlocking", Some(true)),
            ("copying", Some(true)),
            ("backing_up", Some(true)),
            ("ready", Some(true))
        ]
    );
    let ready = backups::Restoring { stage: backups::RestoreStage::Ready, keys: Some(true) };
    assert_eq!(s.backups.restoring(), Some(ready), "until the restart");

    // Another that fails meanwhile: the one ready still happens, and says
    // so, with its keys.
    let wrong = Some(Passphrase::new("not the passphrase".into()));
    assert!(s.backups.check_and_prepare_restore(&made, wrong, false, true).await.is_err());
    assert_eq!(
        restore_stages(&mut changes),
        [("checking", None), ("unlocking", Some(true)), ("failed", None), ("ready", Some(true))]
    );
    assert_eq!(s.backups.restoring(), Some(ready));

    // Without keys to open, and without backing up first (a new server's).
    let other = server().await;
    let made = other.backups.back_up(Kind::Daily).await.unwrap();
    let mut changes = other.backups.changes();
    other.backups.check_and_prepare_restore(&made, None, false, false).await.unwrap();
    assert_eq!(restore_stages(&mut changes), [("checking", None), ("copying", Some(false)), ("ready", Some(false))]);
}

#[tokio::test]
async fn many_asked_for_backups_never_make_the_daily_one_due_again() {
    let s = server().await;
    s.backups.back_up(Kind::Daily).await.unwrap();
    assert!(!s.backups.daily_due().await.unwrap());
    for _ in 0..60 {
        s.clock.advance(Duration::from_secs(60));
        s.backups.back_up(Kind::Manual).await.unwrap();
    }
    assert_eq!(s.backups.runs(100).await.unwrap().len(), 51, "the newest 50, and the last daily one");
    assert!(!s.backups.daily_due().await.unwrap(), "the last daily run is kept");
}

#[tokio::test]
async fn an_upload_that_cant_be_read_is_said_as_one() {
    let hash = "ab".repeat(32);
    let s = server_with(Some(keys()), vec![Upload::blob(&hash).unwrap()]).await;
    // A folder where the upload's file should be: there, and unreadable.
    let upload = s.dir.path().join("blobs").join(&hash[..2]).join(&hash);
    std::fs::create_dir_all(&upload).unwrap();
    let err = s.backups.back_up(Kind::Manual).await.unwrap_err();
    let reason = err.reason();
    assert_eq!(reason.code, "upload_unreadable", "{err}");
    assert_eq!(reason.values["path"], upload.display().to_string());
    assert!(reason.values.contains_key("said"));
}
