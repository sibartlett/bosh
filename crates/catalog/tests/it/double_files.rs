//! A double file goes by the copies the profile sees, everywhere it's listed
//! (catalog.md#copies): its second episode is in its first's row unless it has
//! a file of its own there, in every list, count, search, rule and Next up.

#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use catalog::{
    Access, AlsoInRow, Catalog, EpisodesOf, LibraryOrder, LibraryPlace, Mark, NewCollection, PlayedTo, Rule, RuleScope,
    Search, ShowEpisode, SmartRule, SortKey, WatchStatus, WorksFilter, WorksQuery, WorksSort,
};
use context::{Context, ManualClock, SeededRandom};
use serde_json::json;
use uuid::Uuid;

const PROFILE: Uuid = Uuid::from_u128(4000);
/// Two libraries, each with a folder of the same id: one with the double
/// file, one with each of its episodes in a file of its own.
const DOUBLE: Uuid = Uuid::from_u128(1);
const APART: Uuid = Uuid::from_u128(2);
const SHOW: Uuid = Uuid::from_u128(200);
const SEASON: Uuid = Uuid::from_u128(201);
/// The double file's two, and one after them, in a file of its own in each
/// library.
const FIRST: Uuid = Uuid::from_u128(211);
const SECOND: Uuid = Uuid::from_u128(212);
const THIRD: Uuid = Uuid::from_u128(213);
/// The files, and the copies of the same ids.
const BOTH_FILE: Uuid = Uuid::from_u128(301);
const FIRST_FILE: Uuid = Uuid::from_u128(302);
const SECOND_FILE: Uuid = Uuid::from_u128(303);
const THIRD_FILE: Uuid = Uuid::from_u128(304);
/// How long each file runs, and a place part way through it.
const HOUR: i64 = 3_600_000;
const PART_WAY: i64 = 600_000;

struct Fixture {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
}

fn blob(id: Uuid) -> String {
    format!("x'{}'", id.simple())
}

/// The show, with the second episode's own file in `library`.
async fn fixture(library: Uuid) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let mut sql = format!(
        "INSERT INTO accounts (id, name, created) VALUES (x'01', 'household', 0);
         INSERT INTO profiles (id, account_id, name, role, main, created) VALUES ({}, x'01', 'P', 3, 1, 0);",
        blob(PROFILE)
    );
    for library in [DOUBLE, APART].map(blob) {
        sql += &format!(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES ({library}, 'Library', 'shows', 1, 'en', 'US', 0, 0);
             INSERT INTO locations (id, library_id, connection_id, root, position)
             VALUES ({library}, {library}, {library}, '/', 1);"
        );
    }
    for (id, kind, parent, title, number) in [
        (SHOW, "show", None, "Show", 1),
        (SEASON, "season", Some(SHOW), "Season", 1),
        (FIRST, "episode", Some(SEASON), "First", 1),
        (SECOND, "episode", Some(SEASON), "Second", 2),
        (THIRD, "episode", Some(SEASON), "Third", 3),
    ] {
        sql += &format!(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", year, origin, seq)
             VALUES ({}, '{kind}', {}, {}, 'en', '{title}', lower('{title}'), {number}, 2000 + {number}, 'provider', 0);",
            blob(id),
            parent.map_or("NULL".into(), blob),
            blob(SHOW)
        );
    }
    let files = [
        (BOTH_FILE, DOUBLE, FIRST),
        (FIRST_FILE, APART, FIRST),
        (SECOND_FILE, library, SECOND),
        (THIRD_FILE, DOUBLE, THIRD),
        (Uuid::from_u128(305), APART, THIRD),
    ];
    for (file, library, work) in files {
        let (n, id) = (file.as_u128(), blob(file));
        sql += &format!(
            "INSERT INTO files (id, location_id, path, size, change_seq, added, missing_since)
             VALUES ({id}, {}, '{n}.mkv', 1, 0, 0, 1);
             INSERT INTO copies (id, work_id, origin, added, seq) VALUES ({id}, {}, 'scanned', {n}, 0);
             INSERT INTO copy_parts (copy_id, position, file_id) VALUES ({id}, 1, {id});",
            blob(library),
            blob(work)
        );
    }
    sql += &format!(
        "INSERT INTO copies (id, work_id, origin, added, seq, part_of) VALUES (x'00000000000000000000000000000002', {}, 'scanned', 301, 0, {file});
         INSERT INTO copy_parts (copy_id, position, file_id) VALUES (x'00000000000000000000000000000002', 1, {file});",
        blob(SECOND),
        file = blob(BOTH_FILE)
    );
    let mut tx = db.write().await.unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    // Found again, which counts them in their libraries.
    catalog.files_returned(&files.map(|(file, ..)| file)).await.unwrap();
    Fixture { _dir: dir, clock, db, catalog }
}

impl Fixture {
    async fn listed(&self, access: &Access, query: WorksQuery) -> Vec<Uuid> {
        let query = WorksQuery { kinds: vec!["episode".into()], limit: 10, ..query };
        let page = self.catalog.query_works(access, &query).await.unwrap();
        assert_eq!(page.total, i64::try_from(page.items.len()).unwrap());
        page.items.into_iter().map(|w| w.id).collect()
    }

    /// The show's episodes as each list has them for `access`: the second in
    /// a row of its own, or its first's.
    async fn lists(&self, access: &Access, apart: bool) {
        self.lists_as(access, &[(FIRST, None), (SECOND, (!apart).then_some(FIRST)), (THIRD, None)]).await;
    }

