//! Collections, smart rules and playlists
//! (catalog.md#collections-and-playlists): each evaluated within what a
//! profile sees.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use catalog::{
    Access, Catalog, CatalogError, Collection, CollectionCare, CollectionChange, CollectionKind, CollectionOrder,
    ListKind, MoveTo, NewCollection, RowPlace, RowWork, Rule, RuleScope, SmartRule, merge_in_order,
};
use context::{Context, ManualClock, SeededRandom};
use serde_json::json;
use uuid::Uuid;

const MOVIES: Uuid = Uuid::from_u128(1000);
const OTHER: Uuid = Uuid::from_u128(1001);
const NOLAN: Uuid = Uuid::from_u128(3000);
const PROFILE: Uuid = Uuid::from_u128(4000);
/// 2026-11-18, 11:06 UTC, in seconds.
const NOW: u64 = 1_795_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    clock: Arc<ManualClock>,
    next: u128,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let catalog = Catalog::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for (id, name, position) in [(MOVIES, "Movies", 1), (OTHER, "Kids Movies", 2)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, 'movies', ?3, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO people (id, name, sort_name, language, folded, seq)
         VALUES (?1, 'Christopher Nolan', 'nolan, christopher', 'en', ' christopher nolan ', 0)",
    )
    .bind(NOLAN)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Fixture { _dir: dir, db, catalog, clock, next: 1 }
}

impl Fixture {
    /// A movie in `library`: its title, year, genres, audience rating and
    /// votes, and when it arrived (days before now).
    async fn movie(
        &mut self,
        title: &str,
        year: i64,
        genres: &[&str],
        rating: f64,
        library: Uuid,
        days_ago: i64,
    ) -> Uuid {
        let id = Uuid::from_u128(self.next);
        self.next += 1;
        let added = i64::try_from(NOW).unwrap() * 1000 - days_ago * 86_400_000;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, date, audience_rating,
                                audience_votes, min_age, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?4 || '-06-01', ?5, 500, 0, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .bind(catalog::sort_title(title))
        .bind(year)
        .bind(rating)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, ?3)",
        )
        .bind(library)
        .bind(id)
        .bind(added)
        .execute(&mut *tx)
        .await
        .unwrap();
        for genre in genres {
            sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'genre', ?2)")
                .bind(id)
                .bind(genre)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        id
    }

    async fn sql(&self, sql: &'static str, a: Uuid, b: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(a).bind(b).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// Puts `n` more films, each called Filler, in Movies and in
    /// `collection`, all at its second place.
    async fn fill(&self, collection: Uuid, n: usize) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < ?1)
             INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             SELECT randomblob(16), 'movie', (SELECT id FROM works LIMIT 1), 'en', 'Filler', 'filler', 'provider', 0
             FROM n",
        )
        .bind(i64::try_from(n).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
        for (sql, to) in [
            (
                "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
                 SELECT ?1, id, id, 'movie', 1, 1, 0 FROM works WHERE title = 'Filler'",
                MOVIES,
            ),
            (
                "INSERT INTO collection_works (collection_id, work_id, position, source)
                 SELECT ?1, id, 2, 'owner' FROM works WHERE title = 'Filler'",
                collection,
            ),
        ] {
            sqlx::query(sql).bind(to).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// Commits `other`, which holds the one writer, once `changes` changes
    /// wait for it: they've read all they read before they write.
    async fn commit_as_they_wait(&self, other: sqlx::Transaction<'static, sqlx::Sqlite>, changes: usize) {
        while self.db.waiting_to_write() < changes {
            tokio::task::yield_now().await;
        }
        other.commit().await.unwrap();
    }

    /// The works of `PROFILE`'s playlist, in order.
    async fn playlist_works(&self, id: Uuid) -> Vec<Uuid> {
        let playlist = self.catalog.playlist(PROFILE, id).await.unwrap().unwrap();
        let entries = self.catalog.playlist_entries(&Access::everything(), &playlist).await.unwrap();
        entries.iter().map(|e| e.work).collect()
    }

    async fn found(&self, access: &Access, rule: serde_json::Value, scope: RuleScope) -> Vec<Uuid> {
        let rule = SmartRule::parse(&rule).unwrap();
        let found = self.catalog.evaluate_rule(access, PROFILE, &rule, scope, 0, 100).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    }
}

/// Inception (2010, thriller, 8.8, 5 days), Heat (1995, crime and
/// thriller, 8.3, 60 days), Up (2009, family, 8.0, 400 days) in Movies;
/// Paddington (2014, family, 7.3) in Kids Movies.
async fn movies() -> (Fixture, [Uuid; 4]) {
    let mut f = fixture().await;
    let inception = f.movie("Inception", 2010, &["Thriller", "Science Fiction"], 8.8, MOVIES, 5).await;
    let heat = f.movie("Heat", 1995, &["Crime", "Thriller"], 8.3, MOVIES, 60).await;
    let up = f.movie("Up", 2009, &["Family"], 8.0, MOVIES, 400).await;
    let paddington = f.movie("Paddington", 2014, &["Family"], 7.3, OTHER, 1).await;
    f.sql(
        "INSERT INTO credits (work_id, person_id, role, position, source) VALUES (?1, ?2, 'director', 0, 'provider')",
        inception,
        NOLAN,
    )
    .await;
    (f, [inception, heat, up, paddington])
}

#[tokio::test]
async fn a_rule_finds_by_groups_of_conditions() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let all = Access::everything();
    // (thriller or family) and not crime, best rated first.
    let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "any": [ { "field": "genre", "op": "is", "values": ["thriller"] },
                   { "field": "genre", "op": "is", "values": ["Family"] } ] },
        { "field": "genre", "op": "is_not", "values": ["Crime"] } ] },
        "sort": { "by": "audience_rating", "descending": true } });
    assert_eq!(f.found(&all, rule.clone(), RuleScope::Everywhere).await, vec![inception, up, paddington]);
    assert_eq!(f.found(&all, rule, RuleScope::Library(MOVIES)).await, vec![inception, up], "a collection's library");
    // Years, a director by name, arrivals in the last 30 days.
    let years = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "year", "op": "between", "values": [2009, 1990] } ] }, "sort": { "by": "year" } });
    assert_eq!(f.found(&all, years, RuleScope::Everywhere).await, vec![heat, up]);
    let directed = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "director", "op": "is", "values": ["christopher nolan"] } ] } });
    assert_eq!(f.found(&all, directed, RuleScope::Everywhere).await, vec![inception]);
    let recent = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "added", "op": "in_last", "values": [30], "unit": "days" } ] },
        "sort": { "by": "added", "descending": true }, "limit": 1 });
    assert_eq!(f.found(&all, recent, RuleScope::Everywhere).await, vec![paddington], "the first one only");
    // The profile's limits apply as in every listing.
    let kids = Access::new(Some(vec![OTHER]), Vec::<Rule>::new());
    let everything = json!({ "version": 1, "kind": "movie" });
    assert_eq!(f.found(&kids, everything, RuleScope::Everywhere).await, vec![paddington]);
}

#[tokio::test]
async fn the_viewers_own_conditions_are_theirs() {
    let (f, [inception, heat, up, _]) = movies().await;
    f.sql(
        "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?2, ?1, 1, 1, 0)",
        heat,
        PROFILE,
    )
    .await;
    f.sql("INSERT INTO work_states (profile_id, work_id, listed, rating, seq) VALUES (?2, ?1, 100, 9, 0)", up, PROFILE)
        .await;
    let all = Access::everything();
    let unwatched = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] } });
    assert_eq!(f.found(&all, unwatched.clone(), RuleScope::Library(MOVIES)).await, vec![inception, up]);
    // Someone else sees their own.
    let rule = SmartRule::parse(&unwatched).unwrap();
    let theirs =
        f.catalog.evaluate_rule(&all, Uuid::from_u128(4001), &rule, RuleScope::Library(MOVIES), 0, 10).await.unwrap();
    assert_eq!(theirs.total, 3);
    let listed = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "in_my_list", "op": "is", "values": [true] },
        { "field": "my_rating", "op": "at_least", "values": [8] } ] } });
    assert_eq!(f.found(&all, listed, RuleScope::Everywhere).await, vec![up]);
    let rated = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "my_rating", "op": "not_set" } ] } });
    assert_eq!(f.found(&all, rated, RuleScope::Library(MOVIES)).await, vec![heat, inception]);
}

#[tokio::test]
async fn checking_a_rule_names_what_isnt_here() {
    let (f, _) = movies().await;
    let all = Access::everything();
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "genre", "op": "is", "values": ["Thriller"] },
        { "any": [ { "field": "director", "op": "is", "values": ["Chris Nolan"] } ] } ] } }))
    .unwrap();
    let Err(CatalogError::Rule(problem)) = f.catalog.check_rule(&all, &rule, RuleScope::Library(MOVIES), true).await
    else {
        panic!("Chris Nolan isn't here");
    };
    assert_eq!(problem.condition, vec![1, 0]);
    assert_eq!(problem.suggestion.as_deref(), Some("Christopher Nolan"));
    let genre = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "genre", "op": "is", "values": ["Thriler"] } ] } }))
    .unwrap();
    let Err(CatalogError::Rule(problem)) = f.catalog.check_rule(&all, &genre, RuleScope::Everywhere, true).await else {
        panic!("no such genre");
    };
    assert_eq!(problem.suggestion.as_deref(), Some("Thriller"));
    // Labels only where they may be seen.
    let labels = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "label", "op": "is", "values": ["Kids"] } ] } }))
    .unwrap();
    let Err(CatalogError::Rule(problem)) = f.catalog.check_rule(&all, &labels, RuleScope::Everywhere, false).await
    else {
        panic!("labels aren't this profile's");
    };
    assert_eq!((problem.condition.as_slice(), problem.part), (&[0][..], "field"));
}

/// A collection listed by title keeps that order until a work in it is
/// moved; the first move is from the order it was listed in, which becomes
/// its own.
#[tokio::test]
async fn a_sorted_collection_takes_its_listed_order_at_the_first_move() {
    let (f, [inception, heat, up, _]) = movies().await;
    let new = NewCollection {
        library: MOVIES,
        title: "Late Night".into(),
        summary: None,
        rule: None,
        works: vec![up, inception, heat],
        builtin: None,
        kept_by: None,
    };
    let late = f.catalog.add_collection(new).await.unwrap();
    let by_title = CollectionChange { sort: Some("title".into()), ..CollectionChange::default() };
    let late = f.catalog.change_collection(late.id, by_title).await.unwrap().unwrap();
    let all = Access::everything();
    let (works, _) = f.catalog.collection_works(&all, PROFILE, &late, None, 0, 10).await.unwrap();
    assert_eq!(works, vec![heat, inception, up], "by title");
    // Up moved to the front of the order shown: the rest stay by title.
    f.catalog.move_in_collection(late.id, up, MoveTo::Index(0)).await.unwrap().unwrap();
    let late = f.catalog.collection(late.id).await.unwrap().unwrap();
    assert_eq!(late.sort, "custom");
    let (works, _) = f.catalog.collection_works(&all, PROFILE, &late, None, 0, 10).await.unwrap();
    assert_eq!(works, vec![up, heat, inception]);
}

