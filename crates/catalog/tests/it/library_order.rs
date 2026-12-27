//! Library pages use the current keys even when the cursor's work changes.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, Catalog, LibraryOrder, LibraryPlace, Rule, WorksFilter};
use context::{Context, ManualClock, SeededRandom};
use jobs::CpuPool;
use uuid::Uuid;

const MOVIES: Uuid = Uuid::nil();
const PROFILE: Uuid = Uuid::from_u128(100);
const TITLES: [&str; 9] = ["écho", "echo", "e\u{301}cho", "9 lives", "東京", "!bang", "ø", "alpha", "zulu"];

async fn movies(db: &db::Db) -> Catalog {
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
         VALUES (zeroblob(16), 'Movies', 'movies', 0, 'en', 'US', 0, 0)",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (i, title) in TITLES.iter().enumerate() {
        let id = Uuid::from_u128(i as u128 + 1);
        sqlx::query(
            "INSERT INTO works(id, kind, root_id, language, title, sort_title, year, date, min_age,
                               audience_rating, critic_rating, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?2, ?3, ?4, ?5, ?6, ?7, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .bind([Some(2000), None, Some(1999)][i % 3])
        .bind((i % 3 == 0).then_some("2000-06-01"))
        .bind([Some(10), None, Some(18)][i % 3])
        .bind((i % 2 == 0).then_some(7.5))
        .bind((i % 2 == 1).then_some(8.5))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works(library_id, work_id, root_id, kind, copies, reachable)
             VALUES (zeroblob(16), ?1, ?1, 'movie', 1, 1)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO work_tags(work_id, kind, value) VALUES (?1, 'genre', 'All')")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone())
}

#[tokio::test]
async fn each_cursor_matches_a_fresh_read_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("library.db")).await;
    let catalog = movies(&db).await;
    let cpu = CpuPool::new(1);
    let limited = Access::new(None, vec![Rule { age: Some(13), unrated: true, ..Rule::default() }]);
    // Every movie has this genre. A filtered request always reads the whole
    // set again, even if an unfiltered page is already in memory.
    let fresh = WorksFilter { genre: Some("All".into()), ..WorksFilter::default() };
    let all = WorksFilter::default();
    for sort in ["title", "year", "released", "audience_rating", "critic_rating", "content_rating"] {
        for descending in [false, true] {
            let order = LibraryOrder::named(sort, descending, PROFILE).unwrap();
            for access in [&Access::everything(), &limited] {
                let read = |filter, order, place, limit| {
                    catalog.library_window(&cpu, access, MOVIES, filter, order, (place, limit))
                };
                let full = read(&fresh, order.with_stops(), LibraryPlace::Start, 100).await.unwrap();
                let first = read(&all, order, LibraryPlace::Start, 2).await.unwrap();
                assert_eq!(first.rows, full.rows[..2]);
                assert_eq!(first.total, if access.is_everything() { 9 } else { 6 });
                assert!(first.stops.is_none());
                for (i, key) in full.rows.iter().enumerate() {
                    for before in [false, true] {
                        let (place, start, end) = if before {
                            (LibraryPlace::Before(key.clone()), i.saturating_sub(2), i)
                        } else {
                            (LibraryPlace::After(key.clone()), i + 1, (i + 3).min(full.total))
                        };
                        let page = read(&all, order.with_stops(), place, 2).await.unwrap();
                        assert_eq!((page.start, page.total), (start, full.total));
                        assert_eq!(page.rows, full.rows[start..end], "{sort} {descending} at {i}");
                        assert_eq!(page.stops, full.stops);
                    }
                }
                for from in ["#", "E", "M", "1999", "2000-06-01", "2050"] {
                    if let Some(place) = order.from(from) {
                        let page = read(&all, order, place, 2).await.unwrap();
                        let expected = read(&fresh, order, order.from(from).unwrap(), 2).await.unwrap();
                        assert_eq!((page.start, page.rows), (expected.start, expected.rows));
                    }
                }
            }
        }
    }
    db.close().await;
}

#[tokio::test]
async fn the_same_profile_can_lose_access_and_cursor_rows_can_move_or_leave() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("library.db")).await;
    let catalog = movies(&db).await;
    let cpu = CpuPool::new(1);
    let filter = WorksFilter::default();
    let order = LibraryOrder::named("title", false, PROFILE).unwrap().with_stops();
    let read = async |access: &Access, library, place| {
        catalog.library_window(&cpu, access, library, &filter, order, (place, 20)).await.unwrap()
    };
    let access = Access::everything();
    let full = read(&access, MOVIES, LibraryPlace::Start).await;
    let ids = |rows: &[catalog::WorksAfter]| rows.iter().map(|r| r.id.as_u128()).collect::<Vec<_>>();
    assert_eq!(ids(&full.rows), [6, 4, 7, 5, 8, 1, 2, 3, 9]);
    assert_eq!(read(&access, Uuid::from_u128(999), LibraryPlace::Start).await.total, 0);
    assert_eq!(read(&access, MOVIES, LibraryPlace::Start).await.total, 9);
    assert_eq!(read(&Access::nothing(), MOVIES, LibraryPlace::Start).await.total, 0);
    let rule = Rule { hidden: vec!["Hidden".into()], ..Rule::default() };
    let limited = Access::new(None, vec![rule]);
    let cursor = full.rows[6].clone();
    assert_eq!(read(&limited, MOVIES, LibraryPlace::After(cursor.clone())).await.total, 9);
    // Direct edits don't bump catalog_seq. The committed change itself
    // must invalidate both the page and the counts.
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE works SET sort_title = 'yesterday' WHERE id = ?1")
        .bind(cursor.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO work_tags(work_id, kind, value) VALUES (?1, 'label', 'Hidden')")
        .bind(Uuid::from_u128(3))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after = read(&limited, MOVIES, LibraryPlace::After(cursor.clone())).await;
    assert_eq!((after.start, after.total), (6, 8));
    assert_eq!(ids(&after.rows), [2, 9]);
    assert_eq!(after.stops.unwrap()[5], ("E".to_owned(), 1));
    let mut tx = db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(cursor.id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let before = read(&limited, MOVIES, LibraryPlace::Before(cursor.clone())).await;
    assert_eq!((before.start, before.total), (0, 7));
    assert_eq!(ids(&before.rows), [6, 4, 7, 5, 8, 1]);
    let after = read(&limited, MOVIES, LibraryPlace::After(cursor)).await;
    assert_eq!(ids(&after.rows), [9]);
    db.close().await;
}
