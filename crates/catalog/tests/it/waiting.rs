//! Needs a match, including choices that reach beyond a page.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Instant;

use catalog::{Catalog, WaitingList};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

fn id(n: i64) -> Uuid {
    Uuid::from_u128(n.try_into().unwrap())
}

// Movies come in pairs in one folder. Other movies have
// copies in the same location but no match attempt.
async fn seed(db: &db::Db, waiting: i64, others: i64, missing: bool) -> Catalog {
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "CREATE TEMP TABLE movies AS
         WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n < ?1 + ?3)
         SELECT n, unhex(printf('%032x', n)) AS id, 'Movie ' || ((n+1)/2) AS title,
                n <= ?1 AS waiting, CASE WHEN ?2 AND n > ?1 THEN 1 END AS missing FROM numbers",
    )
    .bind(waiting)
    .bind(missing)
    .bind(others)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::raw_sql(
        r#"INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
           VALUES (zeroblob(16), 'Films', 'movies', 0, 'en', 'US', 0, 0);
           INSERT INTO locations(id, library_id, connection_id, root, position)
           VALUES (zeroblob(16), zeroblob(16), zeroblob(16), '/films', 0);
           INSERT INTO works(id, kind, root_id, language, title, sort_title, origin, revision, seq)
           SELECT id, 'movie', id, 'en', title, title, CASE WHEN waiting THEN 'unidentified' ELSE 'provider' END,
                  n, n FROM movies;
           INSERT INTO library_works(library_id, work_id, root_id, kind, copies, reachable, added)
           SELECT zeroblob(16), id, id, 'movie', 1, 1, n/7 FROM movies WHERE missing IS NULL;
           INSERT INTO files(id, location_id, path, size, change_seq, added, missing_since)
           SELECT id, zeroblob(16), 'all/' || n || '.mkv', 1000, n, n, missing FROM movies;
           INSERT INTO copies(id, work_id, added, origin, seq)
           SELECT id, id, n, 'scanned', n FROM movies;
           INSERT INTO copy_parts(copy_id, position, file_id) SELECT id, 0, id FROM movies;
           INSERT INTO match_attempts(work_id, tried, provider, candidates)
           SELECT id, n, 'tmdb', json_array(json_object('id', CAST(n AS TEXT), 'title', title, 'score', 80),
                                            json_object('id', '0', 'title', 'Other', 'score', 60))
           FROM movies WHERE waiting;
           INSERT INTO work_ids(work_id, kind, provider, value)
           SELECT id, 'movie', 'imdb', 'tt' || n FROM movies WHERE waiting;
           DROP TABLE temp.movies;"#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    db.gather_statistics().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(7)));
    Catalog::new(context, db.clone())
}

fn check(page: &WaitingList, total: i64, start: i64, limit: usize) {
    assert_eq!(page.total, total as usize);
    assert_eq!(page.items.len(), limit.min(start as usize));
    let last = start - page.items.len() as i64 + 1;
    assert_eq!(page.next, (last > 1).then(|| (last / 7, id(last))));
    for (item, n) in page.items.iter().zip((1..=start).rev()) {
        assert_eq!(item.work.id, id(n));
        assert_eq!(item.work.added, n / 7);
        assert_eq!(item.work.ids, [("imdb".into(), format!("tt{n}"))]);
        assert_eq!(item.files, 1);
        assert_eq!(item.path, format!("all/{n}.mkv"));
        assert_eq!(item.candidates.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [n.to_string(), "0".into()]);
        let other = if n % 2 == 0 { n - 1 } else { n + 1 };
        assert_eq!(item.alike, [(id(other), other)]);
    }
}

