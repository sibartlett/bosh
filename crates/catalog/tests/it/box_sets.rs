//! Box sets (catalog.md#box-sets): TMDB's film series, each seen only
//! through the films a profile may watch.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, BoxSetArt, BoxSetInfo, BoxSetPart, BoxSetPartInfo, Catalog, Cover, ListKind, Rule};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const MOVIES: Uuid = Uuid::from_u128(1000);
const KIDS: Uuid = Uuid::from_u128(1001);
const SET: Uuid = Uuid::from_u128(2000);
const PROFILE: Uuid = Uuid::from_u128(4000);
const NOW: u64 = 1_795_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
}

impl Fixture {
    async fn sql(&self, sql: &'static str, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).bind(work).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// A film in `library`, of `year`, rated for `age`, `tmdb` its id there,
    /// a film of the box set.
    async fn film(&self, n: u128, title: &str, year: i64, age: i64, library: Uuid, tmdb: &str) -> Uuid {
        let id = Uuid::from_u128(n);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, date, min_age, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?4 || '-06-01', ?5, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .bind(catalog::sort_title(title))
        .bind(year)
        .bind(age)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, 0)",
        )
        .bind(library)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO work_ids (work_id, kind, provider, value) VALUES (?1, 'movie', 'tmdb', ?2)")
            .bind(id)
            .bind(tmdb)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', '10', 'The Collection')",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }
}