#[tokio::test]
async fn a_manual_collection_keeps_its_order() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let new = NewCollection {
        library: MOVIES,
        title: "Late Night".into(),
        summary: Some("After dark.".into()),
        rule: None,
        works: vec![heat, inception],
        builtin: None,
        kept_by: Some((Uuid::from_u128(77), "Library sync".into())),
    };
    let late = f.catalog.add_collection(new.clone()).await.unwrap();
    assert_eq!(late.kept_by_name.as_deref(), Some("Library sync"));
    // A work of another library isn't this one's.
    let elsewhere = f.catalog.add_to_collection(late.id, &[paddington], None).await;
    assert!(matches!(elsewhere, Err(CatalogError::Invalid { .. })));
    assert_eq!(f.catalog.add_to_collection(late.id, &[up, heat], None).await.unwrap(), Some(1));
    f.catalog.move_in_collection(late.id, up, MoveTo::Index(0)).await.unwrap().unwrap();
    let all = Access::everything();
    let late = f.catalog.collection(late.id).await.unwrap().unwrap();
    let (works, _) = f.catalog.collection_works(&all, PROFILE, &late, None, 0, 10).await.unwrap();
    assert_eq!(works, vec![up, heat, inception]);
    let (by_title, _) = f.catalog.collection_works(&all, PROFILE, &late, Some("title"), 0, 10).await.unwrap();
    assert_eq!(by_title, vec![heat, inception, up]);
    assert_eq!(f.catalog.remove_from_collection(late.id, &[heat], None).await.unwrap(), Some(1));
    // The queue reads it in its order.
    let items = f.catalog.list_items(&all, PROFILE, ListKind::Collection, late.id).await.unwrap().unwrap();
    assert_eq!(items.works, vec![up, inception]);
    let kids = Access::new(Some(vec![OTHER]), Vec::<Rule>::new());
    assert!(f.catalog.list_items(&kids, PROFILE, ListKind::Collection, late.id).await.unwrap().is_none());
    // Made smart, then manual again, it holds what the rule found.
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "year", "op": "at_least", "values": [2000] } ] } }))
    .unwrap();
    let change = CollectionChange { rule: Some(Some(rule)), ..CollectionChange::default() };
    assert_eq!(f.catalog.change_collection(late.id, change).await.unwrap().unwrap().kind, CollectionKind::Smart);
    let change = CollectionChange { rule: Some(None), title: Some("Late".into()), ..CollectionChange::default() };
    let late = f.catalog.change_collection(late.id, change).await.unwrap().unwrap();
    assert_eq!(late.kind, CollectionKind::Manual);
    let (works, _) = f.catalog.collection_works(&all, PROFILE, &late, Some("title"), 0, 10).await.unwrap();
    assert_eq!(works, vec![inception, up]);
    assert_eq!(f.catalog.collections_of_work(&all, up).await.unwrap(), vec![late.id]);
}

/// A row changing, however it's changed, tells its library's listeners,
/// and Home's rows arranged tell everyone's; a collection on no row tells
/// no one.
#[tokio::test]
async fn a_rows_works_changing_is_told() {
    let (f, [inception, heat, up, _]) = movies().await;
    let new = |title: &str| NewCollection { works: vec![heat], ..manual(title) };
    let row = f.catalog.add_collection(new("On Home")).await.unwrap();
    let off = f.catalog.add_collection(new("Off Home")).await.unwrap();
    assert!(f.catalog.set_rows(RowPlace::Home, &[row.id]).await.unwrap());
    let mut told = f.catalog.rows_changes();
    f.catalog.add_to_collection(off.id, &[up], None).await.unwrap();
    f.catalog.add_to_collection(row.id, &[inception], None).await.unwrap();
    f.catalog.add_to_collection(row.id, &[inception], None).await.unwrap();
    f.catalog.move_in_collection(row.id, inception, MoveTo::Index(0)).await.unwrap().unwrap();
    // Moved where it is, in its own order already: nothing changes.
    f.catalog.move_in_collection(row.id, inception, MoveTo::Index(0)).await.unwrap().unwrap();
    f.catalog.remove_from_collection(row.id, &[heat], None).await.unwrap();
    let renamed = CollectionChange { title: Some("Still on Home".into()), ..CollectionChange::default() };
    f.catalog.change_collection(row.id, renamed).await.unwrap().unwrap();
    let summary = CollectionChange { summary: Some(Some("Not on the row".into())), ..CollectionChange::default() };
    f.catalog.change_collection(row.id, summary).await.unwrap().unwrap();
    assert!(f.catalog.set_rows(RowPlace::Library(MOVIES), &[off.id]).await.unwrap());
    assert!(f.catalog.set_rows(RowPlace::Library(MOVIES), &[off.id]).await.unwrap());
    assert!(f.catalog.set_rows(RowPlace::Home, &[off.id, row.id]).await.unwrap());
    assert!(f.catalog.remove_collection(row.id).await.unwrap());
    let told: Vec<Option<Uuid>> = std::iter::from_fn(|| told.try_recv().ok()).collect();
    // Added, moved, taken out, renamed, a library's rows arranged, Home's
    // arranged, and a row deleted; adding what's there, a summary a row
    // doesn't show, or rows arranged as they were, changes nothing.
    assert_eq!(told, [Some(MOVIES), Some(MOVIES), Some(MOVIES), Some(MOVIES), Some(MOVIES), None, Some(MOVIES)]);
}

#[tokio::test]
async fn rows_are_set_in_order() {
    let (f, _) = movies().await;
    let mut ids = Vec::new();
    for (library, title) in [(OTHER, "Bedtime"), (MOVIES, "Late Night")] {
        let made = f.catalog.add_collection(NewCollection { library, ..manual(title) }).await.unwrap();
        ids.push(made.id);
    }
    assert!(f.catalog.set_rows(RowPlace::Home, &ids).await.unwrap());
    let home: Vec<Uuid> = f.catalog.row_collections(RowPlace::Home).await.unwrap().iter().map(|c| c.id).collect();
    assert_eq!(home, ids);
    // A library's home holds its own.
    assert!(!f.catalog.set_rows(RowPlace::Library(MOVIES), &ids).await.unwrap());
    assert!(f.catalog.set_rows(RowPlace::Library(MOVIES), &[]).await.unwrap());
    assert!(f.catalog.row_collections(RowPlace::Library(MOVIES)).await.unwrap().is_empty());
}

#[tokio::test]
async fn playlists_are_their_profiles() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let all = Access::everything();
    let sunday = f.catalog.add_playlist(&all, PROFILE, "Sunday", None, &[heat, up, heat]).await.unwrap();
    let taken = f.catalog.add_playlist(&all, PROFILE, "sunday", None, &[]).await;
    assert!(matches!(taken, Err(CatalogError::Invalid { field: "title", .. })));
    assert!(f.catalog.playlist(Uuid::from_u128(4001), sunday.id).await.unwrap().is_none(), "nobody else's");
    let made = f.catalog.add_to_playlist(&all, PROFILE, sunday.id, &[inception], Some(0)).await.unwrap().unwrap();
    let entries = f.catalog.playlist_entries(&all, &sunday).await.unwrap();
    let works: Vec<Uuid> = entries.iter().map(|e| e.work).collect();
    assert_eq!(works, vec![inception, heat, up, heat], "a work twice is two entries");
    f.catalog.move_in_playlist(PROFILE, sunday.id, made[0].id, MoveTo::Index(3)).await.unwrap().unwrap();
    assert_eq!(f.catalog.remove_from_playlist(PROFILE, sunday.id, &[entries[1].id]).await.unwrap(), Some(1));
    let items = f.catalog.list_items(&all, PROFILE, ListKind::Playlist, sunday.id).await.unwrap().unwrap();
    assert_eq!(items.works, vec![up, heat, inception]);
    // An entry its limits hide drops out.
    let kids = Access::new(Some(vec![OTHER]), Vec::<Rule>::new());
    assert!(f.catalog.playlist_entries(&kids, &sunday).await.unwrap().is_empty());
    let refused = f.catalog.add_to_playlist(&kids, PROFILE, sunday.id, &[heat], None).await;
    assert!(matches!(refused, Err(CatalogError::Invalid { .. })), "a work it doesn't see");
    // A smart one lists by its rule, for its profile.
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "genre", "op": "is", "values": ["Family"] } ] }, "sort": { "by": "title" } }))
    .unwrap();
    let family = f.catalog.add_playlist(&all, PROFILE, "Family", Some(&rule), &[]).await.unwrap();
    let found: Vec<Uuid> = f.catalog.playlist_entries(&all, &family).await.unwrap().iter().map(|e| e.work).collect();
    assert_eq!(found, vec![paddington, up]);
    assert!(f.catalog.remove_playlist(PROFILE, sunday.id).await.unwrap());
    assert_eq!(f.catalog.playlists(PROFILE).await.unwrap().len(), 1);
}

#[tokio::test]
async fn pages_after_opening_match_fresh_reads_across_the_end_of_the_kept_order() {
    let (f, [inception, heat, ..]) = movies().await;
    let all = Access::everything();
    let hidden = Access::new(None, vec![Rule { only: true, shown: vec!["Kids".into()], ..Rule::default() }]);
    let hand =
        f.catalog.add_collection(NewCollection { works: vec![inception, heat], ..manual("Hand") }).await.unwrap();
    f.fill(hand.id, 1100).await;
    let smart = async |by: &str| {
        let rule = SmartRule::parse(&json!({"version":1,"kind":"movie","sort":{"by":by}})).unwrap();
        f.catalog.add_collection(NewCollection { rule: Some(rule), ..manual(by) }).await.unwrap()
    };
    let fresh = Catalog::new(Context::new(f.clock.clone(), Arc::new(SeededRandom::new(7))), f.db.clone());
    for list in [hand, smart("title").await, smart("random").await] {
        let (look, ids) = f.catalog.collection_whole(&all, PROFILE, &list).await.unwrap();
        assert_eq!(look.first, ids[..16]);
        // Same profile and database version, different access.
        let none = f.catalog.collection_works_after(&hidden, PROFILE, &list, None, None, 5).await.unwrap().unwrap();
        assert_eq!(none.total, 0);
        assert!(none.items.is_empty());
        let mut after = None;
        let mut shown = Vec::new();
        loop {
            let page = f
                .catalog
                .collection_works_after(&all, PROFILE, &list, None, after.as_ref(), 128)
                .await
                .unwrap()
                .unwrap();
            let expected =
                fresh.collection_works_after(&all, PROFILE, &list, None, after.as_ref(), 128).await.unwrap().unwrap();
            assert_eq!(page, expected);
            assert_eq!(page.total, look.count);
            shown.extend(page.items);
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(shown, ids);
    }
}

#[tokio::test]
async fn a_limited_rule_keeps_its_works_in_another_order() {
    let (f, [inception, heat, up, _]) = movies().await;
    // The two best rated, listed by title: the same two, not the first two
    // by title.
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie",
        "sort": { "by": "audience_rating", "descending": true }, "limit": 2 }))
    .unwrap();
    let new = NewCollection {
        library: MOVIES,
        title: "Best two".into(),
        summary: None,
        rule: Some(rule),
        works: Vec::new(),
        builtin: None,
        kept_by: None,
    };
    let best = f.catalog.add_collection(new).await.unwrap();
    let all = Access::everything();
    let (own, total) = f.catalog.collection_works(&all, PROFILE, &best, None, 0, 10).await.unwrap();
    assert_eq!((own, total), (vec![inception, heat], 2));
    let (by_title, total) = f.catalog.collection_works(&all, PROFILE, &best, Some("title"), 0, 10).await.unwrap();
    assert_eq!((by_title, total), (vec![heat, inception], 2), "not Up");
    // Its own order saved as title lists it so too.
    let change = CollectionChange { sort: Some("title".into()), ..CollectionChange::default() };
    let best = f.catalog.change_collection(best.id, change).await.unwrap().unwrap();
    let (saved, _) = f.catalog.collection_works(&all, PROFILE, &best, None, 0, 10).await.unwrap();
    assert_eq!(saved, vec![heat, inception]);
    assert!(!saved.contains(&up));
}