    /// The show's episodes `access` sees as each list has them: `rows`, each
    /// with the one whose row it's in where that's another's.
    async fn lists_as(&self, access: &Access, rows: &[(Uuid, Option<Uuid>)]) {
        let own: Vec<Uuid> = rows.iter().filter(|(_, follows)| follows.is_none()).map(|(id, _)| *id).collect();
        let catalog = &self.catalog;

        let season = catalog.season_episodes(access, SHOW, 1).await.unwrap();
        let season = season.map(|(_, episodes)| episodes).unwrap_or_default();
        assert_eq!(season.iter().map(|e| (e.id, e.follows)).collect::<Vec<_>>(), rows, "a season's page");
        let episodes = catalog.show_episodes(access, PROFILE, SHOW).await.unwrap();
        assert_eq!(episodes.iter().map(|e| (e.id, e.follows)).collect::<Vec<_>>(), rows, "Next up's");
        let batch = catalog.shows_episodes_for(SHOW, &[(PROFILE, access)]).await.unwrap();
        assert_eq!(batch, [(PROFILE, episodes)], "many profiles'");

        let libraries: Vec<Uuid> = [DOUBLE, APART].into_iter().filter(|id| access.sees_library(*id)).collect();
        let ids = [FIRST, SECOND, THIRD];
        // By its id, one not seen is as one that isn't there.
        let seen: HashSet<Uuid> = rows.iter().map(|(id, _)| *id).collect();
        assert_eq!(catalog.sees_all(access, &ids).await.unwrap(), seen);
        // Nor one hidden as gone, but that its record is kept for a day.
        assert!(catalog.keeps_all(access, &ids).await.unwrap().is_superset(&seen));
        for id in ids {
            assert_eq!(catalog.sees(access, id).await.unwrap(), seen.contains(&id), "{id}");
            assert_eq!(catalog.work_to_play(access, id).await.unwrap().is_some(), seen.contains(&id), "{id}");
        }
        let mut of = vec![EpisodesOf::Show(SHOW), EpisodesOf::Season(SEASON), EpisodesOf::Ids(&ids)];
        // The library that has only some of them has its own list.
        of.extend(libraries.iter().filter(|id| **id == DOUBLE).map(|id| EpisodesOf::Library(*id)));
        for of in of {
            let listed = catalog.episodes(access, of, false, None, None).await.unwrap();
            assert_eq!(listed.iter().map(|e| (e.id, e.follows)).collect::<Vec<_>>(), rows, "{of:?}");
        }
        let year = |id: &Uuid| 2001 + i64::try_from(ids.iter().position(|of| of == id).unwrap()).unwrap();
        for libraries in [None, Some(vec![DOUBLE])].into_iter().filter(|_| access.sees_library(DOUBLE)) {
            let query = WorksQuery { libraries: libraries.clone(), sort: WorksSort::Place, ..WorksQuery::default() };
            assert_eq!(self.listed(access, query).await, own, "in {libraries:?}");
            let kinds = ["episode".to_owned()];
            let years = catalog.query_filters(access, &kinds, libraries.as_deref()).await.unwrap().years;
            assert_eq!(years, own.iter().map(year).collect::<Vec<_>>(), "the years in {libraries:?}");
        }
        // A row's name has the numbers of the rest in it ("E1–2").
        let mut numbers: HashMap<Uuid, Vec<i64>> = HashMap::new();
        for (id, follows) in rows {
            if let Some(first) = follows {
                numbers.entry(*first).or_default().push(year(id) - 2000);
            }
        }
        let of = |also: &[AlsoInRow]| also.iter().map(|also| also.number).collect::<Vec<_>>();
        let also = catalog.also_in_row(access, &ids).await.unwrap();
        assert_eq!(also.iter().map(|(id, also)| (*id, of(also))).collect::<HashMap<_, _>>(), numbers);
        let places = catalog.episode_places(access, &ids).await.unwrap();
        for id in &own {
            let also = numbers.get(id).cloned().unwrap_or_default();
            assert_eq!(of(&places[id].also), also);
            assert_eq!(catalog.queue_titles(access, &[*id]).await.unwrap()[0].also_episodes, also);
        }

        let (within, total) = catalog.works_within(access, &[SHOW], &["episode"], true, 0, 10).await.unwrap();
        assert_eq!(within.into_iter().map(|(_, id)| id).collect::<Vec<_>>(), own, "in a list with the show");
        assert_eq!(total, i64::try_from(own.len()).unwrap());
        for scope in [RuleScope::Everywhere, RuleScope::Library(DOUBLE)] {
            if !access.sees_library(DOUBLE) && scope != RuleScope::Everywhere {
                continue;
            }
            let rule = json!({ "version": 1, "kind": "episode", "match": { "all": [] } });
            let rule = SmartRule::parse(&rule).unwrap();
            let found = catalog.evaluate_rule(access, PROFILE, &rule, scope, 0, 10).await.unwrap();
            assert_eq!(found.items.iter().map(|w| w.id).collect::<Vec<_>>(), own, "a rule's in {scope:?}");
        }
        let search = Search::new(catalog.clone(), jobs::CpuPool::new(1));
        search.build().await.unwrap();
        // A search finds each on its own by its name, and the row it's in by
        // the names of the rest of the file; never by one that isn't seen.
        for (id, name) in [(FIRST, "first"), (SECOND, "second"), (THIRD, "third")] {
            let row = rows.iter().find(|(of, _)| *of == id);
            for sort in [WorksSort::Name, WorksSort::Nearest] {
                let query = WorksQuery { search: Some(name.into()), sort, ..WorksQuery::default() };
                let found = self.listed(access, query).await;
                let Some((_, follows)) = row else {
                    assert_eq!(found, [] as [Uuid; 0], "{name}");
                    continue;
                };
                assert!(found.contains(&follows.unwrap_or(id)), "{name}: {found:?}");
                assert_eq!(found.contains(&id), follows.is_none(), "{name}: {found:?}");
            }
            // The web client's lists the row alone, also through a slip.
            for query in [name, &name.replace('d', "f").replace("rst", "rts")] {
                let found = search.works(query, PROFILE, access, 10).await.unwrap();
                let expected: Vec<Uuid> = row.iter().map(|(_, follows)| follows.unwrap_or(id)).collect();
                assert_eq!(found.iter().map(|w| w.id).collect::<Vec<_>>(), expected, "{query}");
            }
        }
    }

