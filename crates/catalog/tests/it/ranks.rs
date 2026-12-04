//! The order per-file background work goes in (scanning.md#the-order):
//! its tiers, a show's episodes in order, the rank kept as plays, My List
//! and files change, and paging it by cursor.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, Mark, PlayedTo, RankCursor, RankFilter, Ranked};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const NOW: i64 = 1_795_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;
const SAM: Uuid = Uuid::from_u128(0x5a);
const ALEX: Uuid = Uuid::from_u128(0xa1);
const LIBRARY: Uuid = Uuid::from_u128(0x11b);
const LOCATION: Uuid = Uuid::from_u128(0x10c);

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
    /// Each title's or episode's work and file, as named.
    named: Vec<(&'static str, Uuid, Uuid)>,
    /// Each work's copy.
    copies: Vec<(Uuid, Uuid)>,
    next: u128,
}

impl Setup {
    fn id(&mut self) -> Uuid {
        self.next += 1;
        // Later ids are larger, as UUIDv7 are: the old order went by them.
        Uuid::from_u128(0x0100_0000 + self.next)
    }

    fn file(&self, name: &str) -> Uuid {
        self.named.iter().find(|(n, _, _)| *n == name).unwrap().2
    }

    fn work(&self, name: &str) -> Uuid {
        self.named.iter().find(|(n, _, _)| *n == name).unwrap().1
    }

    fn name(&self, file: Uuid) -> &'static str {
        self.named.iter().find(|(_, _, f)| *f == file).unwrap().0
    }

    async fn work_row(
        &mut self,
        kind: &str,
        parent: Option<Uuid>,
        root: Option<Uuid>,
        title: &str,
        index: Option<i64>,
    ) -> Uuid {
        let id = self.id();
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', ?5, ?6, ?7, 'provider', 0)",
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(root.unwrap_or(id))
        .bind(title)
        .bind(title.to_lowercase())
        .bind(index)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A file for `work`, found by a scan at `added` with its own date
    /// `modified`, in a copy of it.
    async fn file_of(&mut self, name: &'static str, work: Uuid, root: Uuid, added: i64, modified: i64) -> Uuid {
        let (file, copy) = (self.id(), self.id());
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO files (id, location_id, path, size, modified, change_seq, added)
             VALUES (?1, ?2, ?3, 1000, ?4, 0, ?5)",
        )
        .bind(file)
        .bind(LOCATION)
        .bind(format!("{name}.mkv"))
        .bind(modified)
        .bind(added)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO copies (id, work_id, origin, duration, added, seq) VALUES (?1, ?2, 'scanned', 7200000, ?3, 0)",
        )
        .bind(copy)
        .bind(work)
        .bind(added)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 0, ?2)")
            .bind(copy)
            .bind(file)
            .execute(&mut *tx)
            .await
            .unwrap();
        for w in [work, root] {
            sqlx::query(
                "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
                 SELECT ?1, id, root_id, kind, 1, 1, ?3 FROM works WHERE id = ?2
                 ON CONFLICT DO UPDATE SET copies = 1",
            )
            .bind(LIBRARY)
            .bind(w)
            .bind(added)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        self.named.push((name, work, file));
        self.copies.push((work, copy));
        file
    }

    async fn movie(&mut self, title: &'static str, added: i64, modified: i64) -> Uuid {
        let work = self.work_row("movie", None, None, title, None).await;
        self.file_of(title, work, work, added, modified).await
    }

    /// Every file in the order, by name.
    async fn order(&self) -> Vec<&'static str> {
        self.ranked().await.into_iter().map(|r| self.name(r.file)).collect()
    }

    /// The order, once the titles marked as changed are ranked again, as
    /// the job does.
    async fn ranked(&self) -> Vec<Ranked> {
        self.catalog.rank_changed(&catalog::SeesEverything, &|| false).await.unwrap();
        self.catalog.files_by_rank(LOCATION, RankFilter::Present, None, 100).await.unwrap()
    }

    async fn played(&self, name: &str, id: u128, at: i64) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("INSERT INTO history (id, profile_id, work_id, started, played) VALUES (?1, ?2, ?3, ?4, 60000)")
            .bind(Uuid::from_u128(id))
            .bind(SAM)
            .bind(self.work(name))
            .bind(at)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn run(&self, sql: &'static str, file: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(file).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn tier(&self, name: &str) -> u8 {
        let file = self.file(name);
        self.ranked().await.into_iter().find(|r| r.file == file).unwrap().tier
    }
}