#[tokio::test]
#[ignore = "times synthetic queues, see bench-results"]
#[allow(clippy::disallowed_methods, reason = "the benchmark measures elapsed time")]
async fn time_waiting() {
    for total in [16, 10_000] {
        for missing in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = db::migrated(&dir.path().join("waiting.db")).await;
            let catalog = seed(&db, total, 10_000, missing).await;
            for (start, limit) in [(total, 1), (total, 50), (total / 2, 200), (total, 0)] {
                let after = (start < total).then(|| ((start + 1) / 7, id(start + 1)));
                let mut samples = Vec::new();
                for _ in 0..6 {
                    let begin = Instant::now();
                    let elapsed = if limit == 0 {
                        let others = catalog.waiting_alike(id(total)).await.unwrap();
                        let elapsed = begin.elapsed();
                        assert_eq!(others, [(id(total - 1), total - 1)]);
                        elapsed
                    } else {
                        let page = catalog.waiting_works_after(None, after, limit).await.unwrap();
                        let elapsed = begin.elapsed();
                        check(&page, total, start, limit);
                        elapsed
                    };
                    samples.push(elapsed.as_micros());
                }
                samples.remove(0);
                samples.sort_unstable();
                println!("waiting={total} missing={missing} limit={limit} us={samples:?}");
            }
            db.close().await;
        }
    }
}

#[tokio::test]
async fn tied_pages_keep_candidates_ids_and_choices_outside_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("waiting.db")).await;
    let catalog = seed(&db, 16, 0, false).await;
    let mut after = None;
    for start in (1..=16).rev().step_by(3) {
        let page = catalog.waiting_works_after(None, after, 3).await.unwrap();
        check(&page, 16, start, 3);
        after = page.next;
    }
    let end = catalog.waiting_works_after(None, Some((0, id(1))), 3).await.unwrap();
    assert_eq!(end, WaitingList { total: 16, ..WaitingList::default() });
    db.close().await;
}

async fn change(db: &db::Db, sql: &'static str) {
    let mut tx = db.write().await.unwrap();
    sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn one_gone_part_hides_the_copy_unless_held() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("waiting.db")).await;
    let catalog = seed(&db, 2, 0, false).await;
    change(
        &db,
        r#"INSERT INTO files(id, location_id, path, size, change_seq, added, missing_since)
       VALUES (zeroblob(16), zeroblob(16), 'all/disc2.mkv', 1, 0, 0, 1);
       INSERT INTO copy_parts(copy_id, position, file_id)
       SELECT id, 1, zeroblob(16) FROM copies WHERE seq = 1;"#,
    )
    .await;
    assert!(catalog.waiting_work(id(1)).await.unwrap().is_none());
    assert!(catalog.waiting_alike(id(2)).await.unwrap().is_empty());
    // Keep the old cursor and total even when the selected work has no
    // visible file. The page isn't filled from the next one.
    let first = catalog.waiting_works_after(None, None, 1).await.unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(first.next, Some((0, id(2))));
    assert!(first.items[0].alike.is_empty());
    let last = catalog.waiting_works_after(None, first.next, 1).await.unwrap();
    assert!(last.items.is_empty());
    assert!(last.next.is_none());

    for sql in [
        "UPDATE locations SET holding = 1",
        "UPDATE locations SET holding = 0;
         INSERT INTO location_drives(id, location_id, path, present) VALUES (zeroblob(16), zeroblob(16), 'all', 0);
         UPDATE files SET drive_id = zeroblob(16) WHERE missing_since IS NOT NULL",
    ] {
        change(&db, sql).await;
        let page = catalog.waiting_works(None).await.unwrap();
        assert_eq!(page.items[1].path, "all/1.mkv");
        assert_eq!(page.items[1].files, 2);
        assert_eq!(page.items[0].alike, [(id(1), 1)]);
        assert_eq!(catalog.waiting_alike(id(2)).await.unwrap(), page.items[0].alike);
    }
    db.close().await;
}

