//! The catalog read behind a grid and its jump bar, then paging by
//! title. Run with tools/library-bench.py so only the reader's peak counts.

#![allow(clippy::unwrap_used)]
#![allow(clippy::disallowed_methods, reason = "the benchmark measures elapsed time")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use catalog::{Access, Catalog, LibraryOrder, LibraryPlace, LibraryWindow, Rule, SortKey, WatchStatus, WorksFilter};
use context::{Context, ManualClock, SeededRandom};
use jobs::CpuPool;
use rustix::time::{ClockId, clock_gettime};
use serde_json::{Value, json};
use uuid::Uuid;

const TV: Uuid = Uuid::nil();
const PAGE: u32 = 60;

fn viewer(restricted: bool) -> (Uuid, Access) {
    if restricted {
        let rule = Rule { age: Some(13), ..Rule::default() };
        (Uuid::from_u128(2), Access::new(Some(vec![TV]), vec![rule]))
    } else {
        (Uuid::from_u128(1), Access::everything())
    }
}

fn catalog(db: &db::Db) -> Catalog {
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone())
}

// One season and two aired episodes suffice to distinguish all three
// watch states. Give seven shows the same title so a page cuts through ties.
async fn seed(db: &db::Db, titles: u32) {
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
        r#"INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
           VALUES (zeroblob(16), 'TV', 'shows', 0, 'en', 'US', 0, 0);
           INSERT INTO accounts(id, name, created) VALUES (zeroblob(16), 'Household', 0);
           INSERT INTO profiles(id, account_id, name, role, main, created)
           VALUES (unhex(printf('%032x', 1)), zeroblob(16), 'All', 3, 1, 0),
                  (unhex(printf('%032x', 2)), zeroblob(16), 'Limited', 3, 0, 0);
           INSERT INTO works(id, kind, parent_id, root_id, language, title, sort_title, "index", date, min_age, origin, seq)
           SELECT show, 'show', NULL, show, 'en', title, title, NULL, NULL, age, 'provider', n FROM shows
           UNION ALL
           SELECT season, 'season', show, show, 'en', 'Season', 'Season', 1, NULL, age, 'provider', n FROM shows
           UNION ALL
           SELECT unhex(printf('%032x', n*4+1+e)), 'episode', season, show, 'en', 'Episode', 'Episode',
                  e, '2024-01-01', age, 'provider', n FROM shows CROSS JOIN (SELECT 1 e UNION ALL SELECT 2);
           INSERT INTO library_works(library_id, work_id, parent_id, root_id, kind, copies, reachable)
           SELECT zeroblob(16), id, parent_id, root_id, kind, 1, 1 FROM works;
           INSERT INTO copies(id, work_id, added, origin, seq)
           SELECT id, id, 0, 'scanned', seq FROM works WHERE kind = 'episode';
           INSERT INTO work_states(profile_id, work_id, watched, times_watched, seq)
           SELECT p.id, w.id, 1, 1, 0 FROM works w CROSS JOIN profiles p
           WHERE w.kind = 'episode' AND w."index" <= (w.seq + 1 - p.main) % 3;
           DROP TABLE temp.shows;"#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    db.gather_statistics().await.unwrap();
}

async fn keep(db: &db::Db, titles: u32) {
    let catalog = catalog(db);
    for restricted in [false, true] {
        let (profile, access) = viewer(restricted);
        let pass = catalog.keep_watch_states(profile, &access, false, None, &|| false).await.unwrap();
        assert_eq!(pass.written, u64::from(titles));
    }
    db.gather_statistics().await.unwrap();
}

fn letter(n: u32) -> char {
    char::from_u32(65 + n / 7 % 26).unwrap()
}

fn check(page: &LibraryWindow, expected: &[u32], start: usize) {
    assert_eq!((page.total, page.start), (expected.len(), start));
    let slice = &expected[start..(start + PAGE as usize).min(expected.len())];
    assert_eq!(page.rows.len(), slice.len());
    for (row, &n) in page.rows.iter().zip(slice) {
        assert_eq!(row.id, Uuid::from_u128(u128::from(n) * 4));
        assert_eq!(row.sort_title, format!("{}{:05}", letter(n), n / 7));
        assert_eq!(row.key, SortKey::Null);
    }
}