#[tokio::test]
async fn a_library_lists_its_collections_by_title_newest_or_last_changed() {
    let (f, [inception, heat, _, _]) = movies().await;
    let mut made = Vec::new();
    for title in ["Autumn", "Late Night", "The Zebra Files"] {
        let new = NewCollection {
            library: MOVIES,
            title: title.into(),
            summary: None,
            rule: None,
            works: vec![heat],
            builtin: None,
            kept_by: None,
        };
        made.push(f.catalog.add_collection(new).await.unwrap().id);
        f.clock.advance(std::time::Duration::from_secs(60));
    }
    let titles = |list: Vec<catalog::Collection>| list.into_iter().map(|c| c.title).collect::<Vec<_>>();
    // A to Z by sort title: "The" doesn't count.
    let by_title = f.catalog.library_collections_in(MOVIES, CollectionOrder::Title).await.unwrap();
    assert_eq!(titles(by_title), ["Autumn", "Late Night", "The Zebra Files"]);
    let by_added = f.catalog.library_collections_in(MOVIES, CollectionOrder::Added).await.unwrap();
    assert_eq!(titles(by_added), ["The Zebra Files", "Late Night", "Autumn"]);
    // Works added count as a change; the first one made is now the last changed.
    f.catalog.add_to_collection(made[0], &[inception], None).await.unwrap();
    let by_updated = f.catalog.library_collections_in(MOVIES, CollectionOrder::Updated).await.unwrap();
    assert_eq!(titles(by_updated), ["Autumn", "The Zebra Files", "Late Night"]);
    // As does a new name.
    f.clock.advance(std::time::Duration::from_secs(60));
    let change = CollectionChange { title: Some("Late Late Night".into()), ..CollectionChange::default() };
    let renamed = f.catalog.change_collection(made[1], change).await.unwrap().unwrap();
    assert!(renamed.updated > renamed.created);
    let by_updated = f.catalog.library_collections_in(MOVIES, CollectionOrder::Updated).await.unwrap();
    assert_eq!(titles(by_updated)[0], "Late Late Night");
    // What changes nothing doesn't count: the same name again, works it
    // holds already, one it doesn't taken out, a work moved where it is.
    f.clock.advance(std::time::Duration::from_secs(60));
    let same = CollectionChange { title: Some("Autumn".into()), ..CollectionChange::default() };
    f.catalog.change_collection(made[0], same).await.unwrap().unwrap();
    f.catalog.add_to_collection(made[0], &[heat], None).await.unwrap();
    f.catalog.remove_from_collection(made[2], &[inception], None).await.unwrap();
    f.catalog.move_in_collection(made[2], heat, MoveTo::Index(0)).await.unwrap().unwrap();
    let by_updated = f.catalog.library_collections_in(MOVIES, CollectionOrder::Updated).await.unwrap();
    assert_eq!(titles(by_updated)[0], "Late Late Night");
    // A tool taking one over moves its seq, not its place in that order;
    // the same tool again moves nothing.
    let before = f.catalog.collection(made[0]).await.unwrap().unwrap();
    let tool = Some((Uuid::from_u128(77), "Library sync".to_owned()));
    f.catalog.add_to_collection(made[0], &[heat], tool.clone()).await.unwrap();
    let taken = f.catalog.collection(made[0]).await.unwrap().unwrap();
    assert!(taken.seq > before.seq);
    assert_eq!((taken.updated, taken.kept_by_name.as_deref()), (before.updated, Some("Library sync")));
    f.catalog.add_to_collection(made[0], &[heat], tool).await.unwrap();
    assert_eq!(f.catalog.collection(made[0]).await.unwrap().unwrap().seq, taken.seq);
}

/// A change that puts a collection on (or takes it off) Home's rows and its
/// library's home's.
fn placed(on_home: Option<bool>, on_library_home: Option<bool>) -> CollectionChange {
    CollectionChange { on_home, on_library_home, ..CollectionChange::default() }
}

/// Whether a change was refused for full rows, and on which field.
fn full<T: std::fmt::Debug>(changed: Result<T, CatalogError>) -> Option<&'static str> {
    match changed {
        Ok(_) => None,
        Err(CatalogError::Invalid { field, why: "catalog.collections.tooManyRows" }) => Some(field),
        Err(err) => panic!("{err}"),
    }
}

/// `n` empty collections in Movies, by title.
async fn many(f: &Fixture, n: usize) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for n in 0..n {
        ids.push(f.catalog.add_collection(manual(&format!("Pinned {n}"))).await.unwrap().id);
    }
    ids
}

fn manual(title: &str) -> NewCollection {
    NewCollection {
        library: MOVIES,
        title: title.to_owned(),
        summary: None,
        rule: None,
        works: Vec::new(),
        builtin: None,
        kept_by: None,
    }
}

#[tokio::test]
async fn pins_at_the_same_moment_never_fill_rows_past_their_limit() {
    let (f, _) = movies().await;
    let ids = many(&f, catalog::ROWS_AT_MOST + 2).await;
    let (first, rest) = ids.split_at(catalog::ROWS_AT_MOST - 1);
    assert!(f.catalog.set_rows(RowPlace::Home, first).await.unwrap());
    // Room for one: of three at once, one goes on, last.
    let pin = |id: Uuid| f.catalog.change_collection(id, placed(Some(true), None));
    let (a, b, c) = tokio::join!(pin(rest[0]), pin(rest[1]), pin(rest[2]));
    let mut refused = [full(a), full(b), full(c)];
    refused.sort_unstable();
    assert_eq!(refused, [None, Some("on_home"), Some("on_home")]);
    let home = f.catalog.row_collections(RowPlace::Home).await.unwrap();
    assert_eq!(home.len(), catalog::ROWS_AT_MOST);
    assert_eq!(&home[..first.len()].iter().map(|c| c.id).collect::<Vec<_>>(), first, "the others stay, in order");
    // One there already is left as it is, though the rows are full. Taken
    // off, it makes room.
    assert_eq!(full(f.catalog.change_collection(first[1], placed(Some(true), None)).await), None);
    assert_eq!(f.catalog.row_collections(RowPlace::Home).await.unwrap(), home);
    assert_eq!(full(f.catalog.change_collection(first[0], placed(Some(false), None)).await), None);
    assert_eq!(f.catalog.row_collections(RowPlace::Home).await.unwrap().len(), catalog::ROWS_AT_MOST - 1);
}

/// A change with any part refused saves none of it, and tells no one: not
/// its other fields, nor a place on other rows that had room.
#[tokio::test]
async fn a_change_refused_a_row_saves_nothing() {
    let (f, [inception, ..]) = movies().await;
    let ids = many(&f, catalog::ROWS_AT_MOST + 1).await;
    let (on_library_home, rest) = ids.split_at(catalog::ROWS_AT_MOST);
    assert!(f.catalog.set_rows(RowPlace::Library(MOVIES), on_library_home).await.unwrap());
    let id = rest[0];
    f.catalog.add_to_collection(id, &[inception], None).await.unwrap();
    let before = f.catalog.collection(id).await.unwrap().unwrap();
    let mut told = f.catalog.rows_changes();
    // Home has room; the library's home hasn't.
    let rule = json!({ "version": 1, "kind": "movie" });
    let change = CollectionChange {
        title: Some("Renamed".into()),
        summary: Some(Some("What it's about".into())),
        sort: Some("title".into()),
        rule: Some(Some(SmartRule::parse(&rule).unwrap())),
        ..placed(Some(true), Some(true))
    };
    let refused = f.catalog.change_collection(id, change.clone()).await;
    assert_eq!(full(refused), Some("on_library_home"));
    assert_eq!(f.catalog.collection(id).await.unwrap().unwrap(), before);
    let (works, _) = f.catalog.collection_works(&Access::everything(), PROFILE, &before, None, 0, 10).await.unwrap();
    assert_eq!(works, [inception], "its works too");
    assert!(told.try_recv().is_err(), "no one's told");
    // Nor is a new one made.
    let made = f.catalog.add_collection_to_rows(manual("Another"), true, true).await;
    assert_eq!(full(made), Some("on_library_home"));
    let another: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM collections WHERE title = 'Another'")
        .fetch_one(f.db.read())
        .await
        .unwrap();
    assert_eq!(another, 0);
    assert!(f.catalog.row_collections(RowPlace::Home).await.unwrap().is_empty());

    // With room, all of it's saved, last on both.
    assert_eq!(full(f.catalog.change_collection(ids[0], placed(None, Some(false))).await), None);
    assert_eq!(told.try_recv().unwrap(), Some(MOVIES));
    let changed = f.catalog.change_collection(id, change).await.unwrap().unwrap();
    assert_eq!((changed.title.as_str(), changed.kind), ("Renamed", CollectionKind::Smart));
    for place in [RowPlace::Home, RowPlace::Library(MOVIES)] {
        assert_eq!(f.catalog.row_collections(place).await.unwrap().last().map(|c| c.id), Some(id));
    }
    let told: Vec<Option<Uuid>> = std::iter::from_fn(|| told.try_recv().ok()).collect();
    assert_eq!(told, [None, Some(MOVIES)]);
}

#[tokio::test]
async fn an_empty_viewer_collection_is_listed_unless_limits_empty_it() {
    let (f, [inception, heat, up, _]) = movies().await;
    for work in [inception, heat, up] {
        f.sql(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?2, ?1, 1, 1, 0)",
            work,
            PROFILE,
        )
        .await;
    }
    // Unwatched, or (any) in My List and unwatched: both about the viewer.
    let rules = [
        json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] } }),
        json!({ "version": 1, "kind": "movie", "match": { "any": [
            { "field": "in_my_list", "op": "is", "values": [true] },
            { "all": [ { "field": "genre", "op": "is", "values": ["Family"] },
                       { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] } ] } }),
    ];
    let all = Access::everything();
    // Limits that let through only works labelled as none here are.
    let nothing = Access::new(None, vec![Rule { only: true, shown: vec!["Kids".into()], ..Rule::default() }]);
    for (n, rule) in rules.into_iter().enumerate() {
        let made = f
            .catalog
            .add_collection(NewCollection {
                library: MOVIES,
                title: format!("Not seen {n}"),
                summary: None,
                rule: Some(SmartRule::parse(&rule).unwrap()),
                works: Vec::new(),
                builtin: None,
                kept_by: None,
            })
            .await
            .unwrap();
        let (_, count) = f.catalog.collection_works(&all, PROFILE, &made, None, 0, 1).await.unwrap();
        assert_eq!(count, 0, "all watched");
        assert!(f.catalog.listed_when_empty(&all, PROFILE, &made).await.unwrap(), "emptied by what it watched");
        assert!(!f.catalog.listed_when_empty(&nothing, PROFILE, &made).await.unwrap(), "emptied by its limits");
    }
}