/// Movies holds the first (2001) and the third (2010, rated 18); Kids
/// holds the fourth (2015). TMDB lists a second (2005) nobody has.
async fn fixture() -> (Fixture, [Uuid; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let f = Fixture { _dir: dir, db, catalog };
    let mut tx = f.db.write().await.unwrap();
    for (id, name, position) in [(MOVIES, "Movies", 1), (KIDS, "Kids Movies", 2)] {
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
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
         VALUES (?1, 'tmdb', '10', 'The Collection', 'collection', 0, 0)",
    )
    .bind(SET)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let first = f.film(1, "First", 2001, 0, MOVIES, "101").await;
    let third = f.film(3, "Third", 2010, 18, MOVIES, "103").await;
    let fourth = f.film(4, "Fourth", 2015, 0, KIDS, "104").await;
    let part = |id: &str, title: &str, date: &str| BoxSetPartInfo {
        id: id.into(),
        title: title.into(),
        date: Some(date.into()),
    };
    let info = BoxSetInfo {
        name: "The Collection".into(),
        summary: Some("All of it.".into()),
        posters: vec![],
        backdrops: vec![],
        // Out of order, as TMDB may list them.
        parts: vec![
            part("104", "Fourth", "2015-06-01"),
            part("101", "First", "2001-06-01"),
            part("102", "Second", "2005-06-01"),
            part("103", "Third", "2010-06-01"),
        ],
    };
    assert!(f.catalog.write_box_set_info(SET, 1, &info).await.unwrap());
    (f, [first, third, fourth])
}

fn adults_only_up_to(age: u8) -> Rule {
    Rule { age: Some(age), unrated: false, hidden: Vec::new(), shown: Vec::new(), only: false }
}

#[tokio::test]
async fn the_whole_server_sees_every_part_in_release_order() {
    let (f, [first, third, fourth]) = fixture().await;
    let view = f.catalog.box_set(&Access::everything(), SET, false).await.unwrap().unwrap();
    assert_eq!(
        view.parts,
        vec![
            BoxSetPart::Here(first),
            BoxSetPart::Missing { id: "102".into(), title: "Second".into(), year: Some(2005) },
            BoxSetPart::Here(third),
            BoxSetPart::Here(fourth),
        ]
    );
    assert_eq!((view.have, view.of), (3, Some(4)));
    assert_eq!(view.years, Some((2001, 2015)));
    // Listed in each library where two of its films are.
    let movies = f.catalog.library_box_sets(&Access::everything(), MOVIES, false).await.unwrap();
    assert_eq!(movies.len(), 1);
    assert!(f.catalog.library_box_sets(&Access::everything(), KIDS, false).await.unwrap().is_empty());
    let items = f.catalog.list_items(&Access::everything(), PROFILE, ListKind::BoxSet, SET).await.unwrap().unwrap();
    assert_eq!(items.works, vec![first, third, fourth]);
}

#[tokio::test]
async fn a_limited_profile_sees_only_its_films_and_no_missing_ones() {
    let (f, [first, _, fourth]) = fixture().await;
    let limited = Access::new(None, vec![adults_only_up_to(12)]);
    let view = f.catalog.box_set(&limited, SET, false).await.unwrap().unwrap();
    assert_eq!(view.parts, vec![BoxSetPart::Here(first), BoxSetPart::Here(fourth)]);
    assert_eq!((view.have, view.of), (2, None), "nothing says how many it doesn't see");
    assert_eq!(view.years, Some((2001, 2015)));
    // In Movies it sees one film only: the set isn't listed there.
    assert!(f.catalog.library_box_sets(&limited, MOVIES, false).await.unwrap().is_empty());
    // A film's strip leaves out what it may not see.
    let strip = f.catalog.work_box_set(&limited, first).await.unwrap().unwrap();
    assert_eq!(strip.parts, vec![BoxSetPart::Here(first), BoxSetPart::Here(fourth)]);
    assert_eq!(f.catalog.box_set_films(&limited, SET).await.unwrap(), vec![first, fourth]);
}

#[tokio::test]
async fn a_set_seen_through_nothing_is_not_there() {
    let (f, [first, third, _]) = fixture().await;
    let kids_and_young = Access::new(Some(vec![MOVIES]), vec![adults_only_up_to(12)]);
    // One film of it: no page listing, no strip, but the set is there.
    let view = f.catalog.box_set(&kids_and_young, SET, false).await.unwrap().unwrap();
    assert_eq!(view.parts, vec![BoxSetPart::Here(first)]);
    assert!(f.catalog.work_box_set(&kids_and_young, first).await.unwrap().is_none(), "one film has no strip");
    assert!(f.catalog.work_box_set(&kids_and_young, third).await.unwrap().is_none(), "a film it can't see");
    let nothing = Access::new(Some(vec![MOVIES]), vec![adults_only_up_to(0)]);
    f.sql("UPDATE works SET min_age = 6 WHERE id = ?1", first).await;
    assert!(f.catalog.box_set(&nothing, SET, false).await.unwrap().is_none());
    assert!(f.catalog.find_box_sets(&nothing, "collection", 10).await.unwrap().is_empty());
    assert!(f.catalog.box_sets_seen(&nothing, false, 1).await.unwrap().is_empty());
    assert!(f.catalog.list_items(&nothing, PROFILE, ListKind::BoxSet, SET).await.unwrap().is_none());
}

#[tokio::test]
async fn a_hidden_set_is_seen_by_administrators_only() {
    let (f, [first, ..]) = fixture().await;
    let all = Access::everything();
    assert!(f.catalog.hide_box_set(SET, true).await.unwrap());
    assert!(f.catalog.box_set(&all, SET, false).await.unwrap().is_none());
    assert!(f.catalog.box_set(&all, SET, true).await.unwrap().unwrap().set.hidden);
    assert!(f.catalog.library_box_sets(&all, MOVIES, false).await.unwrap().is_empty());
    assert_eq!(f.catalog.library_box_sets(&all, MOVIES, true).await.unwrap().len(), 1);
    assert!(f.catalog.work_box_set(&all, first).await.unwrap().is_none(), "no strip, for anyone");
    assert!(f.catalog.find_box_sets(&all, "coll", 10).await.unwrap().is_empty());
    assert!(f.catalog.hide_box_set(SET, false).await.unwrap());
    let found = f.catalog.find_box_sets(&all, "coll", 10).await.unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn a_set_goes_with_its_last_film() {
    let (f, [first, third, fourth]) = fixture().await;
    for film in [first, third, fourth] {
        f.sql("DELETE FROM work_box_sets WHERE work_id = ?1", film).await;
    }
    assert!(f.catalog.box_set_entry(SET).await.unwrap().is_none());
}

#[tokio::test]
async fn a_plex_collection_of_one_series_is_its_box_set() {
    let (f, [first, third, fourth]) = fixture().await;
    assert_eq!(f.catalog.box_set_holding(&[first, third]).await.unwrap(), Some(SET));
    assert_eq!(f.catalog.box_set_holding(&[first, third, fourth]).await.unwrap(), Some(SET));
    assert_eq!(f.catalog.box_set_holding(&[first, first]).await.unwrap(), None, "one film twice");
    assert_eq!(f.catalog.box_set_holding(&[first, Uuid::from_u128(99)]).await.unwrap(), None);
}

#[tokio::test]
async fn a_films_poster_chosen_for_the_set_is_shown_only_to_who_may_see_the_film() {
    let (f, [first, third, _]) = fixture().await;
    for (n, work) in [(1_u8, first), (3, third)] {
        let mut tx = f.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, blob, chosen) VALUES (?1, ?2, 'poster', 'provider', ?3, 1)",
        )
        .bind(Uuid::from_u128(500 + u128::from(n)))
        .bind(work)
        .bind(format!("blob:h{n}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    assert!(f.catalog.set_box_set_art(SET, "poster", BoxSetArt::Film(third)).await.unwrap());
    let all = f.catalog.box_set(&Access::everything(), SET, false).await.unwrap().unwrap();
    assert!(matches!(all.cover, Some(Cover::Work(w, ref p)) if w == third && p.hash == "h3"), "{:?}", all.cover);
    // The film's poster as it is now, when it changes.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE artwork SET blob = 'blob:h9' WHERE work_id = ?1").bind(third).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let all = f.catalog.box_set(&Access::everything(), SET, false).await.unwrap().unwrap();
    assert!(matches!(all.cover, Some(Cover::Work(_, ref p)) if p.hash == "h9"), "{:?}", all.cover);
    let pictures = f.catalog.box_set_pictures(SET, "poster").await.unwrap();
    assert_eq!((pictures.chosen.as_str(), pictures.film), ("film", Some(third)), "{pictures:?}");
    // Rated 18, the third isn't the limited profile's: its cover is composed
    // of the films it may see, never that one.
    let limited = Access::new(None, vec![adults_only_up_to(12)]);
    let seen = f.catalog.box_set(&limited, SET, false).await.unwrap().unwrap();
    assert!(
        matches!(seen.cover, Some(Cover::Composed(ref c)) if c.works == [first] && c.posters == ["h1"]),
        "{:?}",
        seen.cover
    );
    // Back to automatic: composed from its films for everyone, without a
    // poster of its own.
    assert!(f.catalog.set_box_set_art(SET, "poster", BoxSetArt::Automatic).await.unwrap());
    let all = f.catalog.box_set(&Access::everything(), SET, false).await.unwrap().unwrap();
    assert!(matches!(all.cover, Some(Cover::Composed(ref c)) if c.works == [first, third]), "{:?}", all.cover);
    // A film's poster isn't a backdrop, nor None a poster.
    assert!(!f.catalog.set_box_set_art(SET, "backdrop", BoxSetArt::Film(first)).await.unwrap());
    assert!(!f.catalog.set_box_set_art(SET, "poster", BoxSetArt::None).await.unwrap());
}

#[tokio::test]
async fn a_sets_cover_is_chosen_then_tmdbs_then_automatic_and_its_backdrop_likewise() {
    let (f, [first, third, _]) = fixture().await;
    let insert = |sql: &'static str, id: u128, owner: Uuid, kind: &'static str, blob: &'static str| {
        let db = f.db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query(sql)
                .bind(Uuid::from_u128(id))
                .bind(owner)
                .bind(kind)
                .bind(blob)
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    };
    let work = "INSERT INTO artwork (id, work_id, kind, source, blob, chosen) VALUES (?1, ?2, ?3, 'provider', ?4, 1)";
    let set = "INSERT INTO artwork (id, box_set_id, kind, source, blob, chosen) VALUES (?1, ?2, ?3, 'provider', ?4, 1)";
    insert(work, 601, first, "poster", "blob:p1").await;
    insert(work, 602, third, "backdrop", "blob:b3").await;
    let all = Access::everything();
    // Nothing of its own: composed, and its first film's backdrop with one.
    let view = f.catalog.box_set(&all, SET, false).await.unwrap().unwrap();
    assert!(matches!(view.cover, Some(Cover::Composed(ref c)) if c.posters == ["p1"]), "{:?}", view.cover);
    assert!(matches!(view.backdrop, Some(Cover::Work(w, _)) if w == third), "{:?}", view.backdrop);
    // TMDB's, once fetched, before them.
    insert(set, 603, SET, "poster", "blob:tp").await;
    insert(set, 604, SET, "backdrop", "blob:tb").await;
    let view = f.catalog.box_set(&all, SET, false).await.unwrap().unwrap();
    assert!(matches!(view.cover, Some(Cover::Own(ref p)) if p.hash == "tp"), "{:?}", view.cover);
    assert!(matches!(view.backdrop, Some(Cover::Own(ref p)) if p.hash == "tb"), "{:?}", view.backdrop);
    // Automatic over TMDB's, and None.
    assert!(f.catalog.set_box_set_art(SET, "poster", BoxSetArt::Automatic).await.unwrap());
    assert!(f.catalog.set_box_set_art(SET, "backdrop", BoxSetArt::None).await.unwrap());
    let view = f.catalog.box_set(&all, SET, false).await.unwrap().unwrap();
    assert!(matches!(view.cover, Some(Cover::Composed(_))), "{:?}", view.cover);
    assert_eq!(view.backdrop, None);
    assert_eq!(f.catalog.box_set_pictures(SET, "backdrop").await.unwrap().chosen, "none");
    // One uploaded before all of them.
    let own = BoxSetArt::Own { hash: "up".to_owned(), width: Some(10), height: Some(15) };
    assert!(f.catalog.set_box_set_art(SET, "poster", own).await.unwrap());
    let view = f.catalog.box_set(&all, SET, false).await.unwrap().unwrap();
    assert!(matches!(view.cover, Some(Cover::Own(ref p)) if p.hash == "up"), "{:?}", view.cover);
    assert!(f.catalog.uploaded_pictures().await.unwrap().contains(&"up".to_owned()));
    // TMDB's again.
    assert!(f.catalog.set_box_set_art(SET, "poster", BoxSetArt::Tmdb).await.unwrap());
    let view = f.catalog.box_set(&all, SET, false).await.unwrap().unwrap();
    assert!(matches!(view.cover, Some(Cover::Own(ref p)) if p.hash == "tp"), "{:?}", view.cover);
}

#[tokio::test]
async fn a_set_marked_again_while_it_was_read_is_read_again() {
    let (f, _) = fixture().await;
    // Written for its first mark: nothing waits.
    assert!(f.catalog.box_sets_to_fetch("tmdb", None, 10).await.unwrap().is_empty());
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET stale = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let waiting = f.catalog.box_sets_to_fetch("tmdb", None, 10).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].library, MOVIES);
    // A film's metadata marks it again before what was read is written.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET stale = stale + 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    f.catalog.box_set_not_found(SET, waiting[0].stale).await.unwrap();
    let again = f.catalog.box_sets_to_fetch("tmdb", None, 10).await.unwrap();
    assert_eq!(again.len(), 1, "still waiting");
    f.catalog.box_set_not_found(SET, again[0].stale).await.unwrap();
    assert!(f.catalog.box_sets_to_fetch("tmdb", None, 10).await.unwrap().is_empty());
    // Past it by id, nothing more.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET stale = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(f.catalog.box_sets_to_fetch("tmdb", Some(SET), 10).await.unwrap().is_empty());
    assert!(f.catalog.box_sets_to_fetch("other", None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_box_sets_failed_poster_makes_way_for_the_next_one() {
    let (f, _) = fixture().await;
    let info = BoxSetInfo { posters: vec!["first".into(), "second".into()], ..Default::default() };
    f.catalog.write_box_set_info(SET, 1, &info).await.unwrap();
    let first = f.catalog.artwork_to_fetch(&[], 10).await.unwrap().remove(0);
    assert_eq!(first.url, "first");
    f.catalog.fetch_later(&first, "gone", true).await.unwrap();
    let second = f.catalog.artwork_to_fetch(&[], 10).await.unwrap().remove(0);
    assert_eq!(second.url, "second");
    let to_come = f.catalog.box_set_pictures(SET, "poster").await.unwrap().tmdb.unwrap();
    assert_eq!((to_come.url.as_deref(), to_come.hash), (Some("second"), None));
    f.catalog.artwork_fetched(&second, &"b".repeat(64), Some(10), Some(20), None).await.unwrap();
    // The one fetched is offered, as it's the one shown, though its rank
    // is behind another still to come.
    let mut tx = f.db.write().await.unwrap();
    sqlx::query("UPDATE artwork SET rank = -1 WHERE url = 'first'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let shown = f.catalog.box_set_pictures(SET, "poster").await.unwrap().tmdb.unwrap();
    assert_eq!(shown.hash, Some("b".repeat(64)));
    f.catalog.write_box_set_info(SET, 1, &info).await.unwrap();
    assert!(f.catalog.artwork_to_fetch(&[], 10).await.unwrap().is_empty());
}
