//! Shows' kept watch states (catalog.md#a-shows-watch-state): through a
//! long run of random changes (plays, marks, places kept, copies added and
//! gone, episodes dated, aired, rated, labeled, moved to another show,
//! seasons renumbered, a library, an episode or a profile removed, history
//! brought in), every state a reader would use is the one worked out from
//! nothing kept, and the filter, the counts and smart rules answer as
//! worked out; and each trigger that removes kept states does so alone.

#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use catalog::{
    Access, Catalog, Mark, Rule, RuleScope, ShowWatch, SmartRule, SortKey, WatchStatus, WorksFilter, WorksSort,
};
use context::{Context, ManualClock, SeededRandom};
use serde_json::json;
use uuid::Uuid;

const L1: Uuid = Uuid::from_u128(1);
const L2: Uuid = Uuid::from_u128(2);
const ACCOUNT: Uuid = Uuid::from_u128(3);
const PROFILES: [Uuid; 2] = [Uuid::from_u128(10), Uuid::from_u128(11)];
const SHOWS: [u128; 4] = [1, 2, 3, 4];
const SEASONS: [i64; 3] = [0, 1, 2];
const EPISODES: u128 = 3;
const START: u64 = 1_795_000_000;
const DAY: i64 = 86_400;

fn show_id(s: u128) -> Uuid {
    Uuid::from_u128(1000 * s)
}

fn season_id(s: u128, k: i64) -> Uuid {
    Uuid::from_u128(1000 * s + 100 + u128::try_from(k).unwrap())
}

fn episode_id(s: u128, k: i64, e: u128) -> Uuid {
    Uuid::from_u128(1000 * s + 200 + 10 * u128::try_from(k).unwrap() + e)
}

fn copy_id(episode: Uuid) -> Uuid {
    Uuid::from_u128(episode.as_u128() + 1_000_000)
}

/// xorshift64*: the same run every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        usize::try_from(self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) % (n as u64)).unwrap()
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())]
    }
}

/// A value bound to a statement.
#[derive(Clone)]
enum Val {
    Id(Uuid),
    Text(String),
    Null,
}

async fn run(db: &db::Db, sql: &'static str, binds: &[Val]) {
    let mut tx = db.write().await.unwrap();
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = match bind.clone() {
            Val::Id(u) => query.bind(u),
            Val::Text(t) => query.bind(t),
            Val::Null => query.bind(None::<String>),
        };
    }
    if let Err(err) = query.execute(&mut *tx).await {
        panic!("{sql}: {err}");
    }
    tx.commit().await.unwrap();
}

fn id(u: Uuid) -> Val {
    Val::Id(u)
}

fn text(t: &str) -> Val {
    Val::Text(t.to_owned())
}

fn maybe(t: Option<&str>) -> Val {
    t.map_or(Val::Null, text)
}

async fn library(db: &db::Db, library: Uuid, position: i64) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'TV', 'shows', ?2, 'en', 'US', 0, 0)",
    )
    .bind(library)
    .bind(position)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn add_profile(db: &db::Db, profile: Uuid, n: i64) {
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'P', 3, ?3, 0)")
        .bind(profile)
        .bind(ACCOUNT)
        .bind(i64::from(n == 0))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// A work's row, and its row in `libraries`.
#[allow(clippy::too_many_arguments)]
async fn work(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    id: Uuid,
    kind: &str,
    parent: Option<Uuid>,
    root: Uuid,
    index: Option<i64>,
    date: Option<String>,
    libraries: &[Uuid],
) {
    sqlx::query(
        r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", date, origin, seq)
           VALUES (?1, ?2, ?3, ?4, 'en', 'A title', ?5, ?6, ?7, 'provider', 0)"#,
    )
    .bind(id)
    .bind(kind)
    .bind(parent)
    .bind(root)
    .bind(format!("title {}", id.as_u128()))
    .bind(index)
    .bind(date)
    .execute(&mut **tx)
    .await
    .unwrap();
    for library in libraries {
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(library)
        .bind(id)
        .bind(parent)
        .bind(root)
        .bind(kind)
        .bind(i64::from(kind == "episode"))
        .execute(&mut **tx)
        .await
        .unwrap();
    }
}

fn day(offset: i64) -> String {
    let secs = i64::try_from(START).unwrap() + offset * DAY;
    context::time::date(secs.div_euclid(DAY))
}

