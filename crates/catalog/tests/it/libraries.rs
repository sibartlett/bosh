//! Listing the libraries.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Catalog, CatalogError, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

fn context() -> Context {
    Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(7)))
}

#[tokio::test]
async fn libraries_come_in_the_shared_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let catalog = Catalog::new(context(), db.clone());
    assert!(catalog.libraries().await.unwrap().is_empty(), "a new server has none");

    let mut tx = db.write().await.unwrap();
    for (n, (name, kind, position)) in [("Shows", "shows", 2), ("Movies", "movies", 1)].into_iter().enumerate() {
        let id = Uuid::from_u128(n as u128 + 1);
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(kind)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let names: Vec<String> = catalog.libraries().await.unwrap().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["Movies", "Shows"]);
}

async fn catalog() -> (tempfile::TempDir, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    (dir, Catalog::new(context(), db))
}

const LOCAL: Uuid = Uuid::from_u128(99);

fn movies(roots: &[&str]) -> NewLibrary {
    NewLibrary {
        name: " Movies ".into(),
        kind: "movies".into(),
        language: "en".into(),
        country: "GB".into(),
        locations: roots.iter().map(|root| NewLocation { connection: LOCAL, root: (*root).into() }).collect(),
    }
}

#[tokio::test]
async fn a_library_is_added_with_its_locations_last_in_order() {
    let (_dir, catalog) = catalog().await;
    let first = catalog.add_library(movies(&["/media/movies", "/media/more"])).await.unwrap();
    assert_eq!(first.library.name, "Movies", "the name is trimmed");
    assert_eq!(first.locations.iter().map(|l| l.root.as_str()).collect::<Vec<_>>(), ["/media/movies", "/media/more"]);
    let mut shows = movies(&["/media/shows"]);
    shows.name = "Shows".into();
    shows.kind = "shows".into();
    shows.language = "pt-BR".into();
    let second = catalog.add_library(shows).await.unwrap();

    let names: Vec<_> = catalog.libraries().await.unwrap().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["Movies", "Shows"]);
    assert_eq!(catalog.library(first.library.id).await.unwrap(), Some(first.clone()));
    let read = catalog.library(second.library.id).await.unwrap().unwrap();
    assert_eq!((read.language.as_str(), read.country.as_str()), ("pt-BR", "GB"));
    assert!(read.locations[0].reachable);
    assert_eq!(catalog.library(Uuid::from_u128(5)).await.unwrap(), None);

    assert!(catalog.remove_library(first.library.id, &|_, _| catalog::Named::default()).await.unwrap());
    assert!(!catalog.remove_library(first.library.id, &|_, _| catalog::Named::default()).await.unwrap());
    assert_eq!(catalog.library(first.library.id).await.unwrap(), None);
    assert_eq!(catalog.libraries().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_library_has_its_built_in_collections_from_its_making() {
    let (_dir, catalog) = catalog().await;
    let movies = catalog.add_library(movies(&["/media/movies"])).await.unwrap().library.id;
    let mut music = self::movies(&["/media/music"]);
    (music.name, music.kind) = ("Music".into(), "music".into());
    let music = catalog.add_library(music).await.unwrap().library.id;
    let made = catalog.library_collections(movies).await.unwrap();
    let mut built: Vec<_> = made.iter().filter_map(|c| c.builtin.as_deref()).collect();
    built.sort_unstable();
    assert_eq!(built, ["recently_added", "recently_released", "top_rated", "top_unwatched"]);
    let home = catalog.row_collections(catalog::RowPlace::Home).await.unwrap();
    let on_home: Vec<_> = home.iter().map(|c| (c.library, c.builtin.as_deref())).collect();
    assert_eq!(
        on_home,
        [(movies, Some("recently_added")), (movies, Some("top_unwatched"))],
        "Recently Added, then Top Unwatched, are on Home"
    );
    assert!(catalog.library_collections(music).await.unwrap().is_empty(), "none for music yet");
}

#[tokio::test]
async fn built_ins_go_on_home_only_while_it_has_room() {
    let (_dir, catalog) = catalog().await;
    let on_home = || async { catalog.row_collections(catalog::RowPlace::Home).await.unwrap().len() };
    // Each movie library puts two on Home: Recently Added and Top Unwatched.
    for n in 0..catalog::ROWS_AT_MOST / 2 {
        let mut library = movies(&[&format!("/media/movies{n}")]);
        library.name = format!("Movies {n}");
        catalog.add_library(library).await.unwrap();
    }
    assert_eq!(on_home().await, catalog::ROWS_AT_MOST);
    let mut more = movies(&["/media/more"]);
    more.name = "More".into();
    let more = catalog.add_library(more).await.unwrap().library.id;
    assert_eq!(on_home().await, catalog::ROWS_AT_MOST, "Home is full");
    assert_eq!(catalog.library_collections(more).await.unwrap().len(), 4, "made, off Home");
}

#[tokio::test]
async fn what_cant_make_a_library_is_refused() {
    let (_dir, catalog) = catalog().await;
    type Change = Box<dyn Fn(&mut NewLibrary)>;
    let cases: Vec<(&str, Change)> = vec![
        ("name", Box::new(|l| l.name = "  ".into())),
        ("name", Box::new(|l| l.name = "x".repeat(101))),
        ("kind", Box::new(|l| l.kind = "games".into())),
        ("language", Box::new(|l| l.language = "English".into())),
        ("country", Box::new(|l| l.country = "gb".into())),
        ("locations", Box::new(|l| l.locations.clear())),
        ("locations", Box::new(|l| l.locations[0].root = String::new())),
        ("locations", Box::new(|l| l.locations.push(l.locations[0].clone()))),
    ];
    for (field, change) in cases {
        let mut library = movies(&["/media/movies"]);
        change(&mut library);
        match catalog.add_library(library).await {
            Err(CatalogError::Invalid { field: refused, .. }) => assert_eq!(refused, field),
            other => panic!("{field}: {other:?}"),
        }
    }
    assert!(catalog.libraries().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_profile_orders_and_hides_libraries_for_itself() {
    let (_dir, catalog) = catalog().await;
    let mut ids = Vec::new();
    for (name, root) in [("Movies", "/media/movies"), ("Shows", "/media/shows"), ("Kids", "/media/kids")] {
        let mut library = movies(&[root]);
        library.name = name.into();
        ids.push(catalog.add_library(library).await.unwrap().library.id);
    }
    let (sam, kid) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let names = |listed: Vec<catalog::ProfileLibrary>| {
        listed
            .into_iter()
            .map(|l| format!("{}{}", l.library.name, if l.hidden { " (hidden)" } else { "" }))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(catalog.profile_libraries(kid).await.unwrap()), ["Movies", "Shows", "Kids"]);

    catalog.set_profile_libraries(kid, Some(&[ids[2]]), &[ids[1]]).await.unwrap();
    assert_eq!(names(catalog.profile_libraries(kid).await.unwrap()), ["Kids", "Movies", "Shows (hidden)"]);
    assert_eq!(names(catalog.profile_libraries(sam).await.unwrap()), ["Movies", "Shows", "Kids"], "only its own");
    // Back to the shared order, keeping what it hides.
    catalog.set_profile_libraries(kid, None, &[ids[1]]).await.unwrap();
    assert_eq!(names(catalog.profile_libraries(kid).await.unwrap()), ["Movies", "Shows (hidden)", "Kids"]);

    // Some put in another order, among the places they have: the rest, and
    // what's hidden, stay as they are.
    let all = catalog::Access::everything();
    catalog.reorder_profile_libraries(kid, &all, &[ids[0], ids[2]]).await.unwrap();
    assert!(catalog.profile_libraries(kid).await.unwrap().iter().all(|l| !l.placed), "in that order already");
    let some = catalog::Access::new(Some(vec![ids[0], ids[1]]), Vec::new());
    catalog.reorder_profile_libraries(kid, &some, &[ids[2], ids[0]]).await.unwrap();
    assert!(catalog.profile_libraries(kid).await.unwrap().iter().all(|l| !l.placed), "one it isn't given isn't moved");
    catalog.reorder_profile_libraries(kid, &all, &[ids[2], Uuid::from_u128(77), ids[2], ids[0]]).await.unwrap();
    assert_eq!(names(catalog.profile_libraries(kid).await.unwrap()), ["Kids", "Shows (hidden)", "Movies"]);
    assert_eq!(names(catalog.profile_libraries(sam).await.unwrap()), ["Movies", "Shows", "Kids"], "only its own");

    let twice = catalog.set_profile_libraries(kid, Some(&[ids[0], ids[0]]), &[]).await;
    assert!(matches!(twice, Err(CatalogError::Invalid { field: "libraries", .. })), "{twice:?}");
    let unknown = catalog.set_profile_libraries(kid, None, &[Uuid::from_u128(77)]).await;
    assert!(matches!(unknown, Err(CatalogError::Invalid { field: "libraries", .. })), "{unknown:?}");
}

#[tokio::test]
async fn each_librarys_works_are_counted_as_the_profile_sees_them() {
    use catalog::{Access, Rule};
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let catalog = Catalog::new(context(), db.clone());
    let (movies, kids, empty) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let mut tx = db.write().await.unwrap();
    for (position, id) in [movies, kids, empty].into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'A library', 'movies', ?2, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(position as i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // Movies: two films, one for adults, and a film's extra, which isn't
    // counted; Kids: one film, also in Movies.
    let (heat, toy_story, extra) = (Uuid::from_u128(10), Uuid::from_u128(11), Uuid::from_u128(12));
    for (id, kind, parent, root, min_age) in [
        (heat, "movie", None, heat, Some(18)),
        (toy_story, "movie", None, toy_story, Some(0)),
        (extra, "extra", Some(heat), heat, None),
    ] {
        sqlx::query(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, min_age, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', 'provider', ?5, 0)",
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(root)
        .bind(min_age)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for (library, work, parent, root, kind) in [
        (movies, heat, None, heat, "movie"),
        (movies, toy_story, None, toy_story, "movie"),
        (movies, extra, Some(heat), heat, "extra"),
        (kids, toy_story, None, toy_story, "movie"),
    ] {
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind) VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(library)
        .bind(work)
        .bind(parent)
        .bind(root)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    // Where works are held: each library once, sorted by id; a work that's
    // gone (or never was) is in no page, so counts for nothing.
    let held = catalog.libraries_holding(&[heat, toy_story, extra]).await.unwrap();
    let mut both = vec![movies, kids];
    both.sort();
    assert_eq!((&held.libraries, held.elsewhere), (&both, false));
    let gone = catalog.libraries_holding(&[Uuid::from_u128(99)]).await.unwrap();
    assert_eq!((gone.libraries, gone.elsewhere), (Vec::new(), false), "a work that isn't there");

    // Which libraries share a library's titles, it among them.
    let mut sharing = catalog.libraries_sharing(kids).await;
    sharing.sort();
    assert_eq!(sharing, held.libraries);
    assert_eq!(catalog.libraries_sharing(empty).await, [empty]);

    let all = [movies, kids, empty];
    let counts = catalog.library_work_counts(&Access::everything(), &all).await.unwrap();
    assert_eq!((counts[&movies], counts[&kids], counts[&empty]), (2, 1, 0));
    let age = Rule { age: Some(12), ..Rule::default() };
    let counts = catalog.library_work_counts(&Access::new(None, vec![age.clone()]), &all).await.unwrap();
    assert_eq!((counts[&movies], counts[&kids]), (1, 1), "the adults' film left out");
    let counts = catalog.library_work_counts(&Access::new(Some(vec![kids]), vec![age.clone()]), &all).await.unwrap();
    assert_eq!((counts[&movies], counts[&kids]), (0, 1), "a library it doesn't see");

    // Which works each access sees, all at once, as one at a time.
    let works = [heat, toy_story, extra, Uuid::from_u128(99)];
    for access in [
        Access::everything(),
        Access::new(None, vec![age.clone()]),
        Access::new(Some(vec![kids]), vec![]),
        Access::new(Some(vec![kids]), vec![age.clone()]),
    ] {
        let seen = catalog.sees_all(&access, &works).await.unwrap();
        for work in works {
            assert_eq!(seen.contains(&work), catalog.sees(&access, work).await.unwrap(), "{work} by {access:?}");
        }
    }
    let seen = catalog.sees_all(&Access::new(None, vec![age]), &works).await.unwrap();
    assert!(!seen.contains(&heat) && seen.contains(&toy_story));

    // A work in no library: pages showing it refresh too.
    let mut tx = db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(extra).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let alone = catalog.libraries_holding(&[extra]).await.unwrap();
    assert_eq!((alone.libraries, alone.elsewhere), (Vec::new(), true), "a work in no library");
}

/// A work is in each library that holds it, as a row of its own: the
/// newest in two libraries each take one candidate between them, not two.
#[tokio::test]
async fn home_looks_past_new_arrivals_in_several_libraries_it_cant_feature() {
    use catalog::Access;
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let catalog = Catalog::new(context(), db.clone());
    let (tv, tv_4k) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let mut tx = db.write().await.unwrap();
    for (n, (id, name, kind)) in
        [(tv, "TV", "shows"), (tv_4k, "TV 4K", "shows"), (Uuid::from_u128(3), "Films", "movies")]
            .into_iter()
            .enumerate()
    {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(kind)
        .bind(i64::try_from(n).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    let work = "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, date, seq)
                VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', 'provider', ?5, 0)";
    let row = "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
               VALUES (?1, ?2, ?3, ?4, ?5, 1, 1, ?6)";
    // Three shows came last, in both TV libraries, each with only an
    // episode yet to air: none can be featured.
    for n in 0..3_u128 {
        let (show, episode) = (Uuid::from_u128(100 + n), Uuid::from_u128(200 + n));
        let added = 100 + i64::try_from(n).unwrap();
        for (id, kind, parent) in [(show, "show", None), (episode, "episode", Some(show))] {
            sqlx::query(work)
                .bind(id)
                .bind(kind)
                .bind(parent)
                .bind(show)
                .bind("2999-01-01")
                .execute(&mut *tx)
                .await
                .unwrap();
            for library in [tv, tv_4k] {
                sqlx::query(row)
                    .bind(library)
                    .bind(id)
                    .bind(parent)
                    .bind(show)
                    .bind(kind)
                    .bind(added)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
            }
        }
    }
    // A film came before them.
    let film = Uuid::from_u128(10);
    sqlx::query(work)
        .bind(film)
        .bind("movie")
        .bind(None::<Uuid>)
        .bind(film)
        .bind("2001-01-01")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(row)
        .bind(Uuid::from_u128(3))
        .bind(film)
        .bind(None::<Uuid>)
        .bind(film)
        .bind("movie")
        .bind(1_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // One asked for: four candidates, the three shows and the film.
    let featured = catalog.home_arrivals(&Access::everything(), 1).await.unwrap();
    assert_eq!(featured.iter().map(|a| a.work).collect::<Vec<_>>(), [film]);
    // So for a profile that sees only those libraries.
    let seeing = Access::new(Some(vec![tv, tv_4k, Uuid::from_u128(3)]), Vec::new());
    let featured = catalog.home_arrivals(&seeing, 1).await.unwrap();
    assert_eq!(featured.iter().map(|a| a.work).collect::<Vec<_>>(), [film]);
}

#[tokio::test]
async fn home_features_what_the_profile_may_play_past_newer_arrivals_it_may_not() {
    use catalog::{Access, Rule};
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let catalog = Catalog::new(context(), db.clone());
    let library = Uuid::from_u128(1);
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 0, 'en', 'US', 0, 0)",
    )
    .bind(library)
    .execute(&mut *tx)
    .await
    .unwrap();
    // The family film came first; thirty films for adults, then one that
    // can't play, came after it.
    let family = Uuid::from_u128(10);
    let offline = Uuid::from_u128(11);
    let mut films = vec![(family, Some(0), 1, 1)];
    films.extend((0..30).map(|n| (Uuid::from_u128(100 + n), Some(18), 10 + n as i64, 1)));
    films.push((offline, Some(0), 1000, 0));
    for (id, min_age, added, reachable) in &films {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, min_age, seq)
             VALUES (?1, 'movie', ?1, 'en', 'A title', 'title', 'provider', ?2, 0)",
        )
        .bind(id)
        .bind(min_age)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, ?3, ?4)",
        )
        .bind(library)
        .bind(id)
        .bind(reachable)
        .bind(added)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let everyone = catalog.home_arrivals(&Access::everything(), 6).await.unwrap();
    let newest: Vec<_> = (24..30).rev().map(|n| Uuid::from_u128(100 + n)).collect();
    assert_eq!(everyone.iter().map(|a| a.work).collect::<Vec<_>>(), newest, "the newest that play");
    let kids = Access::new(None, vec![Rule { age: Some(12), ..Rule::default() }]);
    let featured = catalog.home_arrivals(&kids, 6).await.unwrap();
    assert_eq!(featured.iter().map(|a| a.work).collect::<Vec<_>>(), [family]);
    assert_eq!(featured[0].library, library);
}

/// A library's changes count what isn't listed: a collection of it made,
/// changed or deleted, but not moved among Home's rows or its library's.
#[tokio::test]
async fn a_librarys_collections_count_among_its_changes() {
    let (_dir, catalog) = catalog().await;
    let library = catalog.add_library(movies(&["/media/movies"])).await.unwrap().library.id;
    let mut more = movies(&["/media/more"]);
    more.name = "More".into();
    let other = catalog.add_library(more).await.unwrap().library.id;
    let everything = catalog::Access::everything();
    let changes = |since| {
        let (catalog, everything) = (catalog.clone(), everything.clone());
        async move { catalog.library_changes(&everything, library, since, 10).await.unwrap() }
    };
    let before = catalog.change_number().await.unwrap();
    assert!(changes(before).await.is_empty());

    let made = catalog
        .add_collection(catalog::NewCollection {
            library,
            title: "Heists".into(),
            summary: None,
            rule: None,
            works: Vec::new(),
            builtin: None,
            kept_by: None,
        })
        .await
        .unwrap();
    assert!(changes(before).await.unlisted, "made");
    let made_at = catalog.change_number().await.unwrap();
    assert!(changes(made_at).await.is_empty());
    let change = catalog::CollectionChange { title: Some("Capers".into()), ..catalog::CollectionChange::default() };
    catalog.change_collection(made.id, change).await.unwrap();
    assert!(changes(made_at).await.unlisted, "changed");
    let made_at = catalog.change_number().await.unwrap();

    // Where its row is isn't a change apps list.
    for place in [catalog::RowPlace::Home, catalog::RowPlace::Library(library)] {
        let home = place == catalog::RowPlace::Home;
        let pin = catalog::CollectionChange {
            on_home: home.then_some(true),
            on_library_home: (!home).then_some(true),
            ..catalog::CollectionChange::default()
        };
        catalog.change_collection(made.id, pin).await.unwrap();
        assert_eq!(catalog.row_collections(place).await.unwrap().last().map(|c| c.id), Some(made.id));
        assert!(catalog.set_rows(place, &[made.id]).await.unwrap());
        assert!(catalog.set_rows(place, &[]).await.unwrap());
    }
    // Nor is a save with nothing new (the web client's pin, as its editor
    // saves it).
    let same = catalog::CollectionChange { title: Some("Capers".into()), ..catalog::CollectionChange::default() };
    catalog.change_collection(made.id, same).await.unwrap();
    assert!(changes(made_at).await.is_empty(), "rows");

    assert!(catalog.remove_collection(made.id).await.unwrap());
    assert!(changes(made_at).await.unlisted, "deleted");
    let deleted_at = catalog.change_number().await.unwrap();
    assert!(changes(deleted_at).await.is_empty());

    // Another library's collections are its own.
    catalog
        .add_collection(catalog::NewCollection {
            library: other,
            title: "Heists".into(),
            summary: None,
            rule: None,
            works: Vec::new(),
            builtin: None,
            kept_by: None,
        })
        .await
        .unwrap();
    assert!(changes(deleted_at).await.is_empty());
}