fn cpu_time() -> Duration {
    clock_gettime(ClockId::ProcessCPUTime).try_into().unwrap()
}

async fn time<T>(samples: &mut Value, name: &str, call: impl Future<Output = T>) -> T {
    let cpu = cpu_time();
    let start = Instant::now();
    let result = call.await;
    let elapsed = start.elapsed();
    let used = cpu_time() - cpu;
    samples[name] = json!({"cpu_us": used.as_micros(), "wall_us": elapsed.as_micros()});
    result
}

fn jump_counts(begun: &[u32]) -> Vec<(String, usize)> {
    "#ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        .chars()
        .map(|c| (c.to_string(), begun.iter().filter(|&&n| letter(n) == c).count()))
        .collect()
}

async fn browse(db: &db::Db, titles: u32, restricted: bool, runs: usize) -> Vec<Value> {
    let catalog = catalog(db);
    let cpu = CpuPool::new(2);
    let (profile, access) = viewer(restricted);
    let order = LibraryOrder::named("title", false, profile).unwrap();
    let all = WorksFilter::default();
    let started = WorksFilter { watch: Some((profile, WatchStatus::Started)), ..WorksFilter::default() };
    let window = |filter, place| catalog.library_window(&cpu, &access, TV, filter, order, (place, PAGE));

    // Expected IDs come from the fixture numbers alone, independent of
    // SQLite's order and of the cursor and filtering code under test.
    let mut visible: Vec<_> = (1..=titles).filter(|n| !restricted || n % 5 != 0).collect();
    visible.sort_unstable_by_key(|&n| (letter(n), n));
    let begun: Vec<_> = visible.iter().copied().filter(|n| (n + u32::from(restricted)) % 3 == 1).collect();
    let counts = jump_counts(&begun);
    let jump = visible.partition_point(|&n| letter(n) < 'M');
    let mut samples = Vec::new();
    for _ in 0..runs {
        let mut sample = json!({});
        let pair = catalog.library_window(&cpu, &access, TV, &started, order.with_stops(), (LibraryPlace::Start, PAGE));
        let grid = time(&mut sample, "pair", pair).await.unwrap();
        check(&grid, &begun, 0);
        assert_eq!(grid.stops.as_ref(), Some(&counts));

        let first = time(&mut sample, "first", window(&all, LibraryPlace::Start)).await.unwrap();
        check(&first, &visible, 0);
        assert!(first.stops.is_none());
        let after = LibraryPlace::After(first.rows.last().unwrap().clone());
        let next = time(&mut sample, "next", window(&all, after)).await.unwrap();
        check(&next, &visible, PAGE as usize);
        let before = LibraryPlace::Before(next.rows.first().unwrap().clone());
        let back = time(&mut sample, "back", window(&all, before)).await.unwrap();
        check(&back, &visible, 0);
        let from = time(&mut sample, "jump", window(&all, order.from("M").unwrap())).await.unwrap();
        check(&from, &visible, jump);
        samples.push(sample);
    }
    samples
}

#[tokio::test]
async fn same_pages_and_counts_with_and_without_kept_states() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("library.db")).await;
    seed(&db, 300).await;
    for kept in [false, true] {
        if kept {
            keep(&db, 300).await;
        }
        for restricted in [false, true] {
            browse(&db, 300, restricted, 1).await;
        }
    }
    db.close().await;
}