async fn setup() -> (tempfile::TempDir, db::Db, Catalog, Arc<ManualClock>) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(START));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    library(&db, L1, 0).await;
    library(&db, L2, 1).await;
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'household', 0)")
        .bind(ACCOUNT)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for (n, p) in PROFILES.iter().enumerate() {
        add_profile(&db, *p, i64::try_from(n).unwrap()).await;
    }
    let mut tx = db.write().await.unwrap();
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for s in SHOWS {
        let show = show_id(s);
        work(&mut tx, show, "show", None, show, None, None, &[L1, L2]).await;
        // The fourth show has only specials.
        let seasons: &[i64] = if s == 4 { &[0] } else { &SEASONS };
        for &k in seasons {
            let season = season_id(s, k);
            work(&mut tx, season, "season", Some(show), show, Some(k), None, &[L1, L2]).await;
            for e in 0..EPISODES {
                let episode = episode_id(s, k, e);
                let date = match dice.roll(4) {
                    0 => None,
                    1 => Some(day(i64::try_from(dice.roll(3)).unwrap() + 1)),
                    _ => Some(day(-1 - i64::try_from(dice.roll(30)).unwrap())),
                };
                let here: &[Uuid] = match dice.roll(3) {
                    0 => &[L1],
                    1 => &[L2],
                    _ => &[L1, L2],
                };
                work(&mut tx, episode, "episode", Some(season), show, Some(i64::try_from(e).unwrap() + 1), date, here)
                    .await;
                sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'scanned', 0, 0)")
                    .bind(copy_id(episode))
                    .bind(episode)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
            }
        }
    }
    // A double episode: the second is in the first's file.
    sqlx::query("UPDATE copies SET part_of = ?1 WHERE id = ?2")
        .bind(copy_id(episode_id(2, 1, 0)))
        .bind(copy_id(episode_id(2, 1, 1)))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (dir, db, catalog, clock)
}

fn accesses() -> Vec<Access> {
    vec![
        Access::everything(),
        Access::new(Some(vec![L1]), Vec::new()),
        Access::new(None, vec![Rule { hidden: vec!["Scary".into()], ..Rule::default() }]),
        Access::new(Some(vec![L2]), vec![Rule { age: Some(12), unrated: true, ..Rule::default() }]),
    ]
}