    /// What the show's watch state says once its first and third are
    /// watched, kept or worked out, with every reader of it.
    async fn counts(&self, access: &Access, apart: bool) {
        let catalog = &self.catalog;
        let state = catalog.show_watch(access, PROFILE, &[SHOW]).await.unwrap()[&SHOW];
        assert_eq!((state.episodes, state.episodes_watched), (3, 2));
        assert_eq!((state.files, state.files_watched), (if apart { 3 } else { 2 }, 2));
        assert_eq!(state, catalog.worked_out_watch_states(access, PROFILE).await.unwrap()[&SHOW]);
        let status = if apart { WatchStatus::Started } else { WatchStatus::Watched };
        assert_eq!(state.status(), status);
        for library in [DOUBLE, APART].into_iter().filter(|id| access.sees_library(*id)) {
            let filter = WorksFilter { watch: Some((PROFILE, status)), ..WorksFilter::default() };
            let page = catalog.library_works_filtered(access, library, None, 10, &filter).await.unwrap();
            assert_eq!(page.items.iter().map(|w| w.id).collect::<Vec<_>>(), [SHOW], "{status:?} in {library}");
        }
        let watched = (WorksSort::Watched, false);
        let keys = catalog.sort_keys(access, PROFILE, &[SHOW, SEASON], watched, None).await.unwrap();
        for work in [SHOW, SEASON] {
            assert_eq!(keys[&work].key, SortKey::Int(i64::from(!apart)), "{work}");
        }
        let rule = |field: &str, values: serde_json::Value| {
            let when = json!([{ "field": field, "op": "is", "values": values }]);
            SmartRule::parse(&json!({ "version": 1, "kind": "show", "match": { "all": when } })).unwrap()
        };
        let state = if apart { "in_progress" } else { "watched" };
        for rule in [rule("watch_state", json!([state])), rule("times_watched", json!([2]))] {
            let found = catalog.evaluate_rule(access, PROFILE, &rule, RuleScope::Everywhere, 0, 10).await.unwrap();
            assert_eq!(found.items.iter().map(|w| w.id).collect::<Vec<_>>(), [SHOW]);
        }
    }

    async fn mark(&self, episode: Uuid) {
        self.catalog.mark_watched(PROFILE, episode, Mark::Watched).await.unwrap();
    }

    /// Played `episode`, from `copy`, to `position` of its hour, a minute
    /// after the last.
    async fn play(&self, episode: Uuid, copy: Uuid, position: i64) {
        self.clock.advance(Duration::from_secs(60));
        let played = PlayedTo {
            profile: PROFILE,
            work: episode,
            copy,
            edition_key: String::new(),
            position,
            duration: Some(HOUR),
            credits: None,
        };
        self.catalog.played_to(&played).await.unwrap();
    }

    /// Continue Watching's card (the episode, and whether it's begun rather
    /// than resumed), on Home and in each library's row, where the second is
    /// on its own (`apart`) and where it's in its first's row (`joined`); and
    /// which of the two begin when come to in turn, which is the same for all.
    async fn goes_on(&self, apart: Option<(Uuid, bool)>, joined: Option<(Uuid, bool)>, begin: &[Uuid]) {
        for (access, own) in &profiles() {
            let card = if *own { apart } else { joined };
            let libraries = [DOUBLE, APART].into_iter().filter(|id| access.sees_library(*id));
            let rows = libraries.map(|id| Access::new(Some(vec![id]), Vec::new()));
            for here in std::iter::once(access.clone()).chain(rows) {
                let cards = self.catalog.continue_watching(&here, access, PROFILE, 10).await.unwrap();
                let cards: Vec<_> = cards.iter().map(|c| (c.work, c.next)).collect();
                assert_eq!(cards, card.into_iter().collect::<Vec<_>>(), "{:?} of {access:?}", here.libraries());
            }
            let data = self.catalog.people_data(PROFILE, &[FIRST, SECOND]).await.unwrap();
            let found = self.catalog.begin_in_turn(access, PROFILE, &data).await.unwrap();
            assert_eq!(found, begin.iter().copied().collect(), "{access:?}");
        }
    }

    async fn keep(&self, access: &Access) {
        self.catalog.keep_watch_states(PROFILE, access, false, None, &|| false).await.unwrap();
        let kept = self.catalog.kept_watch_states(access, PROFILE).await.unwrap();
        assert!(kept.contains_key(&SHOW));
    }
}

/// Each profile's libraries, and whether the second episode is on its own
/// there.
fn profiles() -> [(Access, bool); 4] {
    let of = |libraries: &[Uuid]| Access::new(Some(libraries.to_vec()), Vec::new());
    [(Access::everything(), true), (of(&[DOUBLE, APART]), true), (of(&[DOUBLE]), false), (of(&[APART]), true)]
}

#[tokio::test]
async fn every_list_has_a_double_files_second_by_the_copies_a_profile_sees() {
    let f = fixture(APART).await;
    for (access, apart) in &profiles() {
        f.lists(access, *apart).await;
    }
}

