//! Copies' edition keys written again at start, as an edition with its
//! accents apart (as a Mac names it) is one with the same accents composed.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Catalog, edition_key};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const SAM: Uuid = Uuid::from_u128(1);
const ALEX: Uuid = Uuid::from_u128(2);
const MOVIE: Uuid = Uuid::from_u128(20);
const OTHER: Uuid = Uuid::from_u128(30);

/// "Café Cut" with its accent apart, keyed as before: without the accent.
const APART: &str = "Cafe\u{301} Cut";
const APART_KEY: &str = "cafecut";

async fn setup() -> (tempfile::TempDir, db::Db, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for id in [MOVIE, OTHER] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'A title', 'title', 'provider', 0)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    (dir, db, catalog)
}

/// Runs a statement in a transaction of its own.
trait Run {
    async fn run(self, db: &db::Db);
}

impl<'q> Run for sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    async fn run(self, db: &db::Db) {
        let mut tx = db.write().await.unwrap();
        self.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

async fn copy(db: &db::Db, id: u128, work: Uuid, edition: &str, key: &str) {
    sqlx::query(
        "INSERT INTO copies (id, work_id, edition, edition_key, origin, added, seq)
         VALUES (?1, ?2, ?3, ?4, 'scanned', 0, 0)",
    )
    .bind(Uuid::from_u128(id))
    .bind(work)
    .bind(edition)
    .bind(key)
    .run(db)
    .await;
}

async fn place(db: &db::Db, profile: Uuid, work: Uuid, key: &str, position: i64, updated: i64) {
    place_in(db, profile, work, key, None, position, updated).await;
}

/// A place made in copy `copy`, if it's known.
async fn place_in(db: &db::Db, profile: Uuid, work: Uuid, key: &str, copy: Option<u128>, position: i64, updated: i64) {
    sqlx::query(
        "INSERT INTO progress (profile_id, work_id, edition_key, copy_id, position, updated, seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
    )
    .bind(profile)
    .bind(work)
    .bind(key)
    .bind(copy.map(Uuid::from_u128))
    .bind(position)
    .bind(updated)
    .run(db)
    .await;
}

async fn places(db: &db::Db, work: Uuid) -> Vec<(Uuid, String, i64, bool)> {
    sqlx::query_as(
        "SELECT profile_id, edition_key, position, seq > 0 FROM progress WHERE work_id = ?1
         ORDER BY profile_id, edition_key",
    )
    .bind(work)
    .fetch_all(db.read())
    .await
    .unwrap()
}

#[tokio::test]
async fn an_edition_with_its_accents_apart_takes_the_key_of_one_composed() {
    let (_dir, db, catalog) = setup().await;
    let composed = edition_key(Some("Caf\u{e9} Cut"));
    copy(&db, 100, MOVIE, APART, APART_KEY).await;
    copy(&db, 101, MOVIE, "Caf\u{e9} Cut", &composed).await;
    // Sam has a place in each, the composed one later; Alex only in the
    // one apart, and chose it.
    place(&db, SAM, MOVIE, APART_KEY, 1_000, 10).await;
    place(&db, SAM, MOVIE, &composed, 2_000, 20).await;
    place(&db, ALEX, MOVIE, APART_KEY, 3_000, 30).await;
    sqlx::query("INSERT INTO work_states (profile_id, work_id, edition_key, seq) VALUES (?1, ?2, ?3, 0)")
        .bind(ALEX)
        .bind(MOVIE)
        .bind(APART_KEY)
        .run(&db)
        .await;

    assert_eq!(catalog.key_editions().await.unwrap(), 1);
    let keys: Vec<String> = sqlx::query_scalar("SELECT edition_key FROM copies WHERE work_id = ?1 ORDER BY id")
        .bind(MOVIE)
        .fetch_all(db.read())
        .await
        .unwrap();
    assert_eq!(keys, [composed.clone(), composed.clone()], "one edition");
    assert_eq!(
        places(&db, MOVIE).await,
        [(SAM, composed.clone(), 2_000, true), (ALEX, composed.clone(), 3_000, true)],
        "the later place kept, each numbered again"
    );
    let chosen: String = sqlx::query_scalar("SELECT edition_key FROM work_states WHERE profile_id = ?1")
        .bind(ALEX)
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(chosen, composed);

    // Nothing left to write again.
    assert_eq!(catalog.key_editions().await.unwrap(), 0);
}

#[tokio::test]
async fn a_place_another_copy_still_has_the_key_of_stays() {
    let (_dir, db, catalog) = setup().await;
    // "Cafe Cut" without an accent keys as the one apart did.
    copy(&db, 200, OTHER, APART, APART_KEY).await;
    copy(&db, 201, OTHER, "Cafe Cut", APART_KEY).await;
    place(&db, SAM, OTHER, APART_KEY, 1_000, 10).await;
    // Alex's was made in the copy whose key changed: it moves with it.
    place_in(&db, ALEX, OTHER, APART_KEY, Some(200), 2_000, 20).await;

    assert_eq!(catalog.key_editions().await.unwrap(), 1);
    assert_eq!(
        places(&db, OTHER).await,
        [(SAM, APART_KEY.to_owned(), 1_000, false), (ALEX, edition_key(Some(APART)), 2_000, true)],
        "each with its copy"
    );
}

#[tokio::test]
async fn one_key_that_becomes_two_moves_each_place_with_its_copy() {
    let (_dir, db, catalog) = setup().await;
    // An acute and a grave accent apart: one key before, two now.
    let grave = "Cafe\u{300} Cut";
    copy(&db, 300, OTHER, APART, APART_KEY).await;
    copy(&db, 301, OTHER, grave, APART_KEY).await;
    place_in(&db, SAM, OTHER, APART_KEY, Some(301), 1_000, 10).await;
    // Alex's copy has gone: which edition it was isn't known, so it stays.
    place(&db, ALEX, OTHER, APART_KEY, 2_000, 20).await;

    assert_eq!(catalog.key_editions().await.unwrap(), 2);
    assert_eq!(
        places(&db, OTHER).await,
        [(SAM, edition_key(Some(grave)), 1_000, true), (ALEX, APART_KEY.to_owned(), 2_000, false)]
    );
}