/// A library of four films and a show, all found in one scan a year ago
/// with older dates of their own, added in reverse order of their titles
/// (as the old order went newest first).
async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Everything', 'movies', 0, 'en', 'US', 0, 0)",
    )
    .bind(LIBRARY)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?1, ?2, ?3, '/media', 0)",
    )
    .bind(LOCATION)
    .bind(LIBRARY)
    .bind(Uuid::from_u128(0xc0))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut s = Setup { _dir: dir, clock, db, catalog, named: Vec::new(), copies: Vec::new(), next: 0 };
    let (scanned, own) = (NOW - 365 * DAY, NOW - 800 * DAY);
    let show = s.work_row("show", None, None, "X-Files", None).await;
    let mut seasons = Vec::new();
    for n in [0, 1, 2] {
        seasons.push(s.work_row("season", Some(show), Some(show), &format!("Season {n}"), Some(n)).await);
    }
    // Backwards, as a scan that found them newest first would have.
    for (name, season, number) in [("S02E01", 2, 1), ("S01E02", 1, 2), ("S01E01", 1, 1), ("S00E01", 0, 1)] {
        let episode = s.work_row("episode", Some(seasons[season]), Some(show), name, Some(number)).await;
        s.file_of(name, episode, show, scanned, own).await;
    }
    for title in ["Heat", "Cars", "Brazil", "Alien"] {
        s.movie(title, scanned, own).await;
    }
    s
}

#[tokio::test]
async fn a_single_scan_import_goes_by_title_and_a_shows_episodes_from_its_start() {
    let s = setup().await;
    assert_eq!(s.order().await, ["Alien", "Brazil", "Cars", "Heat", "S01E01", "S01E02", "S02E01", "S00E01"]);
    assert!(s.ranked().await.iter().all(|r| r.tier == catalog::TIER_REST));
}

#[tokio::test]
async fn plays_my_list_and_new_files_move_titles_up_in_tiers() {
    let mut s = setup().await;
    // Part way through Heat (Sam), and Alex watched the show's first
    // episode: its next is up.
    let heat = s.work("Heat");
    let copy = s.copies.iter().find(|(w, _)| *w == heat).unwrap().1;
    s.catalog
        .played_to(&PlayedTo {
            profile: SAM,
            work: heat,
            copy,
            edition_key: String::new(),
            position: 30 * 60 * 1000,
            duration: Some(7_200_000),
            credits: None,
        })
        .await
        .unwrap();
    s.catalog.mark_watched(ALEX, s.work("S01E01"), Mark::Watched).await.unwrap();
    s.played("S01E01", 0xd1, NOW - DAY).await;
    // Brazil in Alex's My List.
    s.catalog.set_listed(ALEX, s.work("Brazil"), true).await.unwrap();
    // Cars played a week ago, as History has it; Alien only marked
    // watched by hand, which isn't a play.
    s.played("Cars", 0xd0, NOW - 7 * DAY).await;
    s.catalog.mark_watched(SAM, s.work("Alien"), Mark::Watched).await.unwrap();
    // A film found today, with its own date a day ago, and one found today
    // whose own date is old.
    s.movie("Dune", NOW, NOW - DAY).await;
    s.movie("Amélie", NOW, NOW - 900 * DAY).await;

    assert_eq!(
        s.order().await,
        ["Heat", "S01E02", "Brazil", "Cars", "S01E01", "S02E01", "S00E01", "Dune", "Alien", "Amélie"]
    );
    let tiers = [("Heat", 1), ("S01E02", 1), ("Brazil", 2), ("Cars", 3), ("S00E01", 3), ("Dune", 4), ("Alien", 5)];
    for (name, tier) in tiers {
        assert_eq!(s.tier(name).await, tier, "{name}");
    }

    // The daily rebuild agrees with what was kept as things changed.
    let kept = s.ranked().await;
    s.catalog.rank_all(&catalog::SeesEverything, None, &|| false).await.unwrap();
    assert_eq!(s.ranked().await, kept);

    // Heat finished: no longer part way, played lately, as History has it.
    s.played("Heat", 0xd2, NOW).await;
    s.catalog
        .played_to(&PlayedTo {
            profile: SAM,
            work: heat,
            copy,
            edition_key: String::new(),
            position: 7_100_000,
            duration: Some(7_200_000),
            credits: None,
        })
        .await
        .unwrap();
    // Out of My List.
    s.catalog.set_listed(ALEX, s.work("Brazil"), false).await.unwrap();
    assert_eq!(s.tier("Heat").await, 3);
    assert_eq!(s.tier("Brazil").await, 5);

    // A file gone with its copy leaves the order.
    let alien = s.file("Alien");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM files WHERE id = ?1").bind(alien).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(!s.ranked().await.iter().any(|r| r.file == alien));

    // A month on, what was played and added then is ranked as the rest.
    s.clock.advance(Duration::from_secs(31 * 24 * 60 * 60));
    s.catalog.rank_all(&catalog::SeesEverything, None, &|| false).await.unwrap();
    assert_eq!(s.tier("Cars").await, 5);
    assert_eq!(s.tier("Dune").await, 5);
    // Next up stays, however long ago.
    assert_eq!(s.tier("S01E02").await, 1);
}