/// Every way a profile's limits hide `episode` and not the others.
async fn hide(f: &Fixture, episode: Uuid) -> [Rule; 2] {
    let mut tx = f.db.write().await.unwrap();
    let sql = format!(
        "INSERT INTO work_tags (work_id, kind, value, position) VALUES ({episode}, 'label', 'Scary', 0);
         UPDATE works SET min_age = CASE id WHEN {episode} THEN 16 ELSE 8 END;",
        episode = blob(episode)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    [Rule { hidden: vec!["scary".into()], ..Rule::default() }, Rule { age: Some(12), ..Rule::default() }]
}

/// `access`'s libraries, with `rule`.
fn under(access: &Access, rule: &Rule) -> Access {
    Access::new(access.libraries().map(<[_]>::to_vec), vec![rule.clone()])
}

/// The file holds the third too, which has no other.
async fn three_in_one(f: &Fixture) {
    let mut tx = f.db.write().await.unwrap();
    let sql = format!(
        "DELETE FROM copies WHERE work_id = {third};
         INSERT INTO copies (id, work_id, origin, added, seq, part_of) VALUES (x'00000000000000000000000000000003', {third}, 'scanned', 301, 0, {file});
         INSERT INTO copy_parts (copy_id, position, file_id) VALUES (x'00000000000000000000000000000003', 1, {file});",
        third = blob(THIRD),
        file = blob(BOTH_FILE)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    f.catalog.files_returned(&[BOTH_FILE, THIRD_FILE, Uuid::from_u128(305)]).await.unwrap();
}

/// A file is hidden with any one of its episodes, the first, the middle or
/// the last: the others are there only by a file of their own, in every list,
/// count, search, rule and by their id.
#[tokio::test]
async fn a_file_is_hidden_with_any_one_of_its_episodes() {
    for (three, hidden) in [(false, FIRST), (false, SECOND), (true, FIRST), (true, SECOND), (true, THIRD)] {
        let f = fixture(APART).await;
        let rules = hide(&f, hidden).await;
        if three {
            three_in_one(&f).await;
        }
        for (access, rule) in profiles().iter().flat_map(|(access, _)| rules.iter().map(move |rule| (access, rule))) {
            // The other library alone has nothing of the third then.
            if three && !access.sees_library(DOUBLE) {
                continue;
            }
            // The first two have files of their own in the other library,
            // and the third in both unless it's in the file.
            let own = |id: &Uuid| if *id == THIRD { !three } else { access.sees_library(APART) };
            let seen = [FIRST, SECOND, THIRD].into_iter().filter(|id| *id != hidden && own(id));
            let rows: Vec<_> = seen.map(|id| (id, None)).collect();
            let access = under(access, rule);
            f.lists_as(&access, &rows).await;
            let kept = f.catalog.keeps_all(&access, &[FIRST, SECOND, THIRD]).await.unwrap();
            assert_eq!(kept, rows.iter().map(|(id, _)| *id).collect());
        }
    }
}

/// Limits that hide none of them change nothing.
#[tokio::test]
async fn a_file_whose_episodes_are_all_allowed_is_listed_as_without_limits() {
    let f = fixture(APART).await;
    hide(&f, FIRST).await;
    let allowing = Rule { age: Some(16), hidden: vec!["Sad".into()], ..Rule::default() };
    for (access, apart) in &profiles() {
        f.lists(&under(access, &allowing), *apart).await;
    }
}

/// A file of its own that has gone doesn't show an episode whose other file
/// is hidden, and does once it's back.
#[tokio::test]
async fn an_episodes_own_file_shows_it_only_while_its_there() {
    let f = fixture(DOUBLE).await;
    let [rule, _] = hide(&f, FIRST).await;
    let access = under(&Access::everything(), &rule);
    f.lists_as(&access, &[(SECOND, None), (THIRD, None)]).await;
    f.catalog.files_missing(&[SECOND_FILE]).await.unwrap();
    f.lists_as(&access, &[(THIRD, None)]).await;
    // For the day its record is kept, what was downloaded from it stays.
    let kept = f.catalog.keeps_all(&access, &[FIRST, SECOND, THIRD]).await.unwrap();
    assert_eq!(kept, [SECOND, THIRD].into());
    let plays = f.catalog.work_to_play_kept(&access, SECOND).await.unwrap().unwrap();
    assert_eq!(plays.copies.iter().map(|c| c.id).collect::<Vec<_>>(), [SECOND_FILE]);
    assert!(f.catalog.work_to_play_kept(&access, FIRST).await.unwrap().is_none());
    f.catalog.files_returned(&[SECOND_FILE]).await.unwrap();
    f.lists_as(&access, &[(SECOND, None), (THIRD, None)]).await;
    // It plays by that file alone, and with no other.
    assert_eq!(f.catalog.played_with_seen(&access, SECOND).await.unwrap(), [] as [Uuid; 0]);
    let with = f.catalog.always_play_with(&access, &[SECOND, THIRD]).await.unwrap();
    assert!(with.values().all(Vec::is_empty), "{with:?}");
    let plays = f.catalog.work_to_play(&access, SECOND).await.unwrap().unwrap();
    assert_eq!(plays.copies.iter().map(|c| c.id).collect::<Vec<_>>(), [SECOND_FILE]);
}

/// A library's own row has an episode seen by its file in another, as Home
/// and the show's page do.
#[tokio::test]
async fn a_librarys_row_has_an_episode_seen_by_a_file_in_another() {
    let f = fixture(APART).await;
    let [rule, _] = hide(&f, FIRST).await;
    let access = under(&Access::new(Some(vec![DOUBLE, APART]), Vec::new()), &rule);
    f.play(SECOND, SECOND_FILE, HOUR / 2).await;
    for here in [access.clone(), access.narrowed(vec![DOUBLE]), access.narrowed(vec![APART])] {
        let cards = f.catalog.continue_watching(&here, &access, PROFILE, 10).await.unwrap();
        assert_eq!(cards.iter().map(|c| (c.work, c.next)).collect::<Vec<_>>(), [(SECOND, false)], "{here:?}");
    }
}

/// The counts kept for a show go once a file of its own that shows an
/// episode goes, or comes back, though its library keeps the hidden one.
#[tokio::test]
async fn kept_counts_follow_an_episodes_own_file() {
    let f = fixture(DOUBLE).await;
    // The file's first is the one with a file of its own.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE files SET location_id = ?1 WHERE id = ?2")
        .bind(DOUBLE)
        .bind(FIRST_FILE)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    f.catalog.files_returned(&[FIRST_FILE]).await.unwrap();
    let [rule, _] = hide(&f, SECOND).await;
    let access = under(&Access::new(Some(vec![DOUBLE]), Vec::new()), &rule);
    let counted = async || {
        f.keep(&access).await;
        f.catalog.show_watch(&access, PROFILE, &[SHOW]).await.unwrap()[&SHOW].episodes
    };
    assert_eq!(counted().await, 2);
    f.catalog.files_missing(&[FIRST_FILE]).await.unwrap();
    assert_eq!(counted().await, 1);
    f.catalog.files_returned(&[FIRST_FILE]).await.unwrap();
    assert_eq!(counted().await, 2);
}

/// One of three that has a file of its own leaves the others in one row.
#[tokio::test]
async fn a_file_of_three_is_one_row_but_for_those_on_their_own() {
    let f = fixture(APART).await;
    three_in_one(&f).await;
    let double = Access::new(Some(vec![DOUBLE]), Vec::new());
    f.lists_as(&double, &[(FIRST, None), (SECOND, Some(FIRST)), (THIRD, Some(FIRST))]).await;
    f.lists_as(&Access::everything(), &[(FIRST, None), (SECOND, None), (THIRD, Some(FIRST))]).await;
}

/// A row names only those a list puts in it, so one in two double files is
/// named in one row. One of another season isn't named in its first's, so a
/// search has it by itself.
#[tokio::test]
async fn a_row_names_only_the_episodes_a_list_has_in_it() {
    let f = fixture(APART).await;
    three_in_one(&f).await;
    let all = Access::everything();
    let mut tx = f.db.write().await.unwrap();
    // The second's own file holds the third too, and arrived first.
    let sql = format!(
        "INSERT INTO copies (id, work_id, origin, added, seq, part_of) VALUES (x'00000000000000000000000000000004', {third}, 'scanned', 300, 0, {file});
         INSERT INTO copy_parts (copy_id, position, file_id) VALUES (x'00000000000000000000000000000004', 1, {file});
         UPDATE copies SET added = 300 WHERE id = {file};",
        third = blob(THIRD),
        file = blob(SECOND_FILE)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    f.lists_as(&all, &[(FIRST, None), (SECOND, None), (THIRD, Some(SECOND))]).await;

    let f = fixture(DOUBLE).await;
    f.catalog.files_missing(&[SECOND_FILE]).await.unwrap();
    let mut tx = f.db.write().await.unwrap();
    let next = Uuid::from_u128(202);
    let sql = format!(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
         VALUES ({next}, 'season', {show}, {show}, 'en', 'Season 2', 'season 2', 2, 'provider', 0);
         UPDATE works SET parent_id = {next} WHERE id = {second};
         UPDATE library_works SET parent_id = {next} WHERE work_id = {second};",
        next = blob(next),
        show = blob(SHOW),
        second = blob(SECOND)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(f.catalog.also_in_row(&all, &[FIRST]).await.unwrap(), HashMap::new());
    let search = Search::new(f.catalog.clone(), jobs::CpuPool::new(1));
    search.build().await.unwrap();
    let found = search.works("second", PROFILE, &all, 10).await.unwrap();
    assert_eq!(found.iter().map(|w| w.id).collect::<Vec<_>>(), [SECOND]);
}

/// A show came when the newest of its episodes the profile sees did, and
/// one with none to it hasn't.
#[tokio::test]
async fn a_show_arrives_with_the_episodes_a_profile_sees() {
    let f = fixture(APART).await;
    let label = async |work: Uuid| {
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'label', 'Scary', 0)")
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let limited = Access::new(None, vec![Rule { hidden: vec!["Scary".into()], ..Rule::default() }]);
    let arrived = async |access: &Access| {
        let mut found = Vec::new();
        for library in [DOUBLE, APART] {
            found.push(f.catalog.arrivals(access, &[SHOW], Some(library)).await.unwrap().get(&SHOW).copied());
        }
        found
    };
    let all = Access::everything();
    assert_eq!(arrived(&all).await, [Some(304), Some(305)]);
    assert_eq!(arrived(&limited).await, [Some(304), Some(305)]);
    label(THIRD).await;
    assert_eq!(arrived(&limited).await, [Some(301), Some(303)]);
    let one = Access::new(Some(vec![DOUBLE]), limited.rules().to_vec());
    assert_eq!(arrived(&one).await, [Some(301), None]);
    label(SECOND).await;
    assert_eq!(arrived(&limited).await, [Some(301), Some(302)]);
    assert_eq!(arrived(&one).await, [None, None], "the first is only in the second's file there");
    label(FIRST).await;
    assert_eq!(arrived(&limited).await, [None, None]);
    assert_eq!(arrived(&all).await, [Some(304), Some(305)]);
}

/// An episode has the copies in the files the profile sees, and those of
/// them that play: with a file hidden, its own alone.
#[tokio::test]
async fn an_episodes_copies_are_those_a_profile_gets() {
    let f = fixture(APART).await;
    let [rule, _] = hide(&f, FIRST).await;
    let counted = async |access: &Access, work: Uuid| {
        // Asked for twice, as two stories naming it are.
        let summary = f.catalog.work_summaries(access, &[work, work]).await.unwrap().remove(&work);
        let (_, season) = f.catalog.season_episodes(access, SHOW, 1).await.unwrap().unwrap();
        let listed = season.iter().find(|e| e.id == work).map(|e| (e.copies, e.reachable));
        assert_eq!(summary.map(|w| (w.copies, w.reachable)), listed, "in a list, and on its season's page");
        listed
    };
    let all = Access::everything();
    let limited = under(&all, &rule);
    assert_eq!(counted(&all, SECOND).await, Some((2, 2)));
    assert_eq!(counted(&limited, SECOND).await, Some((1, 1)));
    assert_eq!(counted(&limited, THIRD).await, Some((2, 2)));
    assert_eq!(counted(&limited, FIRST).await, None);
    let apart = under(&Access::new(Some(vec![APART]), Vec::new()), &rule);
    assert_eq!(counted(&apart, SECOND).await, Some((1, 1)));
    // Limits that hide neither episode change nothing.
    let allowing = Rule { hidden: vec!["Sad".into()], ..Rule::default() };
    assert_eq!(counted(&under(&all, &allowing), SECOND).await, Some((2, 2)));
    // Its own folder away, it doesn't play, though the hidden file does.
    f.catalog.set_reachable(APART, false).await.unwrap();
    assert_eq!(counted(&all, SECOND).await, Some((2, 1)));
    assert_eq!(counted(&limited, SECOND).await, Some((1, 0)));
}

/// Whether an episode plays goes by the same copies everywhere: in a search,
/// a library's Available filter, its show's seasons and card, and Home.
#[tokio::test]
async fn an_episode_plays_by_the_copies_a_profile_gets() {
    let f = fixture(APART).await;
    let cpu = jobs::CpuPool::new(1);
    let search = Search::new(f.catalog.clone(), cpu.clone());
    search.build().await.unwrap();
    // What each says: the search, of the second and the show; the seasons;
    // the card; whether Available has the show; and the carousel's arrival.
    let plays = async |access: &Access| {
        let mut found = Vec::new();
        for words in ["second", "show"] {
            let works = search.works(words, PROFILE, access, 10).await.unwrap();
            found.push(works.iter().any(|w| w.available));
        }
        let seasons = f.catalog.show_seasons(access, PROFILE, SHOW).await.unwrap();
        let card = f.catalog.work_summaries(access, &[SHOW]).await.unwrap().remove(&SHOW).unwrap();
        let (filter, order) = (
            WorksFilter { available: true, ..WorksFilter::default() },
            LibraryOrder::named("title", false, PROFILE).unwrap(),
        );
        let page = (LibraryPlace::Start, 10);
        let window = f.catalog.library_window(&cpu, access, DOUBLE, &filter, order, page).await.unwrap();
        found.extend([card.reachable > 0, !window.rows.is_empty()]);
        let arrived = f.catalog.home_arrivals(access, PROFILE, &[DOUBLE], &[], 6).await.unwrap();
        (found, seasons[0].reachable, arrived.first().map(|a| a.added))
    };
    let all = Access::everything();
    let limited = hide(&f, FIRST).await.map(|rule| under(&all, &rule));
    for access in &limited {
        assert_eq!(plays(access).await, (vec![true; 4], 2, Some(304)));
    }
    // The second's own folder away, only the third plays for them.
    f.catalog.set_reachable(APART, false).await.unwrap();
    assert_eq!(plays(&all).await, (vec![true; 4], 3, Some(304)));
    for access in &limited {
        assert_eq!(plays(access).await, (vec![false, true, true, true], 1, Some(304)));
    }
    // And with the third's files gone, nothing of the show does.
    f.catalog.files_missing(&[THIRD_FILE, Uuid::from_u128(305)]).await.unwrap();
    assert_eq!(plays(&all).await, (vec![true; 4], 2, Some(301)));
    for access in &limited {
        assert_eq!(plays(access).await, (vec![false; 4], 0, None));
    }
    // With the second's folder back, it plays from there: the show isn't new
    // in the library whose own copy of it is hidden.
    f.catalog.set_reachable(APART, true).await.unwrap();
    for access in &limited {
        assert_eq!(plays(access).await, (vec![true; 4], 1, None));
    }
}

#[tokio::test]
async fn available_pages_follow_a_shared_files_labels_and_the_other_library() {
    let f = fixture(APART).await;
    f.catalog.files_missing(&[THIRD_FILE, Uuid::from_u128(305)]).await.unwrap();
    let cpu = jobs::CpuPool::new(1);
    let filter = WorksFilter { available: true, ..WorksFilter::default() };
    let order = LibraryOrder::named("title", false, PROFILE).unwrap().with_stops();
    let access = under(&Access::everything(), &hide(&f, FIRST).await[0]);
    let check = async |total| {
        let read = async |catalog: &Catalog| {
            catalog.library_window(&cpu, &access, DOUBLE, &filter, order, (LibraryPlace::Start, 10)).await.unwrap()
        };
        let page = read(&f.catalog).await;
        let fresh =
            read(&Catalog::new(Context::new(f.clock.clone(), Arc::new(SeededRandom::new(7))), f.db.clone())).await;
        assert_eq!((page.total, page.start), (total, 0));
        assert_eq!((page.rows, page.stops), (fresh.rows, fresh.stops));
    };
    // Only the second episode's own file can play. The copy it shares
    // with the first stays hidden until the first loses its label.
    check(1).await;
    f.catalog.set_reachable(APART, false).await.unwrap();
    check(0).await;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM work_tags WHERE work_id = ? AND kind = 'label'")
        .bind(FIRST)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    check(1).await;
}

/// The counts, kept or worked out, are of the episodes in the files seen.
#[tokio::test]
async fn watch_counts_leave_out_a_file_hidden_with_one_of_its_episodes() {
    let f = fixture(APART).await;
    let rules = hide(&f, FIRST).await;
    f.mark(FIRST).await;
    f.mark(THIRD).await;
    for (access, rule) in profiles().iter().flat_map(|(access, _)| rules.iter().map(move |rule| (access, rule))) {
        // The second has a file of its own in the other library.
        let own = access.sees_library(APART);
        let access = under(access, rule);
        let seen = 1 + i64::from(own);
        for kept in [false, true] {
            if kept {
                f.keep(&access).await;
            }
            let state = f.catalog.show_watch(&access, PROFILE, &[SHOW]).await.unwrap()[&SHOW];
            assert_eq!((state.episodes, state.episodes_watched), (seen, 1), "{access:?}");
            assert_eq!((state.files, state.files_watched), (seen, 1), "{access:?}");
            let watched = (WorksSort::Watched, false);
            let keys = f.catalog.sort_keys(&access, PROFILE, &[SHOW, SEASON], watched, None).await.unwrap();
            assert!(keys.values().all(|place| place.key == SortKey::Int(i64::from(!own))), "{access:?}");
        }
        // From its start, the show plays what's seen.
        let episodes = f.catalog.show_episodes(&access, PROFILE, SHOW).await.unwrap();
        let from_start: Vec<_> =
            episodes.into_iter().map(|e| ShowEpisode { watched: false, last_watched: None, ..e }).collect();
        let plays = catalog::following(&from_start, None).into_iter().map(|at| from_start[at].id).collect::<Vec<_>>();
        assert_eq!(plays, if own { vec![SECOND, THIRD] } else { vec![THIRD] }, "{access:?}");
    }
}

#[tokio::test]
async fn watch_counts_have_a_double_files_second_by_the_copies_a_profile_sees() {
    let f = fixture(APART).await;
    f.mark(FIRST).await;
    f.mark(THIRD).await;
    for (kept_for, _) in &profiles() {
        f.keep(kept_for).await;
        // One's kept counts are never another's.
        for (access, apart) in &profiles() {
            f.counts(access, *apart).await;
        }
    }
}

#[tokio::test]
async fn next_up_goes_on_by_the_copies_a_profile_sees() {
    let f = fixture(APART).await;
    f.mark(FIRST).await;
    for (access, apart) in &profiles() {
        let next = if *apart { SECOND } else { THIRD };
        let episodes = f.catalog.show_episodes(access, PROFILE, SHOW).await.unwrap();
        assert_eq!(catalog::next_up(&episodes).map(|at| episodes[at].id), Some(next));
        let cards = f.catalog.continue_watching(access, access, PROFILE, 10).await.unwrap();
        assert_eq!(cards.iter().map(|c| (c.work, c.next)).collect::<Vec<_>>(), [(next, true)]);
        // A row of one library's goes on as the show's page does.
        for library in [DOUBLE, APART].into_iter().filter(|id| access.sees_library(*id)) {
            let here = Access::new(Some(vec![library]), Vec::new());
            let cards = f.catalog.continue_watching(&here, access, PROFILE, 10).await.unwrap();
            assert_eq!(cards.iter().map(|c| c.work).collect::<Vec<_>>(), [next], "{library}'s");
        }
    }
}

/// A place in a double file, come to in turn: the first time through it's
/// gone back to, and an old rewatch's is passed by, on the episode that's
/// next by the copies the profile sees.
#[tokio::test]
async fn a_double_files_place_is_gone_back_to_by_the_copies_a_profile_sees() {
    // The double file left part way, then the one before it finished, which
    // has no copy here.
    let f = fixture(APART).await;
    let before = Uuid::from_u128(210);
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", origin, seq)
           VALUES (?1, 'episode', ?2, ?3, 'en', 'Before', 'before', 0, 'provider', 0)"#,
    )
    .bind(before)
    .bind(SEASON)
    .bind(SHOW)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    f.play(FIRST, BOTH_FILE, PART_WAY).await;
    f.clock.advance(Duration::from_secs(60));
    f.mark(before).await;
    f.goes_on(Some((FIRST, false)), Some((FIRST, false)), &[]).await;

    // The second left part way in its own file, then the first finished in
    // its own: in its first's row, the second is passed over with it.
    let f = fixture(APART).await;
    f.play(SECOND, SECOND_FILE, PART_WAY).await;
    f.goes_on(Some((SECOND, false)), Some((SECOND, false)), &[]).await;
    f.play(FIRST, FIRST_FILE, HOUR).await;
    f.goes_on(Some((SECOND, false)), Some((THIRD, true)), &[]).await;

    // All seen, then the double file left part way again: resumed while it's
    // the last played, and begun once another's finished since.
    let f = fixture(APART).await;
    f.play(FIRST, BOTH_FILE, HOUR).await;
    f.play(THIRD, THIRD_FILE, HOUR).await;
    f.goes_on(None, None, &[]).await;
    f.play(FIRST, BOTH_FILE, PART_WAY).await;
    f.goes_on(Some((FIRST, false)), Some((FIRST, false)), &[]).await;
    f.play(THIRD, THIRD_FILE, HOUR).await;
    f.goes_on(None, None, &[FIRST]).await;

    // The same of the second, which the first seen again goes on to only
    // where it's on its own.
    f.play(SECOND, SECOND_FILE, PART_WAY).await;
    f.goes_on(Some((SECOND, false)), Some((SECOND, false)), &[FIRST]).await;
    f.play(FIRST, FIRST_FILE, HOUR).await;
    f.goes_on(Some((SECOND, true)), Some((THIRD, true)), &[SECOND]).await;
}

/// Marked together only by a file the profile sees.
#[tokio::test]
async fn a_double_files_episodes_are_marked_together_where_the_profile_sees_it() {
    let f = fixture(APART).await;
    for (access, _) in &profiles() {
        let joined = access.sees_library(DOUBLE);
        for (episode, other) in [(FIRST, SECOND), (SECOND, FIRST)] {
            let with = f.catalog.played_with_seen(access, episode).await.unwrap();
            assert_eq!(with, if joined { vec![other] } else { Vec::new() });
        }
        assert!(f.catalog.played_with_seen(access, THIRD).await.unwrap().is_empty());
    }
}

/// A smart collection left empty by what the person watched is shown where
/// it would hold something for them, and an episode listed with another
/// isn't that.
#[tokio::test]
async fn a_smart_collection_is_shown_by_the_copies_a_profile_sees() {
    let f = fixture(APART).await;
    let when = json!([{ "field": "title", "op": "is", "values": ["Second"] },
                      { "field": "watch_state", "op": "is", "values": ["watched"] }]);
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "episode", "match": { "all": when } })).unwrap();
    let new = NewCollection {
        library: DOUBLE,
        title: "Seconds".into(),
        summary: None,
        rule: Some(rule),
        works: Vec::new(),
        builtin: None,
        kept_by: None,
    };
    let collection = f.catalog.add_collection(new).await.unwrap();
    for (access, apart) in profiles().iter().take(3) {
        assert_eq!(f.catalog.collection_shown_to(access, PROFILE, &collection).await.unwrap(), *apart);
    }
}