/// A library's collections are worked out together for a list: each is
/// shown, holding what it does, exactly as it would be asked alone.
#[tokio::test]
async fn collections_listed_together_are_shown_as_each_would_be_alone() {
    let (f, [inception, heat, _, paddington]) = movies().await;
    // A show whose third episode has no copy left, and whose second is in
    // the first's file, so is never listed itself.
    let [show, season, first, second, third] = [701, 702, 703, 704, 705].map(Uuid::from_u128);
    let mut tx = f.db.write().await.unwrap();
    for (id, kind, parent, copies) in [
        (show, "show", None, 0),
        (season, "season", Some(show), 0),
        (first, "episode", Some(season), 1),
        (second, "episode", Some(season), 1),
        (third, "episode", Some(season), 0),
    ] {
        sqlx::query(
            r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", origin, seq)
               VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'a title', 1, 'provider', 0)"#,
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(show)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(MOVIES)
        .bind(id)
        .bind(parent)
        .bind(show)
        .bind(kind)
        .bind(copies)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for (copy, work, part_of) in [(801, first, None), (802, second, Some(Uuid::from_u128(801))), (803, third, None)] {
        sqlx::query(
            "INSERT INTO copies (id, work_id, part_of, origin, added, seq) VALUES (?1, ?2, ?3, 'scanned', 0, 0)",
        )
        .bind(Uuid::from_u128(copy))
        .bind(work)
        .bind(part_of)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for (work, kind, value) in
        [(heat, "label", "Scary"), (first, "genre", "Crime"), (second, "genre", "Western"), (third, "genre", "Family")]
    {
        sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, ?2, ?3)")
            .bind(work)
            .bind(kind)
            .bind(value)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    // The profile has seen everything but Up.
    for work in [inception, heat, paddington, first, second, third] {
        f.sql(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?2, ?1, 1, 1, 0)",
            work,
            PROFILE,
        )
        .await;
    }

    let unwatched = json!({ "field": "watch_state", "op": "is", "values": ["unwatched"] });
    let listed = json!({ "field": "in_my_list", "op": "is", "values": [true] });
    let genre = |op: &str, genre: &str| json!({ "field": "genre", "op": op, "values": [genre] });
    let matches = [
        json!({ "all": [unwatched] }),
        json!({ "all": [listed] }),
        json!({ "all": [unwatched, genre("is", "Crime")] }),
        // Read after one that already leaves nothing.
        json!({ "all": [listed, genre("is", "Crime"), genre("is_not", "Family")] }),
        json!({ "all": [unwatched, genre("is", "Family")] }),
        json!({ "all": [genre("is_not", "Family"), listed] }),
        json!({ "all": [unwatched, genre("is", "Western")] }),
        json!({ "all": [listed, { "any": [genre("is", "Western"), genre("is", "Family")] }] }),
        json!({ "any": [listed, genre("is", "Western")] }),
        // Not about the viewer: hidden when it's empty.
        json!({ "all": [genre("is", "Crime")] }),
    ];
    let mut made = vec![f.catalog.add_collection(manual("By hand")).await.unwrap()];
    for library in [MOVIES, OTHER] {
        for kind in ["movie", "show", "episode"] {
            for matching in &matches {
                let sort = ["title", "random"][made.len() % 2];
                let rule = json!({ "version": 1, "kind": kind, "match": matching, "limit": 2, "sort": { "by": sort } });
                let rule = Some(SmartRule::parse(&rule).unwrap());
                // Not kept, so no library refuses a kind it doesn't hold.
                let id = Uuid::from_u128(9000 + made.len() as u128);
                made.push(Collection { id, library, rule, kind: CollectionKind::Smart, ..made[0].clone() });
            }
        }
    }
    let hiding = |label: &str| vec![Rule { hidden: vec![label.into()], ..Rule::default() }];
    let accesses = [
        Access::everything(),
        Access::new(None, hiding("Scary")),
        Access::new(Some(vec![OTHER]), Vec::new()),
        Access::new(None, vec![Rule { only: true, shown: vec!["Kids".into()], ..Rule::default() }]),
    ];
    let mut emptied = Vec::new();
    for access in &accesses {
        let mut expected = Vec::new();
        for collection in &made {
            let (works, held) = f.catalog.collection_works(access, PROFILE, collection, None, 0, 100).await.unwrap();
            // What its rule finds without its conditions about the viewer.
            let anyone = match collection.rule.as_ref().filter(|r| r.for_the_viewer()) {
                Some(rule) => {
                    let (rule, scope) = (rule.without_the_viewer(), RuleScope::Library(collection.library));
                    f.catalog.evaluate_rule(access, PROFILE, &rule, scope, 0, 1).await.unwrap().total
                }
                None => 0,
            };
            let shown = f.catalog.collection_shown_to(access, PROFILE, collection).await.unwrap();
            assert_eq!(shown, held > 0 || anyone > 0, "{:?} as {access:?}", collection.rule);
            if shown {
                expected.push((collection.id, held, works));
            }
        }
        let shown = f.catalog.collections_shown(access, PROFILE, made.clone(), false).await.unwrap();
        let shown: Vec<(Uuid, i64, Vec<Uuid>)> =
            shown.into_iter().map(|(collection, look)| (collection.id, look.count, look.first)).collect();
        assert_eq!(shown, expected, "as {access:?}");
        // Whether any is, wherever it comes.
        let any = async |of: &[Collection]| f.catalog.any_collection_shown(access, PROFILE, of).await.unwrap();
        assert_eq!(any(&made).await, !shown.is_empty(), "as {access:?}");
        let is = |c: &Collection| shown.iter().any(|(id, ..)| *id == c.id);
        let hidden: Vec<Collection> = made.iter().filter(|c| !is(c)).cloned().collect();
        assert!(!any(&hidden).await, "as {access:?}");
        if let Some(last) = made.iter().find(|c| is(c)) {
            assert!(any(&[&hidden[..], std::slice::from_ref(last)].concat()).await, "as {access:?}");
        }
        emptied.push(shown.iter().filter(|(_, count, _)| *count == 0).count());
        let admin = f.catalog.collections_shown(access, PROFILE, made.clone(), true).await.unwrap();
        assert_eq!(admin.len(), made.len(), "administrators see every one");
    }
    assert!(emptied[0] > emptied[1] && emptied[1] > emptied[2] && emptied[2] > 0, "{emptied:?}");
    assert_eq!(emptied[3], 0, "its limits hide everything, so nothing's listed");
}

/// A smart collection made manual as its rule changes keeps what the rule
/// it has then finds, not the one it had; and is sorted as asked.
#[tokio::test]
async fn a_smart_collection_made_manual_keeps_what_its_rule_finds_then() {
    let (f, [inception, heat, up, _]) = movies().await;
    let rule = Some(SmartRule::parse(&family("is")).unwrap());
    let made = f.catalog.add_collection(NewCollection { rule, ..manual("Family") }).await.unwrap();
    let all = Access::everything();
    let holds = async |collection: &Collection| {
        f.catalog.collection_works(&all, PROFILE, collection, None, 0, 10).await.unwrap().0
    };
    assert_eq!(holds(&made).await, [up]);
    // Another change is giving it another rule: written, not yet committed.
    let mut other = f.db.write().await.unwrap();
    sqlx::query("UPDATE collections SET rule = ?2 WHERE id = ?1")
        .bind(made.id)
        .bind(family("is_not").to_string())
        .execute(&mut *other)
        .await
        .unwrap();
    let by_hand = CollectionChange { sort: Some("title".into()), ..made_manual() };
    let kept = done_during(f.catalog.change_collection(made.id, by_hand), f.commit_as_they_wait(other, 1)).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!((kept.kind, kept.sort.as_str()), (CollectionKind::Manual, "title"));
    assert_eq!(holds(&kept).await, [heat, inception]);
}

/// Titles brought from Plex as one of them is removed: it's left out and
/// counted, and the rest are added in order; brought again once it's back,
/// it alone is added. Added by hand, they're all refused, as before.
#[tokio::test]
async fn titles_brought_as_one_is_removed_leave_it_out_alone() {
    let (f, [inception, heat, up, _]) = movies().await;
    let made = f.catalog.add_collection(manual("Favorites")).await.unwrap();
    let holds =
        async || f.catalog.collection_works(&Access::everything(), PROFILE, &made, None, 0, 10).await.unwrap().0;
    let films = [up, heat, inception];
    let mut other = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(heat).execute(&mut *other).await.unwrap();
    let brought = async {
        let mut tx = f.db.write().await?;
        let written = f.catalog.fill_moved_collection(&mut tx, made.id, &films, &CollectionCare::default()).await?;
        tx.commit().await?;
        Ok::<_, CatalogError>(written.map(|w| w.left_out))
    };
    let left_out = done_during(brought, f.commit_as_they_wait(other, 1)).await.unwrap();
    assert_eq!(left_out, Some(1));
    assert_eq!(holds().await, [up, inception]);
    let by_hand = f.catalog.add_to_collection(made.id, &films, None).await;
    assert!(matches!(by_hand, Err(CatalogError::Invalid { .. })), "{by_hand:?}");

    f.sql(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         VALUES (?1, ?2, ?2, 'movie', 1, 1, 0)",
        MOVIES,
        heat,
    )
    .await;
    for _ in 0..2 {
        let mut tx = f.db.write().await.unwrap();
        let written = f.catalog.fill_moved_collection(&mut tx, made.id, &films, &CollectionCare::default()).await;
        tx.commit().await.unwrap();
        assert_eq!(written.unwrap().unwrap().left_out, 0);
        assert_eq!(holds().await, [up, inception, heat]);
    }
}

/// A collection as full as it may be takes the titles it holds again,
/// which add none, and refuses one more; a title named twice is one.
#[tokio::test]
async fn a_full_collection_has_room_for_what_it_holds() {
    let (f, [inception, heat, ..]) = movies().await;
    let made = f.catalog.add_collection(manual("Everything")).await.unwrap();
    f.catalog.add_to_collection(made.id, &[inception], None).await.unwrap();
    f.fill(made.id, catalog::COLLECTION_WORKS_AT_MOST - 1).await;
    assert_eq!(f.catalog.add_to_collection(made.id, &[inception], None).await.unwrap(), Some(0));
    let one_more = f.catalog.add_to_collection(made.id, &[inception, heat], None).await;
    assert!(matches!(one_more, Err(CatalogError::Invalid { why: "catalog.collections.tooManyWorks", .. })));
    // With room for one, one named twice is one.
    f.sql(
        "DELETE FROM collection_works WHERE collection_id = ?1 AND work_id =
             (SELECT work_id FROM collection_works WHERE work_id <> ?2 LIMIT 1)",
        made.id,
        inception,
    )
    .await;
    assert_eq!(f.catalog.add_to_collection(made.id, &[heat, inception, heat], None).await.unwrap(), Some(1));
}

/// A move fills a nearly full collection as far as it goes, in Plex's order,
/// and says how many had no room; whoever adds a title at that moment takes
/// a place of it. One it makes is filled so too.
#[tokio::test]
async fn a_move_fills_a_collection_as_far_as_it_goes() {
    let (mut f, [inception, heat, up, paddington]) = movies().await;
    let alien = f.movie("Alien", 1979, &[], 8.5, MOVIES, 7).await;
    let jaws = f.movie("Jaws", 1975, &[], 8.1, MOVIES, 7).await;
    let made = f.catalog.add_collection(manual("Everything")).await.unwrap();
    f.catalog.add_to_collection(made.id, &[inception], None).await.unwrap();
    // It holds all but three of what it may.
    let most = i64::try_from(catalog::COLLECTION_WORKS_AT_MOST).unwrap();
    f.fill(made.id, catalog::COLLECTION_WORKS_AT_MOST - 4).await;
    let count = async |id: Uuid| -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM collection_works WHERE collection_id = ?1")
            .bind(id)
            .fetch_one(f.db.read())
            .await
            .unwrap()
    };
    assert_eq!(count(made.id).await, most - 3);
    // Someone adds a film, written and not yet committed: it holds all but two.
    let mut other = f.db.write().await.unwrap();
    sqlx::query("INSERT INTO collection_works (collection_id, work_id, position, source) VALUES (?1, ?2, 3, 'owner')")
        .bind(made.id)
        .bind(paddington)
        .execute(&mut *other)
        .await
        .unwrap();
    // One gone from the library, and one it holds, take none of the room.
    let films = [Uuid::from_u128(9_999_999), alien, inception, up, heat];
    let fill = async || {
        let mut tx = f.db.write().await?;
        let written = f.catalog.fill_moved_collection(&mut tx, made.id, &films, &CollectionCare::default()).await?;
        tx.commit().await?;
        Ok::<_, CatalogError>(written.map(|w| (w.left_out, w.no_room)))
    };
    let filled = done_during(fill(), f.commit_as_they_wait(other, 1)).await.unwrap();
    assert_eq!(filled, Some((1, 1)));
    let last: Vec<Uuid> = sqlx::query_scalar(
        "SELECT work_id FROM collection_works WHERE collection_id = ?1 AND position > 2 ORDER BY position",
    )
    .bind(made.id)
    .fetch_all(f.db.read())
    .await
    .unwrap();
    assert_eq!((count(made.id).await, last), (most, vec![paddington, alien, up]), "in Plex's order");
    // Again, it's full: nothing's added, nor said to be.
    assert_eq!(fill().await.unwrap(), Some((1, 1)));
    assert_eq!(count(made.id).await, most);

    // One made with more than it may hold.
    let mut works = vec![up];
    let fillers: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM works WHERE title = 'Filler'").fetch_all(f.db.read()).await.unwrap();
    works.extend(fillers);
    works.extend([alien, inception, paddington, heat, up, jaws]);
    let new = NewCollection { works, ..manual("Too many") };
    let mut tx = f.db.write().await.unwrap();
    let written = f.catalog.make_moved_collection(&mut tx, &new, &CollectionCare::default()).await.unwrap();
    tx.commit().await.unwrap();
    // Paddington is another library's.
    assert_eq!((written.left_out, written.no_room), (1, 1));
    assert_eq!(count(written.id).await, most);
}

