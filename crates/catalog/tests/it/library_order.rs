//! Library pages use the current keys even when the cursor's work changes.

#![allow(clippy::unwrap_used)]

use catalog::{Access, LibraryOrder, LibraryPlace, Rule, WorksFilter};
use jobs::CpuPool;
use uuid::Uuid;

use crate::tmdb_lists::{ALEX, Fixture, LIBRARY as MOVIES, OTHER, fixture};

const TITLES: [&str; 9] = ["écho", "echo", "e\u{301}cho", "9 lives", "東京", "!bang", "ø", "alpha", "zulu"];

async fn movies() -> Fixture {
    let f = fixture().await;
    let mut tx = f.db.write().await.unwrap();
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
             VALUES (?2, ?1, ?1, 'movie', 1, 1)",
        )
        .bind(id)
        .bind(MOVIES)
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
    f
}

#[tokio::test]
async fn raw_title_cursor_keeps_accents_and_breaks_ties_by_id() {
    let f = movies().await;
    f.exec("UPDATE works SET sort_title = 'echo' WHERE title = 'zulu'", &[]).await;
    let all = Access::everything();
    let filter = WorksFilter { genre: Some("All".into()), ..WorksFilter::default() };
    let read = |after| f.catalog.library_works_filtered(&all, MOVIES, after, 4, &filter);
    let first = read(None).await.unwrap();
    assert_eq!(first.total, 9);
    assert_eq!(first.next, Some(("echo".to_owned(), Uuid::from_u128(2))));
    let second = read(first.next).await.unwrap();
    let last = read(second.next).await.unwrap();
    assert_eq!(last.next, None);
    let ids: Vec<_> = first.items.iter().chain(&second.items).chain(&last.items).map(|w| w.id.as_u128()).collect();
    assert_eq!(ids, [6, 4, 8, 2, 9, 3, 1, 7, 5]);
    f.db.close().await;
}

#[tokio::test]
async fn descending_jump_counts_include_empty_letters_and_folded_titles() {
    let f = movies().await;
    let cpu = CpuPool::new(1);
    let order = LibraryOrder::named("title", true, ALEX).unwrap();
    let stops =
        f.catalog.library_letters(&cpu, &Access::everything(), MOVIES, &WorksFilter::default(), order).await.unwrap();
    let expected: Vec<_> = "#ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        .chars()
        .rev()
        .map(|c| {
            let count = match c {
                '#' => 4,
                'A' | 'Z' => 1,
                'E' => 3,
                _ => 0,
            };
            (c.to_string(), count)
        })
        .collect();
    assert_eq!(stops, expected);
    f.db.close().await;
}

#[tokio::test]
async fn each_cursor_matches_a_fresh_read_in_both_directions() {
    let f = movies().await;
    let cpu = CpuPool::new(1);
    let limited = Access::new(None, vec![Rule { age: Some(13), unrated: true, ..Rule::default() }]);
    // Every movie has this genre. Exercise both slots against a fresh catalog.
    let genre = WorksFilter { genre: Some("All".into()), ..WorksFilter::default() };
    let all = WorksFilter::default();
    for sort in ["title", "year", "released", "audience_rating", "critic_rating", "content_rating"] {
        for descending in [false, true] {
            let order = LibraryOrder::named(sort, descending, ALEX).unwrap();
            for access in [&Access::everything(), &limited] {
                let fresh = async |place, limit| {
                    catalog::Catalog::new(f.context.clone(), f.db.clone())
                        .library_window(&cpu, access, MOVIES, &all, order.with_stops(), (place, limit))
                        .await
                        .unwrap()
                };
                let full = fresh(LibraryPlace::Start, 100).await;
                for filter in [&all, &genre] {
                    let read = |order, place, limit| {
                        f.catalog.library_window(&cpu, access, MOVIES, filter, order, (place, limit))
                    };
                    let first = read(order, LibraryPlace::Start, 2).await.unwrap();
                    assert_eq!(first.rows, full.rows[..2]);
                    assert_eq!(first.total, if access.is_everything() { 9 } else { 6 });
                    assert!(first.stops.is_none());
                    f.exec("UPDATE accounts SET created = created + 1", &[]).await;
                    for (i, key) in full.rows.iter().enumerate() {
                        for (place, start, end) in [
                            (LibraryPlace::Before(key.clone()), i.saturating_sub(2), i),
                            (LibraryPlace::After(key.clone()), i + 1, (i + 3).min(full.total)),
                        ] {
                            let page = read(order.with_stops(), place, 2).await.unwrap();
                            assert_eq!((page.start, page.total), (start, full.total));
                            assert_eq!(page.rows, full.rows[start..end], "{sort} {descending} at {i}");
                            assert_eq!(page.stops, full.stops);
                        }
                    }
                    for from in ["#", "E", "M", "1999", "2000-06-01", "2050"] {
                        if let Some(place) = order.from(from) {
                            let page = read(order, place, 2).await.unwrap();
                            let expected = fresh(order.from(from).unwrap(), 2).await;
                            assert_eq!((page.start, page.rows), (expected.start, expected.rows));
                        }
                    }
                }
            }
        }
    }
    f.db.close().await;
}

