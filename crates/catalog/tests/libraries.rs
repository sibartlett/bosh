//! Listing the libraries.

#![allow(clippy::unwrap_used)]

use catalog::Catalog;
use uuid::Uuid;

#[tokio::test]
async fn libraries_come_in_the_shared_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let catalog = Catalog::new(db.clone());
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
