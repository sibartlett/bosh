//! Live TV's schema (crates/db/migrations): recordings follow works the
//! catalog removes, and guides are read again once names are compared otherwise.

#![allow(clippy::unwrap_used)]

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

#[tokio::test]
async fn a_recording_follows_its_copy_when_its_work_goes() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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

/// Only the guides with other names in other scripts, and with nothing else
/// of them changed.
#[tokio::test]
async fn guides_whose_names_are_compared_otherwise_are_due_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut tx = db.write().await.unwrap();
    // No connections behind them: the guides alone are looked at.
    sqlx::query("PRAGMA defer_foreign_keys = ON").execute(&mut *tx).await.unwrap();
    for (n, read, name, keys) in [
        (1, Some(50_000_000), "BBC One", r#"["bbc1"]"#),
        (2, Some(50_000_000), "Harry", r#"["ハリー"]"#),
        (3, None, "ハリー", "[]"),
        // Its other name, "バリー", had the same key.
        (4, Some(50_000_000), "ハリー", "[]"),
    ] {
        sqlx::query("INSERT INTO live_guides (connection_id, position, refreshed) VALUES (?1, ?2, ?3)")
            .bind(id(n))
            .bind(n)
            .bind(read)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO live_guide_channels (guide, channel, name, match_key, other_keys) VALUES (?1, 'a', ?2, '', ?3)",
        )
        .bind(id(n))
        .bind(name)
        .bind(keys)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::raw_sql(include_str!("../../migrations/20270711000000_live_guide_names.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    let read: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT refreshed FROM live_guides ORDER BY position").fetch_all(&mut *tx).await.unwrap();
    let due = Some(50_000_000 - 12 * 3_600_000);
    assert_eq!(read, [Some(50_000_000), due, None, due]);
}
