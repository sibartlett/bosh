//! Live TV's schema (crates/db/migrations): recordings follow works the
//! catalog removes.

#![allow(clippy::unwrap_used)]

use db::Db;

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

#[tokio::test]
async fn a_recording_follows_its_copy_when_its_work_goes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (sql, ids) in [
        ("INSERT INTO accounts (id, name, created) VALUES (?1, 'a', 0)", &[1][..]),
        ("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?1, 'p', 1, 1, 0)", &[1]),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', 'provider', 1)",
            &[30],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', 'provider', 1)",
            &[31],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Other', 'Other', 'provider', 1)",
            &[32],
        ),
        ("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'recorded', 0, 1)", &[40, 30]),
    ] {
        let mut query = sqlx::query(sql);
        for n in ids {
            query = query.bind(id(*n));
        }
        query.execute(&mut *tx).await.unwrap();
    }
    for (n, work, copy) in [(20u8, 30u8, Some(40u8)), (21, 32, None)] {
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, work_id, copy_id, channel_id,
                 channel_name, program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, 'm:heat:', ?4, ?5, ?3, 'One', 0, 1, 0, 1, 'Heat', 'recorded', 0)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(2))
        .bind(id(work))
        .bind(copy.map(id))
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // A merge: the copy moves, then the work goes. A prune: it goes.
    sqlx::query("UPDATE copies SET work_id = ?2 WHERE work_id = ?1")
        .bind(id(30))
        .bind(id(31))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(id(30)).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(id(32)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let works: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT work_id FROM live_recordings ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(works, [Some(id(31)), None]);
    db.close().await;
}
