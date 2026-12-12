//! Playback's schema (crates/db/migrations): which downloads hold
//! something on the server.

#![allow(clippy::unwrap_used)]

async fn migrate(path: &std::path::Path) -> db::Db {
    let db = db::Db::open(path).await.unwrap();
    db.migrate().await.unwrap();
    db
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
