//! Playback's schema (crates/db/migrations) as an older server's database
//! meets its steps: the dashboard's minutes kept, their processor and
//! memory now optional, and when counting what was sent began; and which
//! downloads hold something on the server.

#![allow(clippy::unwrap_used)]

const STEP: i64 = 20_270_151_000_000;

/// A database migrated to just before [`STEP`], at `path`.
async fn before(path: &std::path::Path) -> sqlx::SqlitePool {
    let mut migrator =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(migrator.migrations.iter().any(|m| m.version == STEP));
    migrator.migrations = migrator.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    migrator.run(&pool).await.unwrap();
    pool
}

/// A minute as an older server kept it: sent `None` before it counted.
async fn minute(pool: &sqlx::SqlitePool, minute: i64, sent: Option<i64>) {
    sqlx::query(
        "INSERT INTO server_minutes (minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh, streams,
             video, hardware, sent_home, sent_away)
         VALUES (?1, 12.5, 3.0, 10, 20, 5, 1, 0, 0, ?2, ?2)",
    )
    .bind(minute)
    .bind(sent)
    .execute(pool)
    .await
    .unwrap();
}

async fn migrate(path: &std::path::Path) -> db::Db {
    let db = db::Db::open(path).await.unwrap();
    db.migrate().await.unwrap();
    db
}

#[tokio::test]
async fn minutes_are_kept_and_counting_began_at_the_first_counted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    minute(&pool, 60_000, None).await;
    minute(&pool, 120_000, Some(500)).await;
    minute(&pool, 180_000, Some(700)).await;
    pool.close().await;
    let db = migrate(&path).await;
    let kept: Vec<(i64, Option<f64>, Option<i64>)> =
        sqlx::query_as("SELECT minute, cpu_computer, sent_home FROM server_minutes ORDER BY minute")
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(kept, [(60_000, Some(12.5), None), (120_000, Some(12.5), Some(500)), (180_000, Some(12.5), Some(700))]);
    let since: Option<i64> =
        sqlx::query_scalar("SELECT since FROM server_sent_since").fetch_optional(db.read()).await.unwrap();
    assert_eq!(since, Some(120_000));
    // A minute without the processor read can be kept now.
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO server_minutes (minute, streams, video, hardware, sent_home, sent_away) VALUES (240000, 0, 0, 0, 9, 1)",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    db.close().await;
}

#[tokio::test]
async fn where_every_minute_was_counted_nothing_says_when_counting_began() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    minute(&pool, 120_000, Some(500)).await;
    pool.close().await;
    let db = migrate(&path).await;
    let since: Option<i64> =
        sqlx::query_scalar("SELECT since FROM server_sent_since").fetch_optional(db.read()).await.unwrap();
    assert_eq!(since, None);
    db.close().await;
}

#[tokio::test]
async fn where_none_was_counted_counting_begins_now() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    minute(&pool, 60_000, None).await;
    pool.close().await;
    let db = migrate(&path).await;
    let since: i64 = sqlx::query_scalar("SELECT since FROM server_sent_since").fetch_one(db.read()).await.unwrap();
    // This minute's start: well after the minute kept, and on a minute.
    assert!(since > 1_700_000_000_000 && since % 60_000 == 0, "{since}");
    db.close().await;
}

#[tokio::test]
async fn a_download_holds_something_on_the_server_until_its_on_its_device_or_ended() {
    let dir = tempfile::tempdir().unwrap();
    let db = migrate(&dir.path().join("bosh.db")).await;
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (x'01', 'sam', 0)").execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (x'02', x'01', 'sam', 3, 1, 0)",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let states = ["queued", "converting", "ready", "collecting", "on_device", "waiting", "failed"];
    for (n, state) in states.into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO downloads (id, account_id, profile_id, work_id, copy_id, size, audio, burned, state, asked)
             VALUES (?1, x'01', x'02', x'03', x'04', '720p', 1, -1, ?2, 0)",
        )
        .bind(vec![u8::try_from(n).unwrap()])
        .bind(state)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let held: Vec<String> =
        sqlx::query_scalar("SELECT state FROM downloads WHERE holds ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(held, ["queued", "converting", "ready", "collecting", "waiting"]);
}
