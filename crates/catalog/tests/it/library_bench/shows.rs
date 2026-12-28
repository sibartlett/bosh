//! Shared by the catalog and API library benchmarks.

use uuid::Uuid;

// One season and two aired episodes suffice to distinguish all three
// watch states. Give seven shows the same title so a page cuts through ties.
pub async fn seed(db: &db::Db, library: Uuid, titles: u32, full: Uuid, limited: Uuid) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "CREATE TEMP TABLE shows AS
         WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n < ?1)
         SELECT n, unhex(printf('%032x', n*4)) AS show, unhex(printf('%032x', n*4+1)) AS season,
                char(65 + (n/7)%26) || printf('%05d', n/7) AS title,
                CASE WHEN n%5 = 0 THEN 18 ELSE 10 END AS age FROM numbers",
    )
    .bind(titles)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::raw_sql(
        r#"INSERT INTO works(id, kind, parent_id, root_id, language, title, sort_title, "index", date, min_age, origin, seq)
           SELECT show, 'show', NULL, show, 'en', title, title, NULL, NULL, age, 'provider', n FROM shows
           UNION ALL
           SELECT season, 'season', show, show, 'en', 'Season', 'Season', 1, NULL, age, 'provider', n FROM shows
           UNION ALL
           SELECT unhex(printf('%032x', n*4+1+e)), 'episode', season, show, 'en', 'Episode', 'Episode',
                  e, '2024-01-01', age, 'provider', n FROM shows CROSS JOIN (SELECT 1 e UNION ALL SELECT 2);
           INSERT INTO copies(id, work_id, added, origin, seq)
           SELECT id, id, 0, 'scanned', seq FROM works WHERE kind = 'episode';
           DROP TABLE temp.shows;"#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_works(library_id, work_id, parent_id, root_id, kind, copies, reachable)
         SELECT ?1, id, parent_id, root_id, kind, 1, 1 FROM works",
    )
    .bind(library)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO work_states(profile_id, work_id, watched, times_watched, seq)
           SELECT p.id, w.id, 1, 1, 0 FROM works w CROSS JOIN profiles p
           WHERE p.id IN (?1, ?2) AND w.kind = 'episode' AND w."index" <= (w.seq + 1 - p.main) % 3"#,
    )
    .bind(full)
    .bind(limited)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    db.gather_statistics().await.unwrap();
}