/// Every episode there is now, by show.
async fn episodes(db: &db::Db) -> Vec<Uuid> {
    sqlx::query_scalar(r#"SELECT id FROM works WHERE kind = 'episode' ORDER BY id"#).fetch_all(db.read()).await.unwrap()
}

/// At a fixed step and access, the plain listings are the same for
/// both profiles. Compare each profile's watch sorts and filters with
/// those listings before making the next change. The states are read at
/// every step; the sorts, the filter and smart rules, which are asked by
/// place too, in one place at each step, in turn.
async fn check(catalog: &Catalog, access: &Access, step: usize, what: &str) -> usize {
    let shows = SHOWS.map(show_id);
    let mut compared = 0;
    let mut states = Vec::new();
    for profile in PROFILES {
        let kept = catalog.kept_watch_states(access, profile).await.unwrap();
        let worked_out = catalog.worked_out_watch_states(access, profile).await.unwrap();
        for (show, state) in &kept {
            let expected = worked_out.get(show).copied().unwrap_or_default();
            assert_eq!(*state, expected, "step {step} ({what}): show {show} kept for {profile} as {access:?}");
        }
        let read = catalog.show_watch(access, profile, &shows).await.unwrap();
        assert_eq!(read, worked_out, "step {step} ({what}): read for {profile} as {access:?}");
        // The counts are the same state's.
        let counts = catalog.show_counts(access, profile, &shows).await.unwrap();
        let expected: HashMap<_, _> = worked_out.iter().map(|(s, w)| (*s, w.counts())).collect();
        assert_eq!(counts, expected, "step {step} ({what}): counts for {profile} as {access:?}");
        compared += kept.values().filter(|w| w.episodes > 0).count();
        states.push((profile, worked_out));
    }
    // The sorts are by the same state, in a library or not, and leave out
    // no show the plain sort lists.
    let scope = [None, Some(vec![L1]), Some(vec![L2])][step % 3].clone();
    let listed = catalog.sort_keys(access, PROFILES[0], &shows, (WorksSort::Name, false), scope.clone()).await.unwrap();
    let mut plain: Vec<Uuid> = listed.keys().copied().collect();
    plain.sort();
    for &(profile, ref worked_out) in &states {
        for sort in [WorksSort::TimesWatched, WorksSort::LastPlayed, WorksSort::Watched] {
            let keys = catalog.sort_keys(access, profile, &shows, (sort, false), scope.clone()).await.unwrap();
            let mut sorted: Vec<Uuid> = keys.keys().copied().collect();
            sorted.sort();
            assert_eq!(sorted, plain, "step {step} ({what}): {sort:?} in {scope:?} for {profile} as {access:?}");
            for (show, place) in keys {
                let w = worked_out.get(&show).copied().unwrap_or_default();
                let expected = match sort {
                    WorksSort::TimesWatched => SortKey::Int(w.times_watched),
                    WorksSort::LastPlayed => w.last_watched.max(w.last_played).map_or(SortKey::Null, SortKey::Int),
                    _ => SortKey::Int(i64::from(w.watched())),
                };
                assert_eq!(place.key, expected, "step {step} ({what}): {sort:?} of {show} for {profile} as {access:?}");
            }
        }
    }
    let library = [L1, L2][step % 2];
    if access.sees_library(library) {
        // A show hidden whole by a rule isn't listed at all.
        let listed: Vec<Uuid> = catalog
            .library_works_filtered(access, library, None, 100, &WorksFilter::default())
            .await
            .unwrap()
            .items
            .iter()
            .map(|w| w.id)
            .collect();
        for &(profile, ref worked_out) in &states {
            for status in [WatchStatus::NotStarted, WatchStatus::Started, WatchStatus::Watched] {
                let filter = WorksFilter { watch: Some((profile, status)), ..WorksFilter::default() };
                let page = catalog.library_works_filtered(access, library, None, 100, &filter).await.unwrap();
                let mut found: Vec<Uuid> = page.items.iter().map(|w| w.id).collect();
                found.sort();
                let mut expected: Vec<Uuid> = shows
                    .iter()
                    .copied()
                    .filter(|s| worked_out.get(s).copied().unwrap_or_default().status() == status)
                    .collect();
                expected.retain(|s| listed.contains(s));
                expected.sort();
                assert_eq!(
                    found, expected,
                    "step {step} ({what}): {status:?} in {library} for {profile} as {access:?}"
                );
                assert_eq!(
                    page.total,
                    i64::try_from(expected.len()).unwrap(),
                    "step {step} ({what}): {status:?} total in {library} for {profile} as {access:?}"
                );
            }
        }
    }
    check_rules(catalog, access, step, what, &states).await;
    compared
}

/// Smart rules judge a show by the same state as the badge, the filter and
/// the sorts, in a library or not: what each finds is what the state says of
/// the shows a rule without conditions lists.
async fn check_rules(
    catalog: &Catalog,
    access: &Access,
    step: usize,
    what: &str,
    states: &[(Uuid, HashMap<Uuid, ShowWatch>)],
) {
    let scope = [RuleScope::Everywhere, RuleScope::Library(L1), RuleScope::Library(L2)][step % 3];
    let since = context::time::day_number(&day(-20)).unwrap() * DAY * 1000;
    type Meets<'a> = &'a dyn Fn(&ShowWatch) -> bool;
    let last = |w: &ShowWatch| w.last_watched.max(w.last_played);
    let conditions: [(serde_json::Value, Meets<'_>); 6] = [
        (json!({"field": "watch_state", "op": "is", "values": ["unwatched"]}), &|w| {
            w.status() == WatchStatus::NotStarted
        }),
        (json!({"field": "watch_state", "op": "is", "values": ["in_progress"]}), &|w| {
            w.status() == WatchStatus::Started
        }),
        (json!({"field": "watch_state", "op": "is", "values": ["watched"]}), &|w| w.status() == WatchStatus::Watched),
        (json!({"field": "times_watched", "op": "at_least", "values": [2]}), &|w| w.times_watched >= 2),
        (json!({"field": "times_watched", "op": "is", "values": [0]}), &|w| w.times_watched == 0),
        (json!({"field": "last_watched", "op": "after", "values": [day(-21)]}), &|w| {
            last(w).is_some_and(|at| at >= since)
        }),
    ];
    for (profile, state) in states {
        let listed = found_by(catalog, access, *profile, scope, &[]).await;
        for (condition, meets) in &conditions {
            let found = found_by(catalog, access, *profile, scope, std::slice::from_ref(condition)).await;
            let expected: Vec<Uuid> =
                listed.iter().copied().filter(|show| meets(&state.get(show).copied().unwrap_or_default())).collect();
            assert_eq!(found, expected, "step {step} ({what}): {condition} in {scope:?} for {profile} as {access:?}");
        }
    }
}

/// The shows a rule with `conditions` finds, by id.
async fn found_by(
    catalog: &Catalog,
    access: &Access,
    profile: Uuid,
    scope: RuleScope,
    conditions: &[serde_json::Value],
) -> Vec<Uuid> {
    let rule = SmartRule::parse(&json!({"version": 1, "kind": "show", "match": {"all": conditions}})).unwrap();
    let found = catalog.evaluate_rule(access, profile, &rule, scope, 0, 100).await.unwrap();
    let mut shows: Vec<Uuid> = found.items.iter().map(|w| w.id).collect();
    shows.sort();
    shows
}

#[tokio::test]
async fn kept_watch_states_stay_what_they_would_be_worked_out_as() {
    let (_dir, db, catalog, clock) = setup().await;
    let accesses = accesses();
    let mut dice = Dice(0x2545_f491_4f6c_dd1d);
    let stop = || false;
    let mut compared = 0;
    let mut kinds = HashSet::new();
    // Days gone by since the start, so dates ahead stay ahead.
    let mut gone = 0i64;
    // Measured with each trigger that removes kept states dropped in turn:
    // this many steps notice as many of them as 400 do. More with
    // BOSH_WATCH_STEPS, for a longer search.
    let usual = 160;
    let steps: usize = std::env::var("BOSH_WATCH_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(usual);
    for step in 0..steps {
        // Kept before the change, each profile for one of the accesses (a
        // reader with another works it out), so the change meets kept
        // states it must remove.
        for p in PROFILES {
            let filled = accesses[dice.roll(accesses.len())].clone();
            catalog.keep_watch_states(p, &filled, false, None, &stop).await.unwrap();
        }
        let profile = dice.pick(&PROFILES);
        let all = episodes(&db).await;
        let episode = dice.pick(&all);
        let what = match dice.roll(20) {
            0 | 1 => {
                let (mark, what) = match dice.roll(3) {
                    0 => (Mark::Unwatched, "an episode marked unwatched"),
                    _ => (Mark::Watched, "an episode marked watched"),
                };
                catalog.mark_watched(profile, episode, mark).await.unwrap();
                what
            }
            2 => {
                // A season, or a show, marked at once.
                let (s, k) = (dice.pick(&SHOWS), dice.pick(&SEASONS));
                let whole = dice.roll(2) == 0;
                let marks: Vec<(Uuid, Mark)> = all
                    .iter()
                    .filter(|e| {
                        let n = e.as_u128();
                        n / 1000 == s && (whole || (n % 1000 - 200) / 10 == u128::try_from(k).unwrap())
                    })
                    .map(|e| (*e, if dice.roll(4) == 0 { Mark::Unwatched } else { Mark::Watched }))
                    .collect();
                catalog.mark_many(profile, &marks).await.unwrap();
                if whole { "a show marked" } else { "a season marked" }
            }
            3 => {
                // A place kept, as a play does.
                let at = i64::try_from(START).unwrap() * 1000 + i64::try_from(step).unwrap();
                run(
                    &db,
                    "INSERT INTO progress (profile_id, work_id, edition_key, position, updated, seq)
                     VALUES (?1, ?2, '', 60000, CAST(?3 AS INTEGER), 0)
                     ON CONFLICT DO UPDATE SET updated = excluded.updated",
                    &[id(profile), id(episode), text(&at.to_string())],
                )
                .await;
                "a place kept"
            }
            4 => {
                // That one, or else another there is.
                run(
                    &db,
                    "DELETE FROM progress WHERE (profile_id, work_id) =
                       (SELECT profile_id, work_id FROM progress
                        ORDER BY profile_id = ?1 AND work_id = ?2 DESC, updated LIMIT 1)",
                    &[id(profile), id(episode)],
                )
                .await;
                "a place gone"
            }
            5 => {
                // History brought in: times and when, written straight.
                let at = (i64::try_from(START).unwrap() - i64::try_from(dice.roll(100)).unwrap() * DAY) * 1000;
                run(
                    &db,
                    "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
                     VALUES (?1, ?2, 1, 2, CAST(?3 AS INTEGER), 0)
                     ON CONFLICT DO UPDATE SET watched = 1, times_watched = times_watched + 2,
                                               last_watched = excluded.last_watched",
                    &[id(profile), id(episode), text(&at.to_string())],
                )
                .await;
                "history brought in"
            }
            6 => {
                let library = dice.pick(&[L1, L2]);
                run(
                    &db,
                    "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
                     SELECT ?1, id, parent_id, root_id, kind, 1 FROM works WHERE id = ?2
                     ON CONFLICT DO UPDATE SET copies = copies + 1",
                    &[id(library), id(episode)],
                )
                .await;
                run(
                    &db,
                    "INSERT OR IGNORE INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'scanned', 0, 0)",
                    &[id(copy_id(episode)), id(episode)],
                )
                .await;
                "a copy added"
            }
            7 => {
                let library = dice.pick(&[L1, L2]);
                run(
                    &db,
                    "UPDATE library_works SET copies = 0 WHERE library_id = ?1 AND work_id = ?2",
                    &[id(library), id(episode)],
                )
                .await;
                "a copy gone from a library"
            }
            8 => {
                run(
                    &db,
                    "DELETE FROM copies WHERE work_id = ?1 AND NOT EXISTS (SELECT 1 FROM copies c WHERE c.part_of = copies.id)",
                    &[id(episode)],
                )
                .await;
                run(&db, "DELETE FROM library_works WHERE work_id = ?1", &[id(episode)]).await;
                "an episode's copies gone"
            }
            9 | 18 => {
                let (date, what) = match dice.roll(3) {
                    0 => (None, "an episode's date taken away"),
                    1 => (Some(day(gone + i64::try_from(dice.roll(4)).unwrap() + 1)), "an episode dated ahead"),
                    _ => (Some(day(gone - i64::try_from(dice.roll(10)).unwrap())), "an episode dated"),
                };
                run(&db, "UPDATE works SET date = ?1 WHERE id = ?2", &[maybe(date.as_deref()), id(episode)]).await;
                what
            }
            10 | 11 => {
                // A day goes by: episodes air with no write.
                clock.advance(Duration::from_secs(86_400));
                gone += 1;
                "a day gone by"
            }
            12 => {
                let (a, b) = (dice.pick(&SHOWS), dice.pick(&SHOWS));
                let on = dice.pick(&[episode, season_id(a, 1), show_id(b)]);
                if dice.roll(2) == 0 {
                    run(
                        &db,
                        "INSERT OR IGNORE INTO work_tags (work_id, kind, value) SELECT id, 'label', 'Scary' FROM works WHERE id = ?1",
                        &[id(on)],
                    )
                    .await;
                    "a label put on"
                } else {
                    run(&db, "DELETE FROM work_tags WHERE work_id = ?1 AND kind = 'label'", &[id(on)]).await;
                    "a label taken off"
                }
            }
            13 => {
                let age = dice.pick(&[None, Some("6"), Some("16")]);
                run(&db, "UPDATE works SET min_age = CAST(?1 AS INTEGER) WHERE id = ?2", &[maybe(age), id(episode)])
                    .await;
                "an episode rated"
            }
            14 => {
                // Matched to another show: a merge, or a split.
                let s = dice.pick(&SHOWS);
                let k = if s == 4 { 0 } else { dice.pick(&SEASONS) };
                let (show, season) = (show_id(s), season_id(s, k));
                run(
                    &db,
                    "UPDATE works SET parent_id = ?1, root_id = ?2 WHERE id = ?3",
                    &[id(season), id(show), id(episode)],
                )
                .await;
                run(
                    &db,
                    "UPDATE library_works SET parent_id = ?1, root_id = ?2 WHERE work_id = ?3",
                    &[id(season), id(show), id(episode)],
                )
                .await;
                "an episode moved to another show"
            }
            15 => {
                let s = dice.pick(&[1u128, 2, 3]);
                let number = dice.pick(&[0i64, 1, 2, 5]);
                run(
                    &db,
                    r#"UPDATE works SET "index" = CAST(?1 AS INTEGER) WHERE id = ?2"#,
                    &[text(&number.to_string()), id(season_id(s, dice.pick(&SEASONS)))],
                )
                .await;
                let _ = s;
                "a season renumbered"
            }
            16 => {
                if dice.roll(2) == 0 {
                    run(&db, "DELETE FROM libraries WHERE id = ?1", &[id(L2)]).await;
                    library(&db, L2, 1).await;
                    "a library removed and added again"
                } else {
                    run(&db, "DELETE FROM copies WHERE work_id = ?1", &[id(episode)]).await;
                    run(&db, "DELETE FROM works WHERE id = ?1", &[id(episode)]).await;
                    "an episode removed"
                }
            }
            17 => {
                run(&db, "DELETE FROM profiles WHERE id = ?1", &[id(PROFILES[1])]).await;
                add_profile(&db, PROFILES[1], 1).await;
                "a profile removed and added again"
            }
            _ => {
                // The upkeep, for one of the accesses.
                let access = accesses[dice.roll(accesses.len())].clone();
                let everything = dice.roll(3) == 0;
                catalog.keep_watch_states(profile, &access, everything, None, &stop).await.unwrap();
                "kept again"
            }
        };
        kinds.insert(what);
        for access in &accesses {
            compared += check(&catalog, access, step, what).await;
        }
    }
    // Kept states were read and compared along the way, not only none.
    assert!(compared > 500, "{compared} kept states compared");
    assert!(steps < usual || kinds.len() == 23, "every kind of change was tried: {kinds:?}");
}

/// The triggers that remove kept states, and for each: what there is
/// before, and a change that makes the state another and that it alone
/// tells of.
const TRIGGERS: [(&str, &str, &str); 18] = [
    ("state_added", "", WATCHED),
    ("state_changed", WATCHED, "UPDATE work_states SET times_watched = 2"),
    ("state_removed", WATCHED, "DELETE FROM work_states"),
    ("progress_added", "", BEGUN),
    ("progress_changed", BEGUN, "UPDATE progress SET updated = updated + 1"),
    ("progress_removed", BEGUN, "DELETE FROM progress"),
    ("work_changed", "", "UPDATE works SET date = '2099-01-01' WHERE id = {episode}"),
    // Its copies go after it, so that nothing but the work's own row has
    // told of it.
    (
        "work_removed",
        "",
        "PRAGMA defer_foreign_keys = ON;
         DELETE FROM works WHERE id = {episode};
         DELETE FROM copies WHERE work_id = {episode}",
    ),
    ("library_work_added", "DELETE FROM library_works WHERE work_id = {episode}", LISTED),
    ("library_work_changed", "", "UPDATE library_works SET copies = 0 WHERE work_id = {episode}"),
    ("library_work_removed", "", "DELETE FROM library_works WHERE work_id = {episode}"),
    (
        "copy_added",
        "DELETE FROM copies WHERE work_id = {episode}",
        "INSERT INTO copies (id, work_id, origin, added, seq) VALUES ({copy}, {episode}, 'scanned', 0, 0)",
    ),
    ("copy_changed", "", "UPDATE copies SET part_of = {another copy} WHERE id = {copy}"),
    ("copy_removed", "", "DELETE FROM copies WHERE work_id = {episode}"),
    ("label_added", "", "INSERT INTO work_tags (work_id, kind, value) VALUES ({episode}, 'label', 'Scary')"),
    (
        "label_changed",
        "INSERT INTO work_tags (work_id, kind, value) VALUES ({episode}, 'label', 'Quiet')",
        "UPDATE work_tags SET value = 'Scary' WHERE work_id = {episode} AND kind = 'label'",
    ),
    (
        "label_removed",
        "INSERT INTO work_tags (work_id, kind, value) VALUES ({episode}, 'label', 'Scary')",
        "DELETE FROM work_tags WHERE work_id = {episode} AND kind = 'label'",
    ),
    ("profile_removed", WATCHED, "DELETE FROM profiles WHERE id = {profile}"),
];
const WATCHED: &str = "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
                       VALUES ({profile}, {episode}, 1, 1, 1000, 0)";
const BEGUN: &str = "INSERT INTO progress (profile_id, work_id, edition_key, position, updated, seq)
                     VALUES ({profile}, {episode}, '', 60000, 1000, 0)";
const LISTED: &str = "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
                      SELECT {library}, id, parent_id, root_id, kind, 1 FROM works WHERE id = {episode}";

/// Each is tried with the others gone. What the search above does writes
/// several tables at a time, as the server does, so another trigger often
/// covers for one that's missing.
#[tokio::test]
async fn each_trigger_removes_a_kept_state_by_itself() {
    let (profile, show, episode) = (PROFILES[0], show_id(1), episode_id(1, 1, 0));
    // Everything but what's labeled Scary.
    let access = &accesses()[2];
    let (dir, start, _, clock) = setup().await;
    run(&start, "UPDATE works SET date = '2020-01-01' WHERE kind = 'episode' AND root_id = ?1", &[id(show)]).await;
    let there: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'show_watch_%' ORDER BY name",
    )
    .fetch_all(start.read())
    .await
    .unwrap();
    for (trigger, before, change) in TRIGGERS {
        let path = dir.path().join(format!("{trigger}.db"));
        start.snapshot_to(&path).await.unwrap();
        let db = db::Db::open(&path).await.unwrap();
        let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
        let execute = async |sql: &str| {
            let blob = |id: Uuid| format!("x'{}'", id.simple());
            let sql = sql
                .replace("{profile}", &blob(profile))
                .replace("{episode}", &blob(episode))
                .replace("{copy}", &blob(copy_id(episode)))
                .replace("{another copy}", &blob(copy_id(episode_id(1, 1, 1))))
                .replace("{library}", &blob(L1));
            let mut tx = db.write().await.unwrap();
            if let Err(err) = sqlx::raw_sql(sqlx::AssertSqlSafe(sql.clone())).execute(&mut *tx).await {
                panic!("{trigger}: {sql}: {err}");
            }
            tx.commit().await.unwrap();
        };
        let state = async || catalog.worked_out_watch_states(access, profile).await.unwrap().get(&show).copied();

        let others = there.iter().filter(|name| **name != format!("show_watch_{trigger}"));
        execute(&others.map(|name| format!("DROP TRIGGER {name};")).collect::<String>()).await;
        execute(before).await;
        catalog.keep_watch_states(profile, access, true, None, &|| false).await.unwrap();
        let (kept, was) = (catalog.kept_watch_states(access, profile).await.unwrap(), state().await);
        assert_eq!(kept.get(&show).copied(), was, "{trigger}: kept to begin with");

        execute(change).await;
        assert_ne!(state().await, was, "{trigger}: the change matters");
        let kept = catalog.kept_watch_states(access, profile).await.unwrap();
        assert!(!kept.contains_key(&show), "{trigger}: the state kept from before is still there");
    }
    let mut tried = TRIGGERS.map(|(trigger, ..)| format!("show_watch_{trigger}"));
    tried.sort();
    assert_eq!(there, tried, "every one is tried");
}

#[tokio::test]
async fn a_kept_state_goes_stale_when_an_episode_airs() {
    let (_dir, db, catalog, clock) = setup().await;
    let access = Access::everything();
    let profile = PROFILES[0];
    let stop = || false;
    // Only tomorrow's episode is left of the first show to watch; the rest
    // aired, in both libraries.
    let tomorrow = episode_id(1, 1, 0);
    run(&db, "UPDATE works SET date = ?1 WHERE kind = 'episode' AND root_id = ?2", &[text(&day(-5)), id(show_id(1))])
        .await;
    run(&db, "UPDATE works SET date = ?1 WHERE id = ?2", &[text(&day(1)), id(tomorrow)]).await;
    let all = episodes(&db).await;
    let marks: Vec<(Uuid, Mark)> =
        all.iter().filter(|e| e.as_u128() / 1000 == 1 && **e != tomorrow).map(|e| (*e, Mark::Watched)).collect();
    catalog.mark_many(profile, &marks).await.unwrap();
    catalog.keep_watch_states(profile, &access, false, None, &stop).await.unwrap();
    let before = catalog.show_watch(&access, profile, &[show_id(1)]).await.unwrap()[&show_id(1)];
    assert!(catalog.kept_watch_states(&access, profile).await.unwrap().contains_key(&show_id(1)));

    // At 11:06 UTC it's already tomorrow in Kiritimati. The same cache
    // must also miss when the server goes back to yesterday.
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    context.set_zone(context::Zone::named("Pacific/Kiritimati").unwrap());
    let east = Catalog::new(context, db.clone());
    assert!(!east.kept_watch_states(&access, profile).await.unwrap().contains_key(&show_id(1)));
    assert_eq!(east.show_watch(&access, profile, &[show_id(1)]).await.unwrap()[&show_id(1)].files, before.files + 1);
    east.keep_watch_states(profile, &access, false, None, &stop).await.unwrap();
    assert_eq!(catalog.show_watch(&access, profile, &[show_id(1)]).await.unwrap()[&show_id(1)], before);
    catalog.keep_watch_states(profile, &access, false, None, &stop).await.unwrap();

    clock.advance(Duration::from_secs(86_400));
    assert!(!catalog.kept_watch_states(&access, profile).await.unwrap().contains_key(&show_id(1)), "stale now");
    let after: ShowWatch = catalog.show_watch(&access, profile, &[show_id(1)]).await.unwrap()[&show_id(1)];
    assert_eq!(after.files, before.files + 1, "the episode aired counts");
    assert_eq!(after.files_watched, before.files_watched);
    assert_eq!(after, catalog.worked_out_watch_states(&access, profile).await.unwrap()[&show_id(1)]);
}

#[tokio::test]
async fn a_kept_state_goes_when_an_episode_is_dated_ahead() {
    let (_dir, db, catalog, _clock) = setup().await;
    let access = Access::everything();
    let profile = PROFILES[0];
    let stop = || false;
    let episode = episode_id(1, 1, 0);
    run(&db, "UPDATE works SET date = ?1 WHERE kind = 'episode' AND root_id = ?2", &[text(&day(-5)), id(show_id(1))])
        .await;
    catalog.keep_watch_states(profile, &access, false, None, &stop).await.unwrap();
    let before = catalog.kept_watch_states(&access, profile).await.unwrap()[&show_id(1)];
    run(&db, "UPDATE works SET date = ?1 WHERE id = ?2", &[text(&day(2)), id(episode)]).await;
    assert!(!catalog.kept_watch_states(&access, profile).await.unwrap().contains_key(&show_id(1)));
    let after = catalog.show_watch(&access, profile, &[show_id(1)]).await.unwrap()[&show_id(1)];
    assert_eq!(after.episodes + 1, before.episodes, "the episode no longer counts");
}

#[tokio::test]
async fn specials_give_way_only_to_numbered_episodes_the_viewer_can_count() {
    let (_dir, db, catalog, clock) = setup().await;
    let profile = PROFILES[0];
    let show = show_id(1);
    let special = episode_id(1, 0, 0);
    let numbered = episode_id(1, 1, 0);
    run(&db, "UPDATE works SET date = ?1 WHERE root_id = ?2 AND kind = 'episode'", &[text(&day(2)), id(show)]).await;
    run(&db, "UPDATE works SET date = NULL WHERE id = ?1", &[id(special)]).await;
    run(&db, "UPDATE works SET date = ?1, min_age = 18 WHERE id = ?2", &[text(&day(1)), id(numbered)]).await;
    catalog.mark_watched(profile, special, Mark::Watched).await.unwrap();
    let all = Access::everything();
    let limited = Access::new(None, vec![Rule { age: Some(12), unrated: true, ..Rule::default() }]);
    let read = async |access: &Access| catalog.show_watch(access, profile, &[show]).await.unwrap()[&show];
    let before = read(&all).await;
    assert_eq!((before.episodes, before.files_watched, before.seasons), (1, 1, 1));
    catalog.keep_watch_states(profile, &all, false, None, &|| false).await.unwrap();
    clock.advance(Duration::from_secs(86_400));
    let after = read(&all).await;
    assert_eq!((after.episodes, after.files_watched, after.seasons), (1, 0, 2));
    assert_eq!(after.last_watched, None);
    catalog.keep_watch_states(profile, &all, false, None, &|| false).await.unwrap();
    assert_eq!(read(&limited).await, before);
    assert_eq!(read(&all).await, after);
}

#[tokio::test]
async fn a_change_while_upkeep_waits_for_the_writer_is_counted() {
    let (_dir, db, catalog, _) = setup().await;
    let profile = PROFILES[0];
    let access = Access::everything();
    let mut tx = db.write().await.unwrap();
    let change = async {
        // Upkeep has picked the shows from its reader, but can't write yet.
        while db.waiting_to_write() == 0 {
            tokio::task::yield_now().await;
        }
        sqlx::query("UPDATE works SET date = ?1 WHERE root_id = ?2 AND kind = 'episode'")
            .bind(day(1))
            .bind(show_id(1))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let pass = catalog.keep_watch_states(profile, &access, false, None, &|| false);
    tokio::pin!(pass);
    tokio::select! {
        _ = &mut pass => panic!("the writer is held"),
        () = change => {}
    }
    assert_eq!(pass.await.unwrap().written, 4);
    assert_eq!(catalog.kept_watch_states(&access, profile).await.unwrap()[&show_id(1)].episodes, 0);
    assert!(catalog.show_watch(&access, profile, &[show_id(1)]).await.unwrap().is_empty());
}

#[tokio::test]
async fn upkeep_checks_a_long_show_in_its_own_write() {
    let (_dir, db, catalog, _) = setup().await;
    let profile = PROFILES[0];
    let access = Access::everything();
    // Even episodes without copies count toward the size of a write.
    run(
        &db,
        "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n < 5000)
         INSERT INTO works(id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
         SELECT unhex(printf('%032x', 10000+n)), 'episode', ?1, ?2, 'en', 'Extra', 'Extra', 'provider', n FROM numbers",
        &[id(season_id(1, 1)), id(show_id(1))],
    )
    .await;
    for everything in [false, true] {
        let started = AtomicBool::new(false);
        let stop = || started.swap(true, Ordering::Relaxed);
        let first = catalog.keep_watch_states(profile, &access, everything, None, &stop).await.unwrap();
        assert!(first.stopped);
        assert_eq!(first.after, Some(show_id(1)));
        assert_eq!(first.written, u64::from(!everything));
        let rest = catalog.keep_watch_states(profile, &access, everything, first.after, &|| false).await.unwrap();
        assert_eq!(rest.after, Some(show_id(4)));
        assert_eq!(rest.written, if everything { 0 } else { 3 });
    }
}

#[tokio::test]
async fn upkeep_resumes_past_a_full_batch_including_the_first_possible_id() {
    let (_dir, db, catalog, _) = setup().await;
    let mut tx = db.write().await.unwrap();
    for n in 0..200 {
        let show = Uuid::from_u128(n);
        work(&mut tx, show, "show", None, show, None, None, &[]).await;
    }
    tx.commit().await.unwrap();
    let profile = PROFILES[0];
    let access = Access::everything();
    for everything in [false, true] {
        let started = AtomicBool::new(false);
        let stop = || started.swap(true, Ordering::Relaxed);
        let first = catalog.keep_watch_states(profile, &access, everything, None, &stop).await.unwrap();
        assert!(first.stopped);
        assert_eq!(first.after, Some(Uuid::from_u128(199)));
        assert_eq!(first.written, if everything { 0 } else { 200 });
        let rest = catalog.keep_watch_states(profile, &access, everything, first.after, &|| false).await.unwrap();
        assert!(!rest.stopped);
        assert_eq!(rest.after, Some(show_id(4)));
        assert_eq!(rest.written, if everything { 0 } else { 4 });
    }
}

#[tokio::test]
async fn a_pass_goes_on_after_the_show_it_stopped_after() {
    let (_dir, db, catalog, _clock) = setup().await;
    let access = Access::everything();
    let profile = PROFILES[0];
    let from = Some((profile, Some(show_id(2))));
    catalog.keep_all_watch_states(&catalog::SeesEverything, false, from, &|| false).await.unwrap();
    let kept = catalog.kept_watch_states(&access, profile).await.unwrap();
    let mut shows: Vec<Uuid> = kept.keys().copied().collect();
    shows.sort();
    assert_eq!(shows, vec![show_id(3), show_id(4)], "only the shows after the second");
    // A pass over every show goes on after it too, rewriting none before.
    catalog.keep_watch_states(profile, &access, false, None, &|| false).await.unwrap();
    run(&db, "UPDATE show_watch SET episodes = 99 WHERE profile_id = ?1", &[id(profile)]).await;
    let pass = catalog.keep_watch_states(profile, &access, true, Some(show_id(2)), &|| false).await.unwrap();
    assert_eq!(pass.written, 2, "the two after the second, which were wrong");
    let kept = catalog.kept_watch_states(&access, profile).await.unwrap();
    assert_eq!((kept[&show_id(1)].episodes, kept[&show_id(2)].episodes), (99, 99), "the first two left as they were");
    assert!(kept[&show_id(3)].episodes != 99 && kept[&show_id(4)].episodes != 99);
    // A pass stopped at once says where it was, to go on from.
    let stopped = catalog.keep_all_watch_states(&catalog::SeesEverything, true, from, &|| true).await.unwrap();
    assert_eq!(stopped.stopped_at, from);
}

#[tokio::test]
async fn home_reuses_a_kept_count_only_when_it_sees_the_same_libraries_of_the_show() {
    let (_dir, db, catalog, _) = setup().await;
    let profile = PROFILES[0];
    let show = show_id(1);
    let both = Access::new(Some(vec![L1, L2]), Vec::new());
    let one = Access::new(Some(vec![L1]), Vec::new());
    let expected = catalog.show_watch(&one, profile, &[show]).await.unwrap();
    catalog.keep_watch_states(profile, &Access::everything(), true, None, &|| false).await.unwrap();
    // A recognizable count proves the reader used the stored row.
    run(&db, "UPDATE show_watch SET episodes = 999 WHERE profile_id = ?1 AND show_id = ?2", &[id(profile), id(show)])
        .await;
    assert_eq!(catalog.show_watch(&both, profile, &[show]).await.unwrap()[&show].episodes, 999);
    assert_eq!(catalog.show_watch(&one, profile, &[show]).await.unwrap(), expected);
}
