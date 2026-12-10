//! Profiles' limits (crates/db/migrations) as an older server's database
//! meets its steps: the three download permissions given to every
//! profile, the main profile's all of them.

#![allow(clippy::unwrap_used)]

const STEP: i64 = 20_270_220_000_000;

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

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

#[tokio::test]
async fn the_old_switch_maps_to_the_safer_side_and_only_the_main_profile_sends_and_manages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
        .bind(id(1))
        .execute(&pool)
        .await
        .unwrap();
    // The main profile and one other had downloads off, as an older
    // server's default; another had them on; another never said.
    let stored = [
        (2, 1, r#"{"downloads":false,"streams":2}"#),
        (3, 0, r#"{"downloads":false,"streams":2}"#),
        (4, 0, r#"{"downloads":true,"streams":2}"#),
        (5, 0, r#"{"streams":2}"#),
    ];
    for (profile, main, limits) in stored {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'p', 3, ?3, 0)")
            .bind(id(profile))
            .bind(id(1))
            .bind(main)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profile_limits (profile_id, limits, updated) VALUES (?1, ?2, 0)")
            .bind(id(profile))
            .bind(limits)
            .execute(&pool)
            .await
            .unwrap();
    }
    pool.close().await;

    let db = db::Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    // What each says: downloads, chosen devices, sends, manages, streams.
    type Said = (i64, Option<String>, i64, i64, i64);
    let read = |profile: u8| {
        let db = db.clone();
        async move {
            sqlx::query_as::<_, Said>(
                "SELECT json_extract(limits, '$.downloads'), json_extract(limits, '$.download_devices'),
                        json_extract(limits, '$.send_downloads'), json_extract(limits, '$.manage_downloads'),
                        json_extract(limits, '$.streams')
                 FROM profile_limits WHERE profile_id = ?1",
            )
            .bind(id(profile))
            .fetch_one(db.read())
            .await
            .unwrap()
        }
    };
    assert_eq!(read(2).await, (1, None, 1, 1, 2), "the main profile: all of them");
    assert_eq!(read(3).await, (0, None, 0, 0, 2), "off stays off: nothing switches on by itself");
    assert_eq!(read(4).await, (1, None, 0, 0, 2), "on: any device, neither sending nor managing");
    assert_eq!(read(5).await, (0, None, 0, 0, 2), "unset: the old default, off");
}