#[tokio::test]
async fn pages_go_on_past_the_cursor() {
    let s = setup().await;
    let all = s.ranked().await;
    let mut seen = Vec::new();
    let mut after: Option<RankCursor> = None;
    loop {
        let page = s.catalog.files_by_rank(LOCATION, RankFilter::Present, after.as_ref(), 3).await.unwrap();
        let Some(last) = page.last() else { break };
        after = Some(last.cursor.clone());
        seen.extend(page.into_iter().map(|r| r.file));
    }
    assert_eq!(seen, all.iter().map(|r| r.file).collect::<Vec<_>>());
    // A cursor kept as a checkpoint goes on from the same place.
    let cursor = RankCursor::from_checkpoint(&all[4].cursor.to_checkpoint()).unwrap();
    let rest = s.catalog.files_by_rank(LOCATION, RankFilter::Present, Some(&cursor), 100).await.unwrap();
    assert_eq!(rest, all[5..]);
}

#[tokio::test]
async fn a_missing_file_is_not_offered() {
    let s = setup().await;
    let heat = s.file("Heat");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET missing_since = ?2 WHERE id = ?1")
        .bind(heat)
        .bind(NOW)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(!s.order().await.contains(&"Heat"));
}

#[tokio::test]
async fn a_file_that_leaves_its_title_is_ranked_on_its_own() {
    let s = setup().await;
    s.catalog.set_listed(SAM, s.work("Heat"), true).await.unwrap();
    s.catalog.set_listed(SAM, s.work("Cars"), true).await.unwrap();
    assert_eq!(s.tier("Heat").await, 2);
    // Heat's file out of its copy: in no copy, it's ranked by its path.
    s.run("DELETE FROM copy_parts WHERE file_id = ?1", s.file("Heat")).await;
    assert_eq!(s.tier("Heat").await, 5);
    // Cars' copy removed whole marks its title too.
    let cars = s.file("Cars");
    s.run("DELETE FROM copies WHERE id IN (SELECT copy_id FROM copy_parts WHERE file_id = ?1)", cars).await;
    assert_eq!(s.tier("Cars").await, 5);
    // As the daily ranking has them.
    let kept = s.ranked().await;
    s.catalog.rank_all(&catalog::SeesEverything, None, &|| false).await.unwrap();
    assert_eq!(s.ranked().await, kept);
}

#[tokio::test]
async fn a_new_file_is_ranked_by_its_path_until_its_title_is() {
    let mut s = setup().await;
    let id = Uuid::from_u128(0xe1a);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO files (id, location_id, path, size, modified, change_seq, added)
         VALUES (?1, ?2, 'Films/Élan.mkv', 1000, 0, 0, 0)",
    )
    .bind(id)
    .bind(LOCATION)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.named.push(("Élan", id, id));
    let before = s.ranked().await;
    assert_eq!(s.tier("Élan").await, 5);
    // The daily ranking gives it the key the trigger did.
    s.catalog.rank_all(&catalog::SeesEverything, None, &|| false).await.unwrap();
    assert_eq!(s.ranked().await, before);
}