/// What `change` returns, with `others` done while it runs. They're to be
/// done before it is: it waits to write each time they commit.
async fn done_during<T: std::fmt::Debug>(change: impl Future<Output = T>, others: impl Future<Output = ()>) -> T {
    let mut change = std::pin::pin!(change);
    tokio::select! {
        biased;
        early = &mut change => panic!("the change was done before the others were: {early:?}"),
        () = others => {}
    }
    change.await
}

/// A rule of the movies whose genre `op` Family.
fn family(op: &str) -> serde_json::Value {
    json!({ "version": 1, "kind": "movie",
            "match": { "all": [ { "field": "genre", "op": op, "values": ["Family"] } ] } })
}

/// A smart collection made manual, as `PROFILE` with no limits asks it.
fn made_manual() -> CollectionChange {
    CollectionChange { rule: Some(None), by: Some((PROFILE, Access::everything())), ..CollectionChange::default() }
}

/// A smart playlist made a list as its rule changes keeps what the rule it
/// has then finds, not what the one it had did.
#[tokio::test]
async fn a_smart_playlist_made_a_list_keeps_what_its_rule_finds_then() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let rule = SmartRule::parse(&family("is")).unwrap();
    let all = Access::everything();
    let made = f.catalog.add_playlist(&all, PROFILE, "Family", Some(&rule), &[]).await.unwrap();
    assert_eq!(f.playlist_works(made.id).await, [paddington, up]);
    let mut other = f.db.write().await.unwrap();
    sqlx::query("UPDATE playlists SET rule = ?2 WHERE id = ?1")
        .bind(made.id)
        .bind(family("is_not").to_string())
        .execute(&mut *other)
        .await
        .unwrap();
    let change = f.catalog.change_playlist(&all, PROFILE, made.id, None, Some(None));
    let kept = done_during(change, f.commit_as_they_wait(other, 1)).await.unwrap().unwrap();
    assert_eq!(kept.rule, None);
    assert_eq!(f.playlist_works(made.id).await, [heat, inception]);

    // Deleted meanwhile, it isn't there to change.
    f.catalog.change_playlist(&all, PROFILE, made.id, None, Some(Some(&rule))).await.unwrap().unwrap();
    let mut other = f.db.write().await.unwrap();
    sqlx::query("DELETE FROM playlists WHERE id = ?1").bind(made.id).execute(&mut *other).await.unwrap();
    let change = f.catalog.change_playlist(&all, PROFILE, made.id, None, Some(None));
    assert_eq!(done_during(change, f.commit_as_they_wait(other, 1)).await.unwrap(), None);
}

/// Asked twice at once to be a list, a smart playlist holds what it found
/// once: the second finds a list, and changes nothing.
#[tokio::test]
async fn a_smart_playlist_made_a_list_twice_at_once_holds_its_titles_once() {
    let (f, [_, _, up, paddington]) = movies().await;
    let rule = SmartRule::parse(&family("is")).unwrap();
    let all = Access::everything();
    let made = f.catalog.add_playlist(&all, PROFILE, "Family", Some(&rule), &[]).await.unwrap();
    let ask = || f.catalog.change_playlist(&all, PROFILE, made.id, None, Some(None));
    let holding = f.db.write().await.unwrap();
    let both = async { tokio::join!(ask(), ask()) };
    let (first, second) = done_during(both, f.commit_as_they_wait(holding, 2)).await;
    assert_eq!(first.unwrap().unwrap().rule, None);
    let second = second.unwrap().unwrap();
    assert_eq!(second.rule, None);
    assert_eq!(f.playlist_works(made.id).await, [paddington, up]);

    // Nor does asking later count as a change to it.
    f.clock.advance(std::time::Duration::from_secs(60));
    assert_eq!(ask().await.unwrap().unwrap(), second);
    let named = f.catalog.change_playlist(&all, PROFILE, made.id, Some("Family"), Some(None)).await;
    assert_eq!(named.unwrap().unwrap(), second);
    assert_eq!(f.playlist_works(made.id).await, [paddington, up]);
}

/// What [`movies`] are made as, then Up's and Heat's duplicates.
const INCEPTION: Uuid = Uuid::from_u128(1);
const HEAT: Uuid = Uuid::from_u128(2);
const UP: Uuid = Uuid::from_u128(3);
const PADDINGTON: Uuid = Uuid::from_u128(4);
const UPS_TWIN: Uuid = Uuid::from_u128(5);
const HEATS_TWIN: Uuid = Uuid::from_u128(6);

/// Asks for a smart collection of Movies by year to be made manual, and a
/// playlist by the same rule a list: the works each then holds. Each of
/// `changes` (SQL, and the works it's given) is committed as the change next
/// waits to write, having found its titles without it. The duplicates are in
/// no library.
async fn made_manual_as(changes: &[(&'static str, [Uuid; 2])]) -> [Vec<Uuid>; 2] {
    let all = Access::everything();
    let mut held = [Vec::new(), Vec::new()];
    for (n, held) in held.iter_mut().enumerate() {
        let (mut f, _) = movies().await;
        for (title, year, twin) in [("Up", 2009, UPS_TWIN), ("Heat", 1995, HEATS_TWIN)] {
            assert_eq!(f.movie(title, year, &[], 8.0, MOVIES, 60).await, twin);
            f.sql("DELETE FROM library_works WHERE work_id IN (?1, ?2)", twin, twin).await;
        }
        let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "sort": { "by": "year" } })).unwrap();
        let new = NewCollection { rule: Some(rule.clone()), ..manual("By year") };
        let collection = f.catalog.add_collection(new).await.unwrap();
        let playlist = f.catalog.add_playlist(&all, PROFILE, "By year", Some(&rule), &[]).await.unwrap();
        // The writer is taken here first, and again each time straight after
        // the change, which waits for it before this does.
        let mut first = Some(f.db.write().await.unwrap());
        let others = async {
            for (sql, works) in changes {
                let mut other = match first.take() {
                    Some(first) => first,
                    None => f.db.write().await.unwrap(),
                };
                sqlx::query(*sql).bind(works[0]).bind(works[1]).execute(&mut *other).await.unwrap();
                f.commit_as_they_wait(other, 1).await;
            }
        };
        *held = if n == 0 {
            let kept = done_during(f.catalog.change_collection(collection.id, made_manual()), others).await;
            let kept = kept.unwrap().unwrap();
            assert_eq!(kept.kind, CollectionKind::Manual);
            f.catalog.collection_works(&all, PROFILE, &kept, None, 0, 10).await.unwrap().0
        } else {
            let change = f.catalog.change_playlist(&all, PROFILE, playlist.id, None, Some(None));
            assert_eq!(done_during(change, others).await.unwrap().unwrap().rule, None);
            // Its entries as they're kept, one that isn't shown too.
            sqlx::query_scalar("SELECT work_id FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position")
                .bind(playlist.id)
                .fetch_all(f.db.read())
                .await
                .unwrap()
        };
    }
    held
}

/// A title a scan removes just as a smart list is made one chosen by hand
/// is left out, and the rest are kept.
#[tokio::test]
async fn a_smart_list_made_manual_leaves_out_a_title_gone_meanwhile() {
    let left = [vec![HEAT, INCEPTION], vec![HEAT, INCEPTION, PADDINGTON]];
    // Gone from its library, its record kept for now; and its record too.
    for gone in ["DELETE FROM library_works WHERE work_id IN (?1, ?2)", "DELETE FROM works WHERE id IN (?1, ?2)"] {
        assert_eq!(made_manual_as(&[(gone, [UP, UP])]).await, left);
    }
}

/// One merged into its duplicate meanwhile is kept, as that; and another
/// merged as the titles are found again.
#[tokio::test]
async fn a_smart_list_made_manual_keeps_titles_merged_meanwhile() {
    let merged = "UPDATE library_works SET work_id = ?2, root_id = ?2 WHERE work_id = ?1";
    let held = made_manual_as(&[(merged, [UP, UPS_TWIN]), (merged, [HEAT, HEATS_TWIN])]).await;
    let movies = vec![HEATS_TWIN, UPS_TWIN, INCEPTION];
    assert_eq!(held, [movies.clone(), [movies, vec![PADDINGTON]].concat()]);
}

/// Titles going each time they're found again don't hold the change up for
/// good: after a few it's saved, without the one gone by then.
#[tokio::test]
async fn a_smart_list_made_manual_settles_as_titles_keep_going() {
    // Up and its duplicate merged into each other, over and over.
    let merged = "UPDATE library_works SET work_id = ?2, root_id = ?2 WHERE work_id = ?1";
    let there = (merged, [UP, UPS_TWIN]);
    let back = (merged, [UPS_TWIN, UP]);
    let held = made_manual_as(&[there, back, there, back, there, back]).await;
    assert_eq!(held, [vec![HEAT, INCEPTION], vec![HEAT, INCEPTION, PADDINGTON]]);
}