#[tokio::test]
async fn the_same_profile_can_lose_access_and_cursor_rows_can_move_or_leave() {
    let f = movies().await;
    let cpu = CpuPool::new(1);
    let filter = WorksFilter::default();
    let order = LibraryOrder::named("title", false, ALEX).unwrap().with_stops();
    let read = async |access: &Access, library, place| {
        f.catalog.library_window(&cpu, access, library, &filter, order, (place, 20)).await.unwrap()
    };
    let access = Access::everything();
    let full = read(&access, MOVIES, LibraryPlace::Start).await;
    let ids = |rows: &[catalog::WorksAfter]| rows.iter().map(|r| r.id.as_u128()).collect::<Vec<_>>();
    assert_eq!(ids(&full.rows), [6, 4, 7, 5, 8, 1, 2, 3, 9]);
    assert_eq!(read(&access, OTHER, LibraryPlace::Start).await.total, 0);
    assert_eq!(read(&access, MOVIES, LibraryPlace::Start).await.total, 9);
    assert_eq!(read(&Access::nothing(), MOVIES, LibraryPlace::Start).await.total, 0);
    let rule = Rule { hidden: vec!["Hidden".into()], ..Rule::default() };
    let limited = Access::new(None, vec![rule]);
    let cursor = full.rows[6].clone();
    assert_eq!(read(&limited, MOVIES, LibraryPlace::After(cursor.clone())).await.total, 9);
    // Direct edits don't bump catalog_seq. The committed change itself
    // must invalidate both the page and the counts.
    let mut tx = f.db.write().await.unwrap();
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
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(cursor.id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let before = read(&limited, MOVIES, LibraryPlace::Before(cursor.clone())).await;
    assert_eq!((before.start, before.total), (0, 7));
    assert_eq!(ids(&before.rows), [6, 4, 7, 5, 8, 1]);
    let after = read(&limited, MOVIES, LibraryPlace::After(cursor)).await;
    assert_eq!(ids(&after.rows), [9]);
    f.db.close().await;
}

#[tokio::test]
async fn filtered_pages_and_letters_follow_access_and_filters() {
    let f = movies().await;
    let cpu = CpuPool::new(1);
    let all = Access::everything();
    let limited = Access::new(None, vec![Rule { hidden: vec!["Hidden".into()], ..Rule::default() }]);
    let filter = WorksFilter { genre: Some("All".into()), ..WorksFilter::default() };
    let order = LibraryOrder::named("title", false, ALEX).unwrap();
    let read = async |access: &Access, filter: &WorksFilter| {
        let page = (LibraryPlace::Start, 20);
        let window = f.catalog.library_window(&cpu, access, MOVIES, filter, order.with_stops(), page).await.unwrap();
        let stops = f.catalog.library_letters(&cpu, access, MOVIES, filter, order).await.unwrap();
        assert_eq!(window.stops.as_ref(), Some(&stops));
        assert_eq!(stops.iter().map(|s| s.1).sum::<usize>(), window.total);
        (window.total, stops[5].1)
    };
    assert_eq!(read(&limited, &filter).await, (9, 3));
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags(work_id, kind, value) VALUES (?1, 'label', 'Hidden')")
        .bind(Uuid::from_u128(3))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE library_works SET reachable = 0 WHERE work_id = ?1")
        .bind(Uuid::from_u128(2))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(read(&limited, &filter).await, (8, 2));
    assert_eq!(read(&all, &filter).await, (9, 3));
    assert_eq!(read(&Access::nothing(), &filter).await, (0, 0));
    assert_eq!(read(&limited, &filter).await, (8, 2));
    assert_eq!(read(&limited, &WorksFilter { available: true, ..filter.clone() }).await, (7, 1));
    let other = WorksFilter { genre: Some("Other".into()), ..filter };
    assert_eq!(read(&limited, &other).await, (0, 0));
    f.db.close().await;
    // A closed observer and pool must never serve the preceding answer.
    let page = (LibraryPlace::Start, 20);
    assert!(f.catalog.library_window(&cpu, &limited, MOVIES, &other, order, page).await.is_err());
    assert!(f.catalog.library_letters(&cpu, &limited, MOVIES, &other, order).await.is_err());
}

#[tokio::test]
async fn time_dependent_orders_follow_the_local_day_without_writes() {
    use crate::tmdb_lists::Bind::Id;
    let f = fixture().await;
    let (_, episodes) = f.series(1, &[1, 2]).await;
    f.exec("UPDATE works SET date = '2026-11-19' WHERE id = ?1", &[Id(&episodes[1])]).await;
    let cpu = CpuPool::new(1);
    let filter = WorksFilter { available: true, ..WorksFilter::default() };
    let read = async |name: &str| {
        let order = LibraryOrder::named(name, false, ALEX).unwrap().with_stops();
        let page = (LibraryPlace::Start, 2);
        let window = f.catalog.library_window(&cpu, &Access::everything(), OTHER, &filter, order, page).await.unwrap();
        window.rows[0].key.clone()
    };
    let random = read("random").await;
    assert_eq!(read("latest_episode").await, catalog::SortKey::Text("2020-01-01".into()));
    f.clock.advance(std::time::Duration::from_secs(86_400));
    assert_ne!(read("random").await, random);
    assert_eq!(read("latest_episode").await, catalog::SortKey::Text("2026-11-19".into()));
    f.db.close().await;
}