#[tokio::test]
async fn a_ranking_asked_to_stop_leaves_the_rest_marked() {
    let s = setup().await;
    let done = s.catalog.rank_changed(&catalog::SeesEverything, &|| true).await.unwrap();
    assert!(done.stopped);
    assert_eq!(done.titles, 0);
    let done = s.catalog.rank_changed(&catalog::SeesEverything, &|| false).await.unwrap();
    assert_eq!(done.titles, 5);
    assert!(!done.stopped);
}

#[tokio::test]
async fn a_file_in_two_titles_takes_the_better_rank() {
    let s = setup().await;
    // Heat's file is also a copy of Brazil, which is in My List.
    let heat = s.file("Heat");
    let brazil = s.work("Brazil");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'scanned', 0, 0)")
        .bind(Uuid::from_u128(0xc2))
        .bind(brazil)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 0, ?2)")
        .bind(Uuid::from_u128(0xc2))
        .bind(heat)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.catalog.set_listed(SAM, brazil, true).await.unwrap();
    assert_eq!(s.tier("Heat").await, 2);
    // Heat's title ranked again alone keeps it.
    s.run("INSERT INTO ranks_changed (root_id) VALUES (?1)", s.work("Heat")).await;
    assert_eq!(s.tier("Heat").await, 2);
    s.catalog.rank_all(&catalog::SeesEverything, None, &|| false).await.unwrap();
    assert_eq!(s.tier("Heat").await, 2);
}

#[tokio::test]
async fn a_loose_file_renamed_and_a_play_removed_are_ranked_again() {
    let s = setup().await;
    let heat = s.file("Heat");
    s.run("DELETE FROM copy_parts WHERE file_id = ?1", heat).await;
    let before = s.ranked().await;
    assert_eq!(before.iter().position(|r| r.file == heat), Some(3), "between Cars and X-Files by its path");
    s.run("UPDATE files SET path = 'Aaa.mkv' WHERE id = ?1", heat).await;
    assert_eq!(s.ranked().await[0].file, heat);

    s.played("Cars", 0xd3, NOW).await;
    assert_eq!(s.tier("Cars").await, 3);
    s.run("DELETE FROM history WHERE work_id = (SELECT c.work_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?1)", s.file("Cars")).await;
    assert_eq!(s.tier("Cars").await, 5);
}

#[tokio::test]
async fn ranking_every_file_goes_on_from_where_it_stopped() {
    let s = setup().await;
    s.catalog.set_listed(SAM, s.work("Heat"), true).await.unwrap();
    // Stopped at once, it names the first title left.
    let done = s.catalog.rank_all(&catalog::SeesEverything, None, &|| true).await.unwrap();
    assert!(done.stopped);
    let from = done.go_on_from.unwrap();
    let done = s.catalog.rank_all(&catalog::SeesEverything, Some(from), &|| false).await.unwrap();
    assert!(!done.stopped);
    assert_eq!(done.titles, 5);
    assert_eq!(s.tier("Heat").await, 2);
}

#[tokio::test]
async fn a_pass_that_ranks_nothing_is_counted_as_a_check() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context, db)
        .handler(catalog::Ranks::new(catalog, Arc::new(catalog::SeesEverything)))
        .cpu(jobs::CpuPool::new(1))
        .build();
    let runner = jobs.clone();
    let task = tokio::spawn(async move { runner.run().await.unwrap() });
    // The daily pass over every file, with no files: not listed in
    // History, but counted with the day's checks.
    jobs.queue(catalog::RANKS, catalog::RANK_ALL, jobs::Class::Upkeep, false).await.unwrap();
    let mut counted = false;
    for _ in 0..500 {
        let stats = jobs.stats(1).await.unwrap();
        if stats.iter().any(|k| k.kind == catalog::RANKS && k.checks == 1) {
            counted = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(counted, "the pass is counted as a check");
    assert!(jobs.runs(&jobs::RunFilter::default(), 10).await.unwrap().is_empty());
    jobs.stop();
    tokio::time::timeout(Duration::from_secs(15), task).await.unwrap().unwrap();
}