/// A smart collection or playlist whose rule this version can't read isn't
/// made a list, which would hold nothing: it's refused, and left as it was.
#[tokio::test]
async fn a_rule_this_version_cant_read_isnt_made_an_empty_list() {
    let (f, _) = movies().await;
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie" })).unwrap();
    let all = Access::everything();
    let collection =
        f.catalog.add_collection(NewCollection { rule: Some(rule.clone()), ..manual("Later") }).await.unwrap();
    let playlist = f.catalog.add_playlist(&all, PROFILE, "Later", Some(&rule), &[]).await.unwrap();
    for unreadable in [r#"{"version":2,"kind":"movie"}"#, r#"{"version":1,"kind":"podcast"}"#, "{"] {
        let mut tx = f.db.write().await.unwrap();
        for table in ["collections", "playlists"] {
            sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET rule = ?1 WHERE title = 'Later'")))
                .bind(unreadable)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let before = f.catalog.collection(collection.id).await.unwrap().unwrap();
        let change = CollectionChange { title: Some("Now".into()), ..made_manual() };
        let refused = f.catalog.change_collection(collection.id, change).await;
        assert!(matches!(refused, Err(CatalogError::RuleUnreadable)), "{refused:?}");
        assert_eq!(f.catalog.collection(collection.id).await.unwrap().unwrap(), before);
        assert_eq!(before.kind, CollectionKind::Smart);
        let refused = f.catalog.change_playlist(&all, PROFILE, playlist.id, Some("Now"), Some(None)).await;
        assert!(matches!(refused, Err(CatalogError::RuleUnreadable)), "{refused:?}");
        assert_eq!(f.catalog.playlist(PROFILE, playlist.id).await.unwrap().unwrap().title, "Later");
        for table in ["collections", "playlists"] {
            let kept: Option<String> =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT rule FROM {table} WHERE title = 'Later'")))
                    .fetch_one(f.db.read())
                    .await
                    .unwrap();
            assert_eq!(kept.as_deref(), Some(unreadable));
        }
    }
    // A new rule still takes its place.
    let change = CollectionChange { rule: Some(Some(rule)), ..CollectionChange::default() };
    let changed = f.catalog.change_collection(collection.id, change).await.unwrap().unwrap();
    assert!(changed.rule.is_some());
}

/// Finding which of the collections that hold nothing are still shown costs
/// about the same for many as for one: the library isn't read again for
/// each.
#[tokio::test]
async fn showing_many_emptied_collections_costs_about_what_one_does() {
    let (f, works) = movies().await;
    for work in works {
        f.sql(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?2, ?1, 1, 1, 0)",
            work,
            PROFILE,
        )
        .await;
    }
    let mut made = Vec::new();
    for n in 0..20 {
        let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "year", "op": "at_least", "values": [1900 + n] },
            { "field": "watch_state", "op": "is", "values": ["unwatched"] } ] } });
        let rule = Some(SmartRule::parse(&rule).unwrap());
        let new = NewCollection { rule, ..manual(&format!("Unwatched since {}", 1900 + n)) };
        made.push(f.catalog.add_collection(new).await.unwrap());
    }
    // SQLite counts the steps it takes on each of the readers.
    let steps = Arc::new(AtomicU64::new(0));
    let mut readers = Vec::new();
    for _ in 0..f.db.read().options().get_max_connections() {
        let mut reader = f.db.read().acquire().await.unwrap();
        let steps = steps.clone();
        reader.lock_handle().await.unwrap().set_progress_handler(1, move || {
            steps.fetch_add(1, Ordering::Relaxed);
            true
        });
        readers.push(reader);
    }
    drop(readers);
    // What it takes beyond what it does for an administrator, who's shown
    // every one.
    let extra = async |collections: &[Collection]| {
        let mut took = [u64::MAX; 2];
        // The least of a few: a reader's first time through takes more, to
        // prepare each statement.
        for _ in 0..4 {
            for (n, admin) in [true, false].into_iter().enumerate() {
                let before = steps.load(Ordering::Relaxed);
                let all = Access::everything();
                let shown = f.catalog.collections_shown(&all, PROFILE, collections.to_vec(), admin).await.unwrap();
                took[n] = took[n].min(steps.load(Ordering::Relaxed) - before);
                assert_eq!(shown.len(), collections.len());
                assert!(shown.iter().all(|(_, look)| look.count == 0));
            }
        }
        took[1] - took[0]
    };
    let (one, many) = (extra(&made[..1]).await, extra(&made).await);
    assert!(many < one * 3, "one took {one} steps, twenty {many}");
}

#[tokio::test]
async fn a_shuffle_lasts_the_day_in_the_servers_time_zone() {
    let (f, _) = movies().await;
    let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "sort": { "by": "random" } })).unwrap();
    let all = Access::everything();
    // New York: 23:30 UTC is 18:30 there, and an hour on, past UTC's
    // midnight, it's the same day there still.
    let context = Context::new(f.clock.clone(), Arc::new(SeededRandom::new(7)));
    context.set_zone(context::Zone::named("America/New_York").unwrap());
    let catalog = Catalog::new(context, f.db.clone());
    let order = async || -> Vec<Uuid> {
        let found = catalog.evaluate_rule(&all, PROFILE, &rule, RuleScope::Everywhere, 0, 10).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    };
    let to_midnight = 86_400 - NOW % 86_400;
    f.clock.advance(std::time::Duration::from_secs(to_midnight - 1800));
    let before = order().await;
    assert_eq!(before.len(), 4);
    f.clock.advance(std::time::Duration::from_secs(3600));
    assert_eq!(order().await, before, "the same day in New York");
}

/// A film in two libraries arrived in each on its own day: a collection's
/// rule goes by its library's, a playlist's by the newest the profile sees.
#[tokio::test]
async fn a_rules_date_added_is_its_own_librarys() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    // Up came to Movies 400 days ago, and to Kids Movies now.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         VALUES (?1, ?2, ?2, 'movie', 1, 1, ?3)",
    )
    .bind(OTHER)
    .bind(up)
    .bind(i64::try_from(NOW).unwrap() * 1000)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let all = Access::everything();
    let newest = json!({ "version": 1, "kind": "movie", "sort": { "by": "added", "descending": true } });
    assert_eq!(f.found(&all, newest.clone(), RuleScope::Library(MOVIES)).await, vec![inception, heat, up]);
    assert_eq!(f.found(&all, newest.clone(), RuleScope::Library(OTHER)).await, vec![up, paddington]);
    assert_eq!(f.found(&all, newest.clone(), RuleScope::Everywhere).await, vec![up, paddington, inception, heat]);
    // Everywhere is still only what the profile sees.
    let movies = Access::new(Some(vec![MOVIES]), Vec::<Rule>::new());
    assert_eq!(f.found(&movies, newest, RuleScope::Everywhere).await, vec![inception, heat, up]);
    let lately = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "added", "op": "in_last", "values": [30], "unit": "days" } ] } });
    assert_eq!(f.found(&all, lately.clone(), RuleScope::Library(MOVIES)).await, vec![inception]);
    let long_ago = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "added", "op": "not_in_last", "values": [30], "unit": "days" } ] } });
    assert_eq!(f.found(&all, long_ago.clone(), RuleScope::Library(MOVIES)).await, vec![heat, up]);
    assert_eq!(f.found(&all, long_ago.clone(), RuleScope::Everywhere).await, vec![heat]);
    // Its only copy is in Kids Movies: no date in Movies, whenever the
    // server first had it, so it was added there neither lately nor long ago.
    f.sql(
        "UPDATE library_works SET copies = 0, reachable = 0, added = NULL WHERE work_id = ?1 AND library_id = ?2",
        up,
        MOVIES,
    )
    .await;
    f.sql(
        "UPDATE works SET added = (SELECT added FROM library_works WHERE work_id = ?1 AND library_id = ?2) WHERE id = ?1",
        up,
        OTHER,
    )
    .await;
    assert_eq!(f.found(&all, lately.clone(), RuleScope::Library(MOVIES)).await, vec![inception]);
    assert_eq!(f.found(&movies, lately, RuleScope::Everywhere).await, vec![inception]);
    assert_eq!(f.found(&all, long_ago.clone(), RuleScope::Library(MOVIES)).await, vec![heat]);
    assert_eq!(f.found(&movies, long_ago, RuleScope::Everywhere).await, vec![heat]);
    // Never watched is still not watched lately.
    let unwatched = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "last_watched", "op": "not_in_last", "values": [30], "unit": "days" } ] } });
    assert_eq!(f.found(&all, unwatched, RuleScope::Library(MOVIES)).await, vec![heat, inception, up]);
}

#[tokio::test]
async fn rule_dates_count_days_in_the_servers_time_zone() {
    let mut f = fixture().await;
    // Now is 11:06 UTC on 2026-11-18, 01:06 on the 19th in Kiritimati
    // (UTC+14): one film arrived half an hour ago, on the 19th there, the
    // other two hours ago, on the 18th there.
    let lately = f.movie("Lately", 2026, &["Drama"], 7.0, MOVIES, 0).await;
    let earlier = f.movie("Earlier", 2026, &["Drama"], 7.0, MOVIES, 0).await;
    let now_ms = i64::try_from(NOW).unwrap() * 1000;
    let mut tx = f.db.write().await.unwrap();
    for (id, ago_ms) in [(lately, 30 * 60_000), (earlier, 2 * 3_600_000)] {
        sqlx::query("UPDATE library_works SET added = ?2 WHERE work_id = ?1")
            .bind(id)
            .bind(now_ms - ago_ms)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let context = Context::new(f.clock.clone(), Arc::new(SeededRandom::new(7)));
    context.set_zone(context::Zone::named("Pacific/Kiritimati").unwrap());
    let catalog = Catalog::new(context, f.db.clone());
    let all = Access::everything();
    let found = async |rule: serde_json::Value| -> Vec<Uuid> {
        let rule = SmartRule::parse(&rule).unwrap();
        let found = catalog.evaluate_rule(&all, PROFILE, &rule, RuleScope::Everywhere, 0, 10).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    };
    let on_the_19th = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "added", "op": "between", "values": ["2026-11-19", "2026-11-19"] } ] } });
    assert_eq!(found(on_the_19th).await, vec![lately], "the 19th there began at its midnight");
    let before = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "added", "op": "before", "values": ["2026-11-19"] } ] } });
    assert_eq!(found(before).await, vec![earlier], "the 18th there");
}

/// "Released in the last…" and "isn't in the last…" are of titles that are
/// out, today's too, as the server's time zone has it: one still to come,
/// or with no date, is in neither.
#[tokio::test]
async fn a_rule_on_what_was_lately_released_finds_only_what_is_out() {
    let mut f = fixture().await;
    // 01:06 on 2026-11-19 in Kiritimati, 11:06 on the 18th in UTC.
    let mut made = Vec::new();
    for (title, released) in [
        ("Tomorrow there", Some("2026-11-20")),
        ("Today there", Some("2026-11-19")),
        ("Today here", Some("2026-11-18")),
        ("Thirty days back here", Some("2026-10-19")),
        ("Thirty one days back here", Some("2026-10-18")),
        ("Long ago", Some("1995-12-15")),
        ("Undated", None),
    ] {
        let id = f.movie(title, 2026, &[], 7.0, MOVIES, 0).await;
        let mut tx = f.db.write().await.unwrap();
        // With no date, its year would do for one.
        let dated = "UPDATE works SET date = ?2, year = CASE WHEN ?2 IS NOT NULL THEN year END WHERE id = ?1";
        sqlx::query(dated).bind(id).bind(released).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        made.push(id);
    }
    let [_, there, here, thirty, more, old, _] = made[..] else { panic!("{made:?}") };
    for (zone, lately, before) in [
        ("UTC", vec![here, thirty], vec![more, old]),
        ("Pacific/Kiritimati", vec![there, here], vec![thirty, more, old]),
    ] {
        let context = Context::new(f.clock.clone(), Arc::new(SeededRandom::new(7)));
        context.set_zone(context::Zone::named(zone).unwrap());
        let catalog = Catalog::new(context, f.db.clone());
        for (op, expected) in [("in_last", lately), ("not_in_last", before)] {
            let rule = json!({ "version": 1, "kind": "movie", "sort": { "by": "released", "descending": true },
                "match": { "all": [ { "field": "released", "op": op, "values": [30], "unit": "days" } ] } });
            let rule = SmartRule::parse(&rule).unwrap();
            for scope in [RuleScope::Library(MOVIES), RuleScope::Everywhere] {
                let found = catalog.evaluate_rule(&Access::everything(), PROFILE, &rule, scope, 0, 10).await.unwrap();
                let ids: Vec<Uuid> = found.items.into_iter().map(|w| w.id).collect();
                assert_eq!((ids, found.total), (expected.clone(), expected.len() as i64), "{op}, {zone}");
            }
        }
    }
}

