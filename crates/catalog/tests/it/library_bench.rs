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

fn catalog(db: &db::Db) -> (Catalog, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    (Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone()), clock)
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
    let (catalog, _) = catalog(db);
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
    let (catalog, _) = catalog(db);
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

fn start_third_show() -> catalog::PlayedTo {
    let episode = Uuid::from_u128(14);
    catalog::PlayedTo {
        profile: viewer(false).0,
        work: episode,
        copy: episode,
        edition_key: String::new(),
        position: 120_000,
        duration: Some(1_800_000),
        credits: None,
    }
}

// One database for both profiles so a scan invalidates both and a play
// invalidates just the viewer. Refresh only after the repeated reads.
async fn refresh(db: &db::Db, titles: u32, runs: usize) -> Vec<Value> {
    let (catalog, clock) = catalog(db);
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
                let play = start_third_show();
                let kept = time(&mut samples[0], "resume", catalog.played_to(&play)).await.unwrap();
                assert_eq!(kept, catalog::Kept::Resume);
                assert_eq!(
                    catalog.progress(play.profile, play.work, "").await.unwrap().unwrap().position,
                    play.position
                );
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
    // Check every saved state again, as the daily job does. All are fresh.
    for restricted in [false, true] {
        let (profile, access) = viewer(restricted);
        let name = if restricted { "daily_restricted" } else { "daily_unrestricted" };
        let daily = catalog.keep_watch_states(profile, &access, true, None, &|| false);
        let pass = time(&mut samples[0], name, daily).await.unwrap();
        assert_eq!(pass.written, 0, "{name}");
        assert_eq!(pass.after, Some(Uuid::from_u128(u128::from(titles) * 4)));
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

// Model a scan committing new titles in a different library. No files
// are probed. Each batch adds a disjoint set of 75 movies.
async fn other_scan(db: &db::Db, batch: usize) {
    let mut tx = db.write().await.unwrap();
    let other = Uuid::from_u128(3);
    if batch == 0 {
        sqlx::query(
            "INSERT INTO libraries(id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Other', 'movies', 1, 'en', 'US', 0, 0)",
        )
        .bind(other)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    let first = 1_000_000 + batch as i64 * 75;
    sqlx::query(
        "WITH RECURSIVE numbers(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM numbers WHERE n < ?1+74)
         INSERT INTO works(id, kind, root_id, language, title, sort_title, origin, seq)
         SELECT unhex(printf('%032x', n)), 'movie', unhex(printf('%032x', n)), 'en', 'Other', 'Other', 'provider', n
         FROM numbers",
    )
    .bind(first)
    .execute(&mut *tx)
    .await
    .unwrap();
    let added = sqlx::query(
        "INSERT INTO library_works(library_id, work_id, root_id, kind, copies, reachable)
         SELECT ?1, id, id, kind, 1, 1 FROM works WHERE kind = 'movie' AND seq >= ?2",
    )
    .bind(other)
    .bind(first)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(added.rows_affected(), 75);
    tx.commit().await.unwrap();
}

async fn filtered(db: &db::Db, titles: u32, overlap: bool, runs: usize) -> Vec<Value> {
    let (catalog, _) = catalog(db);
    let cpu = CpuPool::new(2);
    let (profile, access) = viewer(true);
    let order = LibraryOrder::named("title", false, profile).unwrap().with_stops();
    let filter = WorksFilter { watch: Some((profile, WatchStatus::Started)), ..WorksFilter::default() };
    let read = |place| catalog.library_window(&cpu, &access, TV, &filter, order, (place, PAGE));
    let mut begun: Vec<_> = (1..=titles).filter(|n| n % 5 != 0 && n % 3 == 0).collect();
    begun.sort_unstable_by_key(|&n| (letter(n), n));
    let counts = jump_counts(&begun);
    let verify = |page: &LibraryWindow, start| {
        check(page, &begun, start);
        assert_eq!(page.stops.as_ref(), Some(&counts));
    };
    let four = async |sample: &mut Value, name: &str| {
        let calls = futures_util::future::join_all((0..4).map(|_| read(LibraryPlace::Start)));
        for page in time(sample, name, calls).await {
            verify(&page.unwrap(), 0);
        }
    };
    let jump = begun.partition_point(|&n| letter(n) < 'M');
    let mut samples = vec![json!({}); runs];
    for sample in &mut samples {
        if overlap {
            four(sample, "four").await;
        } else {
            let first = time(sample, "first", read(LibraryPlace::Start)).await.unwrap();
            verify(&first, 0);
            let after = LibraryPlace::After(first.rows.last().unwrap().clone());
            let next = time(sample, "next", read(after)).await.unwrap();
            verify(&next, PAGE as usize);
            let before = LibraryPlace::Before(next.rows.first().unwrap().clone());
            verify(&time(sample, "back", read(before)).await.unwrap(), 0);
            verify(&time(sample, "jump", read(order.from("M").unwrap())).await.unwrap(), jump);
            let letters = catalog.library_letters(&cpu, &access, TV, &filter, order);
            assert_eq!(time(sample, "letters", letters).await.unwrap(), counts);
        }
    }
    for (i, sample) in samples.iter_mut().enumerate() {
        time(sample, "scan", other_scan(db, i)).await;
        if overlap {
            four(sample, "after_scan").await;
        } else {
            verify(&time(sample, "after_scan", read(LibraryPlace::Start)).await.unwrap(), 0);
            let mut tx = db.write().await.unwrap();
            sqlx::query("UPDATE accounts SET name = ?1")
                .bind(format!("Household {i}"))
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            verify(&time(sample, "after_account", read(LibraryPlace::Start)).await.unwrap(), 0);
            verify(&time(sample, "again", read(LibraryPlace::Start)).await.unwrap(), 0);
        }
    }
    samples
}

// A session records activity between requests. Then a scan adds movies
// in another library. Time each commit separately from the page it precedes.
async fn writes(db: &db::Db, titles: u32, started: bool, runs: usize) -> Vec<Value> {
    let (catalog, _) = catalog(db);
    let cpu = CpuPool::new(2);
    let (profile, access) = viewer(true);
    let order = LibraryOrder::named("title", false, profile).unwrap().with_stops();
    let filter = WorksFilter { watch: started.then_some((profile, WatchStatus::Started)), ..WorksFilter::default() };
    let mut expected: Vec<_> = (1..=titles).filter(|n| n % 5 != 0 && (!started || n % 3 == 0)).collect();
    expected.sort_unstable_by_key(|&n| (letter(n), n));
    let counts = jump_counts(&expected);

    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO sessions(id, token_hash, account_id, profile_id, created, last_used)
         VALUES (zeroblob(16), zeroblob(32), zeroblob(16), ?1, 0, 0)",
    )
    .bind(profile)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let page = async |sample: &mut Value, name: &str, place, start| {
        let read = catalog.library_window(&cpu, &access, TV, &filter, order, (place, PAGE));
        let result = time(sample, name, read).await.unwrap();
        check(&result, &expected, start);
        assert_eq!(result.stops.as_ref(), Some(&counts));
        result.rows
    };
    let mut samples = vec![json!({}); runs];
    for (i, sample) in samples.iter_mut().enumerate() {
        let first = page(sample, "first", LibraryPlace::Start, 0).await;
        let next = || LibraryPlace::After(first.last().unwrap().clone());
        page(sample, "control", next(), PAGE as usize).await;
        time(sample, "session", async {
            let mut tx = db.write().await.unwrap();
            let changed = sqlx::query("UPDATE sessions SET last_used = ?1 WHERE id = zeroblob(16) AND last_used < ?1")
                .bind(i as i64 + 1)
                .execute(&mut *tx)
                .await
                .unwrap();
            assert_eq!(changed.rows_affected(), 1);
            tx.commit().await.unwrap();
        })
        .await;
        let second = page(sample, "after_session", next(), PAGE as usize).await;
        time(sample, "scan", other_scan(db, i)).await;
        page(sample, "after_scan", LibraryPlace::Before(second[0].clone()), 0).await;
    }
    samples
}

fn report(samples: Vec<Value>) {
    println!("samples={}", Value::Array(samples));
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_else(|e| panic!("/proc/self/status: {e}"));
        if let Some(peak) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("{peak}");
        }
    }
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
        step @ ("serial" | "overlap") => report(filtered(&db, titles, step == "overlap", 6).await),
        step @ ("all" | "started") => report(writes(&db, titles, step == "started", 6).await),
        "refresh" => report(refresh(&db, titles, 6).await),
        step @ ("restricted" | "unrestricted") => report(browse(&db, titles, step == "restricted", 6).await),
        _ => panic!("unknown benchmark step"),
    }
    db.close().await;
}