/// The second's own file in the same library as the double file: gone, the
/// second joins its first; back, it's on its own again. What's kept of the
/// show follows, though the library has a copy of it throughout.
#[tokio::test]
async fn a_file_gone_or_back_moves_a_double_files_second() {
    let f = fixture(DOUBLE).await;
    f.mark(FIRST).await;
    f.mark(THIRD).await;
    let access = Access::new(Some(vec![DOUBLE]), Vec::new());
    // The other library has no second episode, so its own lists aren't asked for.
    f.lists(&access, true).await;
    f.catalog.files_missing(&[SECOND_FILE]).await.unwrap();
    f.lists(&access, false).await;
    f.catalog.files_returned(&[SECOND_FILE]).await.unwrap();
    f.lists(&access, true).await;
    for access in [&access, &Access::everything()] {
        f.keep(access).await;
        f.counts(access, true).await;
        f.catalog.files_missing(&[SECOND_FILE]).await.unwrap();
        f.counts(access, false).await;
        f.keep(access).await;
        f.catalog.files_returned(&[SECOND_FILE]).await.unwrap();
        f.counts(access, true).await;
    }
    // The double file gone instead: neither joins the other, nor is found by
    // its name.
    f.catalog.files_missing(&[BOTH_FILE]).await.unwrap();
    let all = Access::everything();
    let query = WorksQuery { search: Some("second".into()), sort: WorksSort::Nearest, ..WorksQuery::default() };
    assert_eq!(f.listed(&all, query).await, [SECOND]);
    assert!(f.catalog.played_with_seen(&all, SECOND).await.unwrap().is_empty());
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM files WHERE id = ?1").bind(SECOND_FILE).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (_, season) = f.catalog.season_episodes(&all, SHOW, 1).await.unwrap().unwrap();
    assert!(season.iter().all(|e| e.follows.is_none()));
}