/// A rule finding what's in `collections`.
fn from(collections: &[Uuid]) -> SmartRule {
    let ids: Vec<String> = collections.iter().map(Uuid::to_string).collect();
    SmartRule::parse(&json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "collection", "op": "is", "values": ids } ] } }))
    .unwrap()
}

/// Asks for a collection to have `rule`, as `PROFILE`.
fn made_smart(rule: SmartRule) -> CollectionChange {
    CollectionChange {
        rule: Some(Some(rule)),
        by: Some((PROFILE, Access::everything())),
        ..CollectionChange::default()
    }
}

/// What a refused rule says, in English, and where.
fn refusal<T: std::fmt::Debug>(refused: Result<T, CatalogError>) -> (Vec<usize>, &'static str, String) {
    match refused {
        Err(CatalogError::Rule(problem)) => {
            let said = problem.why.render("en");
            (problem.condition, problem.part, said)
        }
        other => panic!("not refused by its rule: {other:?}"),
    }
}

/// A list a smart collection or playlist is made from stays one: smart, it
/// would leave them empty. The refusal names them, but for another profile's
/// playlist, which it only counts.
#[tokio::test]
async fn a_list_a_smart_one_names_isnt_made_smart() {
    let (f, [inception, heat, ..]) = movies().await;
    let all = Access::everything();
    let list = f.catalog.add_collection(manual("Favorites")).await.unwrap();
    f.catalog.add_to_collection(list.id, &[inception, heat], None).await.unwrap();
    let holds = async || f.catalog.collection_works(&all, PROFILE, &list, None, 0, 10).await.unwrap().0;
    let make =
        async || f.catalog.change_collection(list.id, made_smart(SmartRule::parse(&family("is")).unwrap())).await;
    let other = Uuid::from_u128(4001);

    let theirs = f.catalog.add_playlist(&all, other, "Secret", Some(&from(&[list.id])), &[]).await.unwrap();
    let (at, part, said) = refusal(make().await);
    assert_eq!((at, part), (vec![], "rule"));
    assert_eq!(
        said,
        "A smart rule can't use a smart collection, and this one is used by someone else's playlist. \
         Make a new smart collection instead."
    );
    let mine = f.catalog.add_playlist(&all, PROFILE, "Tonight", Some(&from(&[list.id])), &[]).await.unwrap();
    let smart =
        f.catalog.add_collection(NewCollection { rule: Some(from(&[list.id])), ..manual("Best") }).await.unwrap();
    let (.., said) = refusal(make().await);
    assert_eq!(
        said,
        "A smart rule can't use a smart collection, and this one is used by “Best”, your playlist “Tonight”, and \
         someone else's playlist. Make a new smart collection instead."
    );
    assert_eq!(holds().await, [inception, heat]);

    // With many, the last place counts the rest, before other people's.
    let mut more = Vec::new();
    for n in 1..=5 {
        let new = NewCollection { rule: Some(from(&[list.id])), ..manual(&format!("More {n}")) };
        more.push(f.catalog.add_collection(new).await.unwrap().id);
    }
    let (.., said) = refusal(make().await);
    assert!(said.contains("by “Best”, “More 1”, “More 2”, “More 3”, 3 more, and someone else's playlist."), "{said}");
    for id in more {
        f.catalog.remove_collection(id).await.unwrap();
    }

    // Nothing using it any more, it's made smart.
    f.catalog.remove_playlist(other, theirs.id).await.unwrap();
    f.catalog.remove_playlist(PROFILE, mine.id).await.unwrap();
    f.catalog.remove_collection(smart.id).await.unwrap();
    assert_eq!(make().await.unwrap().unwrap().kind, CollectionKind::Smart);
}

/// What uses a list is told by the libraries seen, by the question before
/// deleting it and by the refusal to make it smart alike.
#[tokio::test]
async fn what_uses_a_collection_is_told_by_the_libraries_seen() {
    let (f, _) = movies().await;
    let all = Access::everything();
    let list = f.catalog.add_collection(manual("Favorites")).await.unwrap().id;
    f.catalog.add_collection(NewCollection { rule: Some(from(&[list])), ..manual("Best") }).await.unwrap();
    f.catalog.add_playlist(&all, PROFILE, "Tonight", Some(&from(&[list])), &[]).await.unwrap();
    f.catalog.add_playlist(&all, Uuid::from_u128(4001), "Secret", Some(&from(&[list])), &[]).await.unwrap();
    let told = f.catalog.collection_uses(&all, PROFILE, list).await.unwrap();
    assert_eq!((told.collections, told.playlists, told.others), (vec!["Best".into()], vec!["Tonight".into()], 1));
    let elsewhere = Access::new(Some(vec![Uuid::from_u128(77)]), Vec::new());
    let told = f.catalog.collection_uses(&elsewhere, PROFILE, list).await.unwrap();
    assert_eq!((told.collections, told.playlists.len(), told.others), (vec![], 1, 1));

    // The refusal to make it smart tells the same.
    let make = async |by: (Uuid, Access)| {
        let rule = SmartRule::parse(&family("is")).unwrap();
        let change = CollectionChange { by: Some(by), ..made_smart(rule) };
        refusal(f.catalog.change_collection(list, change).await).2
    };
    let said = make((PROFILE, elsewhere.clone())).await;
    assert!(said.contains("used by your playlist “Tonight” and someone else's playlist."), "{said}");
    for playlist in f.catalog.playlists(PROFILE).await.unwrap() {
        f.catalog.remove_playlist(PROFILE, playlist.id).await.unwrap();
    }
    for playlist in f.catalog.playlists(Uuid::from_u128(4001)).await.unwrap() {
        f.catalog.remove_playlist(Uuid::from_u128(4001), playlist.id).await.unwrap();
    }
    assert_eq!(
        make((PROFILE, elsewhere)).await,
        "A smart rule can't use a smart collection, and this one is used by another rule. \
         Make a new smart collection instead."
    );
    assert!(make((PROFILE, all)).await.contains("used by “Best”."));
}

/// A list made smart as another list's rule comes to name it: whichever is
/// written first, the other is refused.
#[tokio::test]
async fn a_list_isnt_made_smart_as_a_rule_comes_to_name_it() {
    let (f, [inception, ..]) = movies().await;
    let all = Access::everything();
    let family = || made_smart(SmartRule::parse(&family("is")).unwrap());
    let list = async |title: &str| {
        let list = f.catalog.add_collection(manual(title)).await.unwrap().id;
        f.catalog.add_to_collection(list, &[inception], None).await.unwrap();
        list
    };
    // Makes a smart playlist or collection from `list`.
    let name_it = async |list: Uuid, playlist: bool| {
        let title = format!("From {list}");
        if playlist {
            f.catalog.add_playlist(&all, PROFILE, &title, Some(&from(&[list])), &[]).await.map(|_| ())
        } else {
            let new = NewCollection { rule: Some(from(&[list])), ..manual(&title) };
            f.catalog.add_collection(new).await.map(|_| ())
        }
    };
    // Asks for the second change once the first waits to write.
    async fn after_one<T>(db: &db::Db, change: impl Future<Output = T>) -> T {
        while db.waiting_to_write() < 1 {
            tokio::task::yield_now().await;
        }
        change.await
    }
    for playlist in [false, true] {
        let first = list(&format!("Named first {playlist}")).await;
        let holding = f.db.write().await.unwrap();
        let both = async {
            tokio::join!(name_it(first, playlist), after_one(&f.db, f.catalog.change_collection(first, family())))
        };
        let (naming, making) = done_during(both, f.commit_as_they_wait(holding, 2)).await;
        naming.unwrap();
        assert_eq!(refusal(making).1, "rule");

        let first = list(&format!("Smart first {playlist}")).await;
        let holding = f.db.write().await.unwrap();
        let both = async {
            tokio::join!(f.catalog.change_collection(first, family()), after_one(&f.db, name_it(first, playlist)))
        };
        let (making, naming) = done_during(both, f.commit_as_they_wait(holding, 2)).await;
        assert_eq!(making.unwrap().unwrap().kind, CollectionKind::Smart);
        assert_eq!(refusal(naming).0, [0]);
    }
}

/// A rule can't be given to the collection it names, nor to a playlist or
/// collection there already as the one it names is made smart.
#[tokio::test]
async fn a_rule_naming_what_isnt_a_list_is_refused_as_its_saved() {
    let (f, _) = movies().await;
    let all = Access::everything();
    let list = f.catalog.add_collection(manual("Favorites")).await.unwrap().id;
    let another = f.catalog.add_collection(manual("Another")).await.unwrap().id;
    let playlist = f.catalog.add_playlist(&all, PROFILE, "Tonight", None, &[]).await.unwrap().id;
    let own = refusal(f.catalog.change_collection(list, made_smart(from(&[list]))).await);
    assert_eq!((own.0, own.1), (vec![0], "values"), "{}", own.2);

    f.catalog.change_collection(list, made_smart(SmartRule::parse(&family("is")).unwrap())).await.unwrap();
    let rule = from(&[another, list]);
    let said = [
        refusal(f.catalog.change_collection(another, made_smart(rule.clone())).await),
        refusal(f.catalog.change_playlist(&all, PROFILE, playlist, None, Some(Some(&rule))).await),
        refusal(f.catalog.add_playlist(&all, PROFILE, "New", Some(&rule), &[]).await),
    ];
    for (at, part, why) in said {
        assert_eq!((at, part, why.as_str()), (vec![0], "values", "That isn't a collection a rule can use here."));
    }
}

/// A move fills a nearly full playlist as far as it goes, in Plex's order,
/// and says how many had no room; one it makes is filled so too.
#[tokio::test]
async fn a_move_fills_a_playlist_as_far_as_it_goes() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let made = f.catalog.add_playlist(&Access::everything(), PROFILE, "Everything", None, &[]).await.unwrap().id;
    // Inception over and over, each in a place of its own, and room for one.
    let most = catalog::ENTRIES_AT_MOST;
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < ?3)
         INSERT INTO playlist_entries (id, playlist_id, work_id, position)
         SELECT randomblob(16), ?1, ?2, n FROM n",
    )
    .bind(made)
    .bind(inception)
    .bind(i64::try_from(most - 1).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // One gone from here, and one it holds, take none of the room.
    let films = [Uuid::from_u128(9_999_999), inception, up, heat, paddington];
    for _ in 0..2 {
        let mut tx = f.db.write().await.unwrap();
        let written = f.catalog.fill_moved_playlist(&mut tx, PROFILE, made, &films).await.unwrap().unwrap();
        tx.commit().await.unwrap();
        let works = f.playlist_works(made).await;
        assert_eq!((works.len(), works.last()), (most, Some(&up)), "in Plex's order");
        assert_eq!((written.left_out, written.no_room), (1, 2));
    }

    // Exactly full, and one more that's gone from here: none had no room.
    let works = [vec![heat; most], vec![Uuid::from_u128(9_999_999)]].concat();
    let mut tx = f.db.write().await.unwrap();
    let written = f.catalog.make_moved_playlist(&mut tx, PROFILE, "Full", None, &works).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!((written.left_out, written.no_room), (1, 0));

    let works = [vec![Uuid::from_u128(9_999_999), up], vec![heat; most]].concat();
    let mut tx = f.db.write().await.unwrap();
    let written = f.catalog.make_moved_playlist(&mut tx, PROFILE, "New", None, &works).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!((written.left_out, written.no_room), (1, 1));
    assert_eq!(f.playlist_works(written.id).await, works[1..=most]);
}