// One database for both profiles so a scan invalidates both and a play
// invalidates just the viewer. Refresh only after the repeated reads.
async fn refresh(db: &db::Db, titles: u32, runs: usize) -> Vec<Value> {
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let cpu = CpuPool::new(2);
    let mut samples = vec![json!({}); runs];
    let mut tx = db.write().await.unwrap();
    sqlx::query(r#"UPDATE works SET date = '2026-11-19' WHERE kind = 'episode' AND "index" = 2 AND seq % 10 = 4"#)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    for stage in ["missing", "play", "scan", "aired", "fresh"] {
        match stage {
            "play" => {
                db.gather_statistics().await.unwrap();
                // The unrestricted viewer starts the third show.
                let episode = Uuid::from_u128(14);
                let play = catalog::PlayedTo {
                    profile: viewer(false).0,
                    work: episode,
                    copy: episode,
                    edition_key: String::new(),
                    position: 120_000,
                    duration: Some(1_800_000),
                    credits: None,
                };
                let kept = time(&mut samples[0], "resume", catalog.played_to(&play)).await.unwrap();
                assert_eq!(kept, catalog::Kept::Resume);
                assert_eq!(catalog.progress(play.profile, episode, "").await.unwrap().unwrap().position, play.position);
            }
            "scan" => {
                // A scan finds the last copy of the second episode gone
                // from this library for one show in ten.
                time(&mut samples[0], "remove", async {
                    let mut tx = db.write().await.unwrap();
                    let removed = sqlx::query(
                        r#"DELETE FROM library_works WHERE work_id IN (
                        SELECT id FROM works WHERE kind = 'episode' AND "index" = 2 AND seq % 10 = 1)"#,
                    )
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                    assert_eq!(removed.rows_affected(), u64::from(titles / 10));
                    tx.commit().await.unwrap();
                })
                .await;
            }
            "aired" => clock.advance(Duration::from_secs(86_400)),
            _ => {}
        }
        for restricted in [false, true] {
            let (profile, access) = viewer(restricted);
            let name = if restricted { "restricted" } else { "unrestricted" };
            let filter = WorksFilter { watch: Some((profile, WatchStatus::Started)), ..WorksFilter::default() };
            let order = LibraryOrder::named("title", false, profile).unwrap().with_stops();
            let mut begun: Vec<_> = (1..=titles)
                .filter(|&n| {
                    let visible = !restricted || n % 5 != 0;
                    let played = !restricted && n == 3 && stage != "missing";
                    let gone = n % 10 == 1 && matches!(stage, "scan" | "aired" | "fresh");
                    let future = n % 10 == 4 && !matches!(stage, "aired" | "fresh");
                    visible && (played || (!gone && !future && (n + u32::from(restricted)) % 3 == 1))
                })
                .collect();
            begun.sort_unstable_by_key(|&n| (letter(n), n));
            let counts = jump_counts(&begun);
            for sample in &mut samples {
                let read = catalog.library_window(&cpu, &access, TV, &filter, order, (LibraryPlace::Start, PAGE));
                let page = time(sample, &format!("{stage}_{name}"), read).await.unwrap();
                check(&page, &begun, 0);
                assert_eq!(page.stops.as_ref(), Some(&counts));
            }
            let upkeep = catalog.keep_watch_states(profile, &access, false, None, &|| false);
            let pass = time(&mut samples[0], &format!("{stage}_{name}_upkeep"), upkeep).await.unwrap();
            let changed = match stage {
                "missing" => titles,
                "play" => u32::from(!restricted),
                "scan" | "aired" => titles / 10,
                _ => 0,
            };
            assert_eq!(pass.written, u64::from(changed), "{stage} {name}");
        }
    }
    samples
}

#[tokio::test]
async fn watch_reads_and_upkeep_after_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("library.db")).await;
    seed(&db, 300).await;
    refresh(&db, 300, 2).await;
    db.close().await;
}

#[tokio::test]
#[ignore = "run tools/library-bench.py in a release build"]
async fn measure() {
    let path = PathBuf::from(std::env::var_os("BOSH_BENCH_DIR").unwrap()).join("library.db");
    let titles = std::env::var("BOSH_BENCH_TITLES").unwrap().parse().unwrap();
    let db = db::migrated(&path).await;
    match std::env::var("BOSH_BENCH_STEP").unwrap().as_str() {
        "seed" => seed(&db, titles).await,
        "keep" => keep(&db, titles).await,
        "refresh" => println!("samples={}", Value::Array(refresh(&db, titles, 6).await)),
        step @ ("restricted" | "unrestricted") => {
            let samples = browse(&db, titles, step == "restricted", 6).await;
            println!("samples={}", Value::Array(samples));
        }
        _ => panic!("unknown benchmark step"),
    }
    db.close().await;
}
