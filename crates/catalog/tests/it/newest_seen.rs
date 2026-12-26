//! A show came when the newest of its episodes the profile sees did, in
//! every list by when things came (catalog.md#access): Recently Added, a
//! library's and a collection's order, a rule's, and the date apps are given.

#![allow(clippy::unwrap_used)]

use catalog::{
    Access, CollectionChange, LibraryOrder, LibraryPlace, NewCollection, Rule, RuleScope, SmartRule, SortKey,
    WorksFilter, WorksSort, built_in_rule,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::tmdb_lists::Bind::Id;
use crate::tmdb_lists::{ALEX, Fixture, LIBRARY as OTHER, OTHER as SHOWS, fixture};

const DAY: i64 = 86_400_000;

impl Fixture {
    pub(crate) async fn scary(&self, work: Uuid) {
        self.exec("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')", &[Id(&work)]).await;
    }

    async fn recent(&self, access: &Access, limit: u32) -> Vec<Uuid> {
        let found = self.catalog.recently_added(access, SHOWS, None, limit).await.unwrap();
        found.into_iter().map(|w| w.id).collect()
    }

    /// What `rule` finds, whole and a page at a time.
    async fn ruled(&self, access: &Access, rule: &SmartRule, order: Option<(&str, bool)>) -> Vec<Uuid> {
        let scope = RuleScope::Library(SHOWS);
        let found = self.catalog.evaluate_rule_in(access, ALEX, rule, scope, order, 0, 100).await.unwrap();
        let whole: Vec<Uuid> = found.items.iter().map(|w| w.id).collect();
        assert_eq!(found.total, i64::try_from(whole.len()).unwrap());
        let (mut paged, mut after) = (Vec::new(), None);
        loop {
            let page = self.catalog.evaluate_rule_after(access, ALEX, rule, scope, order, after.as_ref(), 1, u32::MAX);
            let page = page.await.unwrap();
            assert_eq!(page.total, found.total);
            paged.extend(page.items.iter().map(|w| w.id));
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(paged, whole);
        whole
    }
}

pub(crate) fn limited() -> Access {
    Access::new(None, vec![Rule { hidden: vec!["Scary".into()], ..Rule::default() }])
}

fn rule(condition: Value) -> SmartRule {
    let by = json!({ "by": "added", "descending": true });
    SmartRule::parse(&json!({ "version": 1, "kind": "show", "match": { "all": [condition] }, "sort": by })).unwrap()
}

/// Four shows: the first's newest episode is the newest there is, hidden
/// from the profile with limits, as every one of the third's is.
async fn four(f: &Fixture) -> [Uuid; 4] {
    let now = f.now_ms();
    let (first, episodes) = f.series(1, &[now - 40 * DAY, now - DAY]).await;
    let (second, _) = f.series(2, &[now - 20 * DAY]).await;
    let (third, all) = f.series(3, &[now - 10 * DAY, now - 9 * DAY]).await;
    let (fourth, _) = f.series(4, &[now - 50 * DAY, now - 30 * DAY]).await;
    for episode in [episodes[1], all[0], all[1]] {
        f.scary(episode).await;
    }
    [first, second, third, fourth]
}

#[tokio::test]
async fn recently_added_goes_by_the_newest_episode_a_profile_sees() {
    let f = fixture().await;
    let [first, second, third, fourth] = four(&f).await;
    assert_eq!(f.recent(&Access::everything(), 10).await, [first, third, second, fourth]);
    assert_eq!(f.recent(&limited(), 10).await, [second, fourth, first]);
    // Its few are the newest there are, however many look newer.
    assert_eq!(f.recent(&limited(), 1).await, [second]);
    let mut others = Vec::new();
    for n in 10..40 {
        let at = i64::try_from(n).unwrap();
        let (show, episodes) = f.series(n, &[at, f.now_ms() + at]).await;
        f.scary(episodes[1]).await;
        others.push(show);
    }
    others.reverse();
    let all = f.recent(&limited(), 100).await;
    assert_eq!(all, [vec![second, fourth, first], others].concat());
    for limit in [1, 2, 3, 5, 20] {
        assert_eq!(f.recent(&limited(), limit).await, all[..limit as usize], "{limit}");
    }
    assert_eq!(f.recent(&Access::everything(), 1).await, [all[3]]);
}

#[tokio::test]
async fn a_librarys_shows_are_sorted_by_the_newest_episode_a_profile_sees() {
    let f = fixture().await;
    let [first, second, third, fourth] = four(&f).await;
    let cpu = jobs::CpuPool::new(1);
    let listed = async |access: &Access, descending: bool| {
        let order = LibraryOrder::named("added", descending, ALEX).unwrap();
        let (filter, page) = (WorksFilter::default(), (LibraryPlace::Start, 10));
        let window = f.catalog.library_window(&cpu, access, SHOWS, &filter, order, page).await.unwrap();
        window.rows.into_iter().map(|w| (w.id, w.key)).collect::<Vec<_>>()
    };
    let ids = |rows: Vec<(Uuid, SortKey)>| rows.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(ids(listed(&Access::everything(), true).await), [first, third, second, fourth]);
    // The library still has the third, with no date.
    let rows = listed(&limited(), true).await;
    assert_eq!(rows.last().unwrap(), &(third, SortKey::Null));
    assert_eq!(ids(rows), [second, fourth, first, third]);
    assert_eq!(ids(listed(&limited(), false).await), [third, first, fourth, second]);

    let keys = f.catalog.sort_keys(&limited(), ALEX, &[first, third], (WorksSort::Added, true), None).await.unwrap();
    assert_eq!(keys[&first].key, SortKey::Int(f.now_ms() - 40 * DAY));
    assert_eq!(keys[&third].key, SortKey::Null);
}

#[tokio::test]
async fn a_collection_by_date_added_goes_by_the_newest_episode_a_profile_sees() {
    let f = fixture().await;
    let [first, second, third, fourth] = four(&f).await;
    let recently_added = built_in_rule("recently_added", "show");
    assert_eq!(f.ruled(&Access::everything(), &recently_added, None).await, [first, third, second, fourth]);
    // One with none the profile sees isn't in it, in any order.
    assert_eq!(f.ruled(&limited(), &recently_added, None).await, [second, fourth, first]);
    assert_eq!(f.ruled(&limited(), &recently_added, Some(("added", false))).await, [first, fourth, second]);
    assert_eq!(f.ruled(&limited(), &recently_added, Some(("title", false))).await, [first, second, fourth]);
    let few = SmartRule { limit: Some(2), ..recently_added };
    assert_eq!(f.ruled(&limited(), &few, None).await, [second, fourth]);
    assert_eq!(f.ruled(&limited(), &few, Some(("added", false))).await, [fourth, second]);

    let lately = rule(json!({ "field": "added", "op": "in_last", "values": [15], "unit": "days" }));
    assert_eq!(f.ruled(&Access::everything(), &lately, None).await, [first, third]);
    assert_eq!(f.ruled(&limited(), &lately, None).await, [] as [Uuid; 0]);
    let long_ago = rule(json!({ "field": "added", "op": "not_in_last", "values": [25], "unit": "days" }));
    assert_eq!(f.ruled(&Access::everything(), &long_ago, None).await, [fourth]);
    assert_eq!(f.ruled(&limited(), &long_ago, None).await, [fourth, first]);
    // Sorted another way, the condition alone keeps the third out.
    for rule in [lately, long_ago] {
        let by_title = SmartRule { sort: "title".into(), descending: false, ..rule };
        assert!(!f.ruled(&limited(), &by_title, None).await.contains(&third));
    }

    // One only asked for is listed, without a date, whoever looks.
    let (wanted, episodes) = f.series(5, &[7]).await;
    f.exec("UPDATE library_works SET added = NULL, copies = 0 WHERE root_id = ?1", &[Id(&wanted)]).await;
    assert_eq!(episodes.len(), 1);
    assert_eq!(
        f.ruled(&limited(), &built_in_rule("recently_added", "show"), None).await,
        [second, fourth, first, wanted]
    );
    assert_eq!(f.recent(&limited(), 10).await, [second, fourth, first]);

    // A list someone made keeps what's in it, one without a date last.
    let made = NewCollection {
        library: SHOWS,
        title: "Favorites".into(),
        summary: None,
        rule: None,
        works: vec![fourth, third, first, second],
        builtin: None,
        kept_by: None,
    };
    let made = f.catalog.add_collection(made).await.unwrap();
    let by_added = CollectionChange { sort: Some("added".into()), ..CollectionChange::default() };
    let made = f.catalog.change_collection(made.id, by_added).await.unwrap().unwrap();
    for (access, expected) in
        [(Access::everything(), [first, third, second, fourth]), (limited(), [second, fourth, first, third])]
    {
        let (mut listed, mut after) = (Vec::new(), None);
        loop {
            let page = f.catalog.collection_works_after(&access, ALEX, &made, None, after.as_ref(), 1);
            let page = page.await.unwrap().unwrap();
            listed.extend(page.items);
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(listed, expected);
    }
}

/// Across libraries, the newest in any of those the profile sees; a season
/// goes by its own episodes.
#[tokio::test]
async fn a_show_and_a_season_arrived_with_the_newest_episode_a_profile_sees() {
    let f = fixture().await;
    let (show, episodes) = f.series(1, &[100, 200, 300]).await;
    let season = Uuid::from_u128(show.as_u128() + 1);
    let film = f.movie(1, 7).await;
    f.put(SHOWS, season, 300).await;
    for (work, added) in [(show, 400), (season, 400), (episodes[0], 400)] {
        f.put(OTHER, work, added).await;
    }
    let works = [show, season, episodes[0], film];
    let arrived = async |access: &Access, library: Option<Uuid>| {
        let found = f.catalog.arrivals(access, &works, library).await.unwrap();
        works.map(|work| found.get(&work).copied())
    };
    let in_shows = |access: &Access| Access::new(Some(vec![SHOWS]), access.rules().to_vec());
    let all = Access::everything();
    for access in [&all, &limited()] {
        assert_eq!(arrived(access, None).await, [Some(400), Some(400), Some(100), Some(7)]);
        assert_eq!(arrived(access, Some(SHOWS)).await, [Some(300), Some(300), Some(100), None]);
        assert_eq!(arrived(&in_shows(access), None).await, [Some(300), Some(300), Some(100), None]);
    }
    f.scary(episodes[2]).await;
    assert_eq!(arrived(&limited(), None).await, [Some(400), Some(400), Some(100), Some(7)]);
    assert_eq!(arrived(&limited(), Some(SHOWS)).await, [Some(200), Some(200), Some(100), None]);
    assert_eq!(arrived(&in_shows(&limited()), None).await, [Some(200), Some(200), Some(100), None]);
    assert_eq!(arrived(&in_shows(&limited()), Some(OTHER)).await, [None; 4]);
    for episode in &episodes[..2] {
        f.scary(*episode).await;
    }
    assert_eq!(arrived(&limited(), None).await[..2], [None, None]);
    assert_eq!(arrived(&all, None).await, [Some(400), Some(400), Some(100), Some(7)]);
}
