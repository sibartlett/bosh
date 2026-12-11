//! Watched dates ahead of the clock, from before it was put back, are put
//! back as now at start, with the places they held.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::Catalog;
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const SAM: Uuid = Uuid::from_u128(1);
const AHEAD: Uuid = Uuid::from_u128(20);
const BEHIND: Uuid = Uuid::from_u128(30);
/// A mark further ahead than a day: the clock is more likely wrong.
const FAR: Uuid = Uuid::from_u128(40);
const NOW: i64 = 1_795_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;

async fn setup() -> (tempfile::TempDir, db::Db, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for (work, last_watched) in [(AHEAD, NOW + 5 * HOUR), (BEHIND, NOW - HOUR), (FAR, NOW + 48 * HOUR)] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'A title', 'title', 'provider', 0)",
        )
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, 1, 1, ?3, 0)",
        )
        .bind(SAM)
        .bind(work)
        .bind(last_watched)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // Held by the mark ahead (before it), and a play after it.
    for (key, updated) in [("", NOW + 2 * HOUR), ("cut", NOW + 6 * HOUR)] {
        sqlx::query(
            "INSERT INTO progress (profile_id, work_id, edition_key, position, updated, seq)
             VALUES (?1, ?2, ?3, 60000, ?4, 0)",
        )
        .bind(SAM)
        .bind(AHEAD)
        .bind(key)
        .bind(updated)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    (dir, db, catalog)
}

#[tokio::test]
async fn a_watched_date_ahead_of_the_clock_is_put_back_with_the_places_it_held() {
    let (_dir, db, catalog) = setup().await;
    assert_eq!(catalog.date_no_mark_ahead().await.unwrap(), 1);

    let marks: Vec<(Uuid, i64, i64)> =
        sqlx::query_as("SELECT work_id, last_watched, seq FROM work_states WHERE profile_id = ?1 ORDER BY work_id")
            .bind(SAM)
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(marks[0].0, AHEAD);
    assert_eq!(marks[0].1, NOW - 1, "put back to just before now");
    assert!(marks[0].2 > 0, "numbered, so it's synced again");
    assert_eq!((marks[1].0, marks[1].1, marks[1].2), (BEHIND, NOW - HOUR, 0), "one behind the clock stays");
    assert_eq!((marks[2].0, marks[2].1, marks[2].2), (FAR, NOW + 48 * HOUR, 0), "one far ahead stays");

    let places: Vec<(String, i64)> =
        sqlx::query_as("SELECT edition_key, updated FROM progress WHERE work_id = ?1 ORDER BY edition_key")
            .bind(AHEAD)
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(
        places,
        [("".to_owned(), NOW - 1), ("cut".to_owned(), NOW)],
        "the held place stays held, and the one played after the mark stays after it"
    );

    // Nothing ahead any more: nothing to do on the next start.
    assert_eq!(catalog.date_no_mark_ahead().await.unwrap(), 0);
}

/// One who missed changes to a profile's data reads them again by its
/// change number: the works changed since, the latest first.
#[tokio::test]
async fn the_works_a_profile_changed_since_a_number_are_found_again() {
    let (_dir, _db, catalog) = setup().await;
    let from = catalog.profile_change_number(SAM).await.unwrap();
    assert!(catalog.people_changed_since(SAM, from, &[], 10).await.unwrap().is_empty());

    catalog.mark_watched(SAM, BEHIND, catalog::Mark::Unwatched).await.unwrap();
    catalog.mark_watched(SAM, FAR, catalog::Mark::Unwatched).await.unwrap();
    let now = catalog.profile_change_number(SAM).await.unwrap();
    assert!(now > from);
    assert_eq!(catalog.people_changed_since(SAM, from, &[], 10).await.unwrap(), [FAR, BEHIND], "the latest first");
    assert_eq!(catalog.people_changed_since(SAM, from, &[], 1).await.unwrap(), [FAR]);
    assert!(catalog.people_changed_since(SAM, now, &[], 10).await.unwrap().is_empty());
    assert!(
        catalog.people_changed_since(Uuid::from_u128(2), 0, &[], 10).await.unwrap().is_empty(),
        "another profile's"
    );
    // One told of FAR's change as it came reads only BEHIND again; told of
    // another work by FAR's number, both.
    assert_eq!(catalog.people_changed_since(SAM, from, &[(FAR, now)], 10).await.unwrap(), [BEHIND]);
    assert_eq!(catalog.people_changed_since(SAM, from, &[(BEHIND, now)], 10).await.unwrap(), [FAR, BEHIND]);
}