#[tokio::test]
async fn replacing_a_playlists_entries_keeps_those_the_caller_doesnt_see_in_place() {
    let (f, [inception, heat, up, paddington]) = movies().await;
    let all = Access::everything();
    let playlist = f.catalog.add_playlist(&all, PROFILE, "Mixed", None, &[heat, paddington, up]).await.unwrap();
    let hidden = Access::new(Some(vec![MOVIES]), Vec::<Rule>::new());
    // Seen through Movies alone: Heat and Up, replaced by Up, Inception,
    // Heat; Paddington stays between where the first two were.
    let seen: Vec<Uuid> = f.catalog.playlist_entries(&hidden, &playlist).await.unwrap().iter().map(|e| e.id).collect();
    f.catalog
        .replace_playlist_entries(&hidden, PROFILE, playlist.id, &seen, &[up, inception, heat], None)
        .await
        .unwrap();
    let works: Vec<Uuid> = f.catalog.playlist_entries(&all, &playlist).await.unwrap().iter().map(|e| e.work).collect();
    assert_eq!(works, [up, paddington, inception, heat]);
    // Fewer than were seen: the rest's places go.
    let seen: Vec<Uuid> = f.catalog.playlist_entries(&hidden, &playlist).await.unwrap().iter().map(|e| e.id).collect();
    f.catalog.replace_playlist_entries(&hidden, PROFILE, playlist.id, &seen, &[heat], None).await.unwrap();
    let works: Vec<Uuid> = f.catalog.playlist_entries(&all, &playlist).await.unwrap().iter().map(|e| e.work).collect();
    assert_eq!(works, [heat, paddington]);
}

#[tokio::test]
async fn a_show_rule_finds_shows_by_their_episodes_release_dates() {
    let f = fixture().await;
    const TV: Uuid = Uuid::from_u128(1002);
    let mut tx = f.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'TV', 'shows', 3, 'en', 'US', 0, 0)",
    )
    .bind(TV)
    .execute(&mut *tx)
    .await
    .unwrap();
    // Each show: premiered in 2001, one season; its episodes' dates, and
    // whether each has a copy here. Now is 2026-11-16.
    let shows: [(u128, &[(&str, i64)]); 3] = [
        (100, &[("2001-01-01", 1), ("2026-11-12", 1)]),
        (200, &[("2001-01-01", 1), ("2026-10-01", 1)]),
        // Its new episode isn't here: Plex lists only what it has.
        (300, &[("2001-01-01", 1), ("2026-11-14", 0)]),
    ];
    for (n, episodes) in shows {
        let (show, season) = (Uuid::from_u128(n), Uuid::from_u128(n + 1));
        let mut works =
            vec![(show, "show", None, None, Some("2001-01-01"), 1), (season, "season", Some(show), Some(1), None, 1)];
        for (i, (date, copies)) in episodes.iter().enumerate() {
            let id = Uuid::from_u128(n + 2 + i as u128);
            works.push((id, "episode", Some(season), Some(i as i64 + 1), Some(*date), *copies));
        }
        for (id, kind, parent, index, date, copies) in works {
            sqlx::query(
                r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", date, origin, seq)
                   VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', ?5, ?6, 'provider', 0)"#,
            )
            .bind(id)
            .bind(kind)
            .bind(parent)
            .bind(show)
            .bind(index)
            .bind(date)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(TV)
            .bind(id)
            .bind(parent)
            .bind(show)
            .bind(kind)
            .bind(copies)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    // Show 300's new episode has a copy in another library.
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'More TV', 'shows', 4, 'en', 'US', 0, 0)",
    )
    .bind(Uuid::from_u128(1003))
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
         VALUES (?1, ?2, ?3, ?4, 'episode', 1)",
    )
    .bind(Uuid::from_u128(1003))
    .bind(Uuid::from_u128(303))
    .bind(Uuid::from_u128(301))
    .bind(Uuid::from_u128(300))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let all = Access::everything();
    let scope = RuleScope::Library(TV);
    let week = json!({ "version": 1, "kind": "show", "match": { "all": [
        { "field": "episode_released", "op": "in_last", "values": [7], "unit": "days" } ] } });
    assert_eq!(f.found(&all, week.clone(), scope).await, vec![Uuid::from_u128(100)], "only where it looks");
    let mut everywhere = f.found(&all, week, RuleScope::Everywhere).await;
    everywhere.sort();
    assert_eq!(everywhere, vec![Uuid::from_u128(100), Uuid::from_u128(300)]);
    // Any of its episodes: each show has one from 2001.
    let before = json!({ "version": 1, "kind": "show", "match": { "all": [
        { "field": "episode_released", "op": "before", "values": ["2002-01-01"] } ] } });
    assert_eq!(f.found(&all, before, scope).await.len(), 3);
    // The show's own date isn't its episodes'.
    let premiered = json!({ "version": 1, "kind": "show", "match": { "all": [
        { "field": "released", "op": "in_last", "values": [7], "unit": "days" } ] } });
    assert!(f.found(&all, premiered, scope).await.is_empty());
    // Only rules finding shows have it.
    let movies = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "episode_released", "op": "in_last", "values": [7], "unit": "days" } ] } });
    let problem = SmartRule::parse(&movies).unwrap_err();
    assert_eq!((problem.condition, problem.part), (vec![0], "field"));
    assert_eq!(problem.why.key(), "catalog.rules.onlyShows");
}

#[tokio::test]
async fn a_rule_sorts_by_content_rating_as_the_age_it_stands_for() {
    let mut f = fixture().await;
    // Each: its rating, the country it was given in, and the age that
    // makes it; a bare age is its number, and unrated has none.
    let rated: [(&str, Option<&str>, Option<&str>); 7] = [
        ("Bravo", Some("A"), Some("IN")),       // adults in India: 18
        ("Alpha", Some("A"), Some("DK")),       // all ages in Denmark: 0
        ("Delta", Some("06"), None),            // 6
        ("Echo", None, None),                   // unrated
        ("Charlie", Some("PG-13"), Some("US")), // 13
        ("Foxtrot", Some("12"), Some("GB")),    // 12
        ("Golf", Some("12A"), Some("GB")),      // 12, tied with Foxtrot
    ];
    let mut ids = Vec::new();
    for (title, rating, country) in rated {
        let id = f.movie(title, 2000, &[], 7.0, MOVIES, 1).await;
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE works SET content_rating = ?2, rating_country = ?3, min_age = NULL WHERE id = ?1")
            .bind(id)
            .bind(rating)
            .bind(country)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        ids.push((title, id));
    }
    f.catalog.rate_all().await.unwrap();
    let named = |found: Vec<Uuid>| -> Vec<&str> {
        found.iter().map(|id| ids.iter().find(|(_, i)| i == id).unwrap().0).collect()
    };
    let all = Access::everything();
    let rule = |descending: bool| {
        json!({ "version": 1, "kind": "movie", "match": { "all": [] },
                "sort": { "by": "content_rating", "descending": descending } })
    };
    // Youngest first, ties by title, unrated last.
    let youngest = named(f.found(&all, rule(false), RuleScope::Library(MOVIES)).await);
    assert_eq!(youngest, ["Alpha", "Delta", "Foxtrot", "Golf", "Charlie", "Bravo", "Echo"]);
    // Oldest first, ties still by title, unrated still last.
    let oldest = named(f.found(&all, rule(true), RuleScope::Library(MOVIES)).await);
    assert_eq!(oldest, ["Bravo", "Charlie", "Foxtrot", "Golf", "Delta", "Alpha", "Echo"]);
    // A page at a time agrees, unrated last too.
    let rule = SmartRule::parse(&rule(true)).unwrap();
    let (mut paged, mut after) = (Vec::new(), None);
    loop {
        let page = f
            .catalog
            .evaluate_rule_after(&all, PROFILE, &rule, RuleScope::Library(MOVIES), None, after.as_ref(), 2, 100)
            .await
            .unwrap();
        paged.extend(page.items.iter().map(|w| w.id));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(named(paged), oldest);
    // Two lists merged, as a Home row shares them: unrated last still.
    let found = f.catalog.evaluate_rule(&all, PROFILE, &rule, RuleScope::Library(MOVIES), 0, 100).await.unwrap();
    let list = |titles: &[&str]| -> Vec<RowWork> {
        let works = found.items.iter().filter(|w| titles.contains(&w.title.as_str()));
        works.map(|w| RowWork { id: w.id, place: Some(w.place()) }).collect()
    };
    let merged = merge_in_order(&[list(&["Bravo", "Delta", "Echo"]), list(&["Charlie", "Alpha"])], true);
    assert_eq!(named(merged), ["Bravo", "Charlie", "Delta", "Alpha", "Echo"]);
}

#[tokio::test]
async fn top_unwatched_movie_rows_keep_the_rules_membership_and_merge_keys() {
    let (mut f, [inception, heat, up, _]) = movies().await;
    let first = f.movie("Alpha", 2020, &[], 8.0, MOVIES, 2).await;
    let tied = f.movie("Alpha", 2021, &[], 8.0, MOVIES, 1).await;
    let few = f.movie("Too few votes", 2020, &[], 9.0, MOVIES, 1).await;
    let unrated = f.movie("No rating", 2020, &[], 0.0, MOVIES, 1).await;
    f.sql("UPDATE works SET audience_votes = CASE id WHEN ?1 THEN 99 ELSE 100 END WHERE id IN (?1, ?2)", few, up).await;
    f.sql("UPDATE works SET audience_rating = NULL WHERE id = ?1 OR id = ?2", unrated, unrated).await;
    f.sql("INSERT INTO work_states (profile_id, work_id, watched, seq) VALUES (?1, ?2, 1, 1)", PROFILE, heat).await;
    f.sql(
        "INSERT INTO progress (profile_id, work_id, position, updated, seq) VALUES (?1, ?2, 1000, 1, 1)",
        PROFILE,
        inception,
    )
    .await;
    f.sql(
        "INSERT INTO work_tags (work_id, kind, value) SELECT id, 'label', 'Hidden' FROM works WHERE id IN (?1, ?2)",
        first,
        tied,
    )
    .await;
    let new = NewCollection { builtin: Some("top_unwatched".into()), ..manual("Top Unwatched") };
    let mut collection = f.catalog.add_collection(new).await.unwrap();
    let limited = Access::new(Some(vec![MOVIES]), vec![Rule { hidden: vec!["Hidden".into()], ..Rule::default() }]);
    let denied = Access::new(Some(vec![OTHER]), Vec::new());
    for (access, ids) in
        [(Access::everything(), vec![first, tied, up, unrated]), (limited, vec![up, unrated]), (denied, Vec::new())]
    {
        let rule = collection.rule.as_ref().unwrap();
        let found = f.catalog.evaluate_rule(&access, PROFILE, rule, RuleScope::Library(MOVIES), 0, 30).await.unwrap();
        let expected: Vec<_> = found.items.iter().map(|w| RowWork { id: w.id, place: Some(w.place()) }).collect();
        assert_eq!(expected.iter().map(|w| w.id).collect::<Vec<_>>(), ids);
        for limit in [0, 1, 30] {
            let rows = f.catalog.row_works(&access, PROFILE, std::slice::from_ref(&collection), limit).await.unwrap();
            assert_eq!(rows[&collection.id], expected[..expected.len().min(limit as usize)]);
        }
    }
    // A saved sort overrides the rule's order.
    collection.sort = "title".into();
    let rows =
        f.catalog.row_works(&Access::everything(), PROFILE, std::slice::from_ref(&collection), 30).await.unwrap();
    assert_eq!(rows[&collection.id].iter().map(|w| w.id).collect::<Vec<_>>(), [first, tied, unrated, up]);
}