#[tokio::test]
async fn not_started_includes_shows_without_counted_episodes() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("library.db")).await;
    seed(&db, 6).await;
    let (catalog, clock) = catalog(&db);
    let cpu = CpuPool::new(1);
    let (profile, access) = viewer(false);
    // Show 1 has one watched episode, but neither episode has aired yet.
    // Show 2 is watched, 3 has a resume point and 6 has never been played.
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE works SET date = '2026-11-19' WHERE kind = 'episode' AND seq = 1")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    catalog.played_to(&start_third_show()).await.unwrap();
    let filter = WorksFilter { watch: Some((profile, WatchStatus::NotStarted)), ..WorksFilter::default() };
    let order = LibraryOrder::named("title", false, profile).unwrap().with_stops();
    let check_page = async |expected: &[u32]| {
        let page =
            catalog.library_window(&cpu, &access, TV, &filter, order, (LibraryPlace::Start, PAGE)).await.unwrap();
        check(&page, expected, 0);
        assert_eq!(page.stops, Some(jump_counts(expected)));
    };
    check_page(&[1, 6]).await;
    keep(&db, 6).await;
    check_page(&[1, 6]).await;
    clock.advance(Duration::from_secs(86_400));
    check_page(&[6]).await;
    db.close().await;
}

#[tokio::test]
async fn watch_pages_follow_profile_day_and_commits_without_upkeep() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    let db = db::migrated(&path).await;
    seed(&db, 3).await;
    let other = db::Db::open(&path).await.unwrap();
    let (catalog, clock) = catalog(&db);
    let cpu = CpuPool::new(1);
    let access = Access::everything();
    let started = async |profile| {
        let filter = WorksFilter { watch: Some((profile, WatchStatus::Started)), ..WorksFilter::default() };
        let order = LibraryOrder::named("title", false, profile).unwrap().with_stops();
        let page =
            catalog.library_window(&cpu, &access, TV, &filter, order, (LibraryPlace::Start, PAGE)).await.unwrap();
        assert_eq!(page.stops.unwrap()[1].1, page.total);
        page.rows.into_iter().map(|row| row.id.as_u128()).collect::<Vec<_>>()
    };
    let profile = viewer(false).0;
    assert_eq!(started(profile).await, [4]);
    assert_eq!(started(viewer(true).0).await, [12]);
    assert_eq!(started(profile).await, [4]);

    // The other writer changes when the second episode airs. Until
    // tomorrow the viewer has watched every aired episode.
    let mut tx = other.write().await.unwrap();
    sqlx::query("UPDATE works SET date = '2026-11-19' WHERE id = ?")
        .bind(Uuid::from_u128(7))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(started(profile).await.is_empty());
    clock.advance(Duration::from_secs(86_400));
    assert_eq!(started(profile).await, [4]);
    catalog.mark_watched(profile, Uuid::from_u128(7), catalog::Mark::Watched).await.unwrap();
    assert!(started(profile).await.is_empty());

    let play = start_third_show();
    assert_eq!(catalog.played_to(&play).await.unwrap(), catalog::Kept::Resume);
    assert_eq!(started(profile).await, [12]);
    let mut tx = db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?").bind(play.work).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(started(profile).await.is_empty());
    other.close().await;
    db.close().await;
}
