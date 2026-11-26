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

    assert!(catalog.remove_library(first.library.id).await.unwrap());
    assert!(!catalog.remove_library(first.library.id).await.unwrap());
    assert_eq!(catalog.library(first.library.id).await.unwrap(), None);
    assert_eq!(catalog.libraries().await.unwrap().len(), 1);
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

    let twice = catalog.set_profile_libraries(kid, Some(&[ids[0], ids[0]]), &[]).await;
    assert!(matches!(twice, Err(CatalogError::Invalid { field: "libraries", .. })), "{twice:?}");
    let unknown = catalog.set_profile_libraries(kid, None, &[Uuid::from_u128(77)]).await;
    assert!(matches!(unknown, Err(CatalogError::Invalid { field: "libraries", .. })), "{unknown:?}");
}