/// How long the two run in a list: by the copies the profile sees, and the
/// one file they share once.
#[tokio::test]
async fn a_double_files_episodes_run_as_long_as_the_copies_a_profile_sees() {
    let f = fixture(APART).await;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = CASE WHEN id IN (?1, x'00000000000000000000000000000002') THEN 3600000 ELSE 1500000 END")
        .bind(BOTH_FILE)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for (access, _) in &profiles() {
        let minutes = if access.sees_library(DOUBLE) { 60 } else { 50 };
        assert_eq!(f.catalog.run_time(access, None, &[FIRST, SECOND]).await.unwrap(), Some(minutes));
    }
}

#[tokio::test]
async fn what_plays_with_an_episode_goes_by_every_copy_a_profile_sees() {
    let f = fixture(APART).await;
    for (libraries, double) in [(None, false), (Some(vec![DOUBLE]), true), (Some(vec![APART]), false)] {
        let access = Access::new(libraries.clone(), Vec::new());
        let mut with = f.catalog.always_play_with(&access, &[SECOND, FIRST, THIRD, FIRST]).await.unwrap();
        let mut either = |work| with.remove(&work).unwrap_or_default();
        let (first, second) = if double { (vec![SECOND], vec![FIRST]) } else { (Vec::new(), Vec::new()) };
        assert_eq!((either(FIRST), either(SECOND), either(THIRD)), (first, second, Vec::new()), "{libraries:?}");
    }
    // In the same library, the second's own file leaves only the first always playing both.
    let f = fixture(DOUBLE).await;
    let with =
        f.catalog.always_play_with(&Access::new(Some(vec![DOUBLE]), Vec::new()), &[FIRST, SECOND]).await.unwrap();
    assert_eq!(with.into_iter().collect::<Vec<_>>(), [(FIRST, vec![SECOND])]);
    // Once a copy plays, its file says.
    assert_eq!(f.catalog.in_file_of(BOTH_FILE).await.unwrap(), [SECOND]);
    assert_eq!(f.catalog.in_file_of(SECOND_FILE).await.unwrap(), [] as [Uuid; 0]);
}