#[tokio::test]
async fn a_page_uses_the_latest_library_or_the_one_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("waiting.db")).await;
    let catalog = seed(&db, 2, 0, false).await;
    change(
        &db,
        r#"INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
       SELECT id, 'More', 'movies', 1, 'en', 'US', 0, 0 FROM works WHERE seq = 1;
       INSERT INTO locations(id, library_id, connection_id, root, position)
       SELECT id, id, id, '/films', 0 FROM works WHERE seq = 1;
       INSERT INTO files(id, location_id, path, size, change_seq, added)
       SELECT zeroblob(16), id, 'all/new.mkv', 1, 0, 0 FROM works WHERE seq = 1;
       INSERT INTO copies(id, work_id, added, origin, seq)
       SELECT zeroblob(16), id, 9, 'scanned', 9 FROM works WHERE seq = 2;
       INSERT INTO copy_parts(copy_id, position, file_id) VALUES (zeroblob(16), 0, zeroblob(16));
       INSERT INTO library_works(library_id, work_id, root_id, kind, copies, added)
       SELECT l.id, w.id, w.id, 'movie', 1, 9 FROM libraries l CROSS JOIN works w WHERE l.name = 'More' AND w.seq = 2;
       UPDATE works SET title = 'Móvie-1!' WHERE seq = 1;
       INSERT INTO work_ids(work_id, kind, provider, value) SELECT id, 'movie', 'abc', 'z' FROM works WHERE seq = 2;"#,
    )
    .await;
    let all = catalog.waiting_works(None).await.unwrap();
    assert_eq!(all.total, 2);
    let latest = &all.items[0];
    assert_eq!(latest.library, id(1));
    assert_eq!(latest.path, "all/new.mkv");
    assert_eq!(latest.files, 1);
    assert_eq!(latest.work.ids, [("abc".into(), "z".into()), ("imdb".into(), "tt2".into())]);
    assert!(latest.alike.is_empty());
    assert_eq!(catalog.waiting_work(id(2)).await.unwrap().as_ref(), Some(latest));
    assert!(catalog.waiting_alike(id(2)).await.unwrap().is_empty());
    assert_eq!(catalog.waiting_alike(id(1)).await.unwrap(), [(id(2), 2)]);
    let films = catalog.waiting_works(Some(Uuid::nil())).await.unwrap();
    assert_eq!(films.items[0].path, "all/2.mkv");
    assert_eq!(films.items[0].files, 1);
    assert_eq!(films.items[0].alike, [(id(1), 1)]);
    // One library now has two copies. Its index order differs from the
    // order by library ID. With equal arrival times keep the library the
    // single-work read chose with these statistics, including for bulk.
    change(
        &db,
        r#"INSERT INTO files(id, location_id, path, size, change_seq, added)
           VALUES (unhex(printf('%032x',3)), zeroblob(16), 'all/other.mkv', 1, 0, 4);
           INSERT INTO copies(id, work_id, added, origin, seq)
           SELECT unhex(printf('%032x',3)), id, 4, 'scanned', 4 FROM works WHERE seq = 2;
           INSERT INTO copy_parts(copy_id, position, file_id) SELECT id, 0, id FROM copies WHERE seq = 4;
           UPDATE library_works SET added = NULL;
           UPDATE library_works SET copies = 2 WHERE library_id = zeroblob(16) AND work_id = unhex(printf('%032x',2));"#,
    )
    .await;
    // The old lookup orders by arrival only. Use it as the reference
    // so the test works with different SQLite query plans.
    let work = id(2);
    let library = None::<Uuid>;
    let original = sqlx::query!(
        r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64",
                  lw.library_id AS "library!: Uuid", l.name AS library_name, a.tried, a.provider, a.candidates
           FROM match_attempts a JOIN works w ON w.id = a.work_id
           JOIN library_works lw ON lw.work_id = w.id JOIN libraries l ON l.id = lw.library_id
           WHERE w.origin = 'unidentified' AND lw.copies > 0 AND w.id = ?1 AND (?2 IS NULL OR lw.library_id = ?2)
           ORDER BY COALESCE(lw.added, 0) DESC LIMIT 1"#,
        work,
        library
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    let tied = catalog.waiting_works(None).await.unwrap();
    assert_eq!(tied.items[0].library, original.library);
    let expected = if original.library.is_nil() { vec![(id(1), 1)] } else { vec![] };
    assert_eq!(tied.items[0].alike, expected);
    assert_eq!(catalog.waiting_alike(work).await.unwrap(), expected);
    let films = catalog.waiting_works(Some(Uuid::nil())).await.unwrap();
    assert_eq!(films.items[0].files, 2);
    assert_eq!(films.items[0].path, "all/2.mkv");
    change(&db, "UPDATE works SET year = 2000 WHERE seq = 1").await;
    assert!(catalog.waiting_works(Some(Uuid::nil())).await.unwrap().items[0].alike.is_empty());
    db.close().await;
}
