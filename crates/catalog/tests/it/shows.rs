//! Shows: Continue Watching finds a show in progress behind many
//! caught-up shows played more recently, and an episode's place is given
//! only where its show is seen.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{Access, Catalog, Rule};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

const SAM: Uuid = Uuid::from_u128(1);
const LIBRARY: Uuid = Uuid::from_u128(2);
const NOW: i64 = 1_795_000_000_000;

/// A show of one season, two episodes, each with a copy in the library:
/// its episodes' ids.
async fn show(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, n: u128) -> (Uuid, Uuid) {
    let (show, season) = (Uuid::from_u128(1000 * n), Uuid::from_u128(1000 * n + 1));
    let episodes = (Uuid::from_u128(1000 * n + 2), Uuid::from_u128(1000 * n + 3));
    let works = [
        (show, "show", None, None),
        (season, "season", Some(show), Some(1)),
        (episodes.0, "episode", Some(season), Some(1)),
        (episodes.1, "episode", Some(season), Some(2)),
    ];
    for (id, kind, parent, index) in works {
        sqlx::query(
            r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", origin, seq)
               VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', ?5, 'provider', 0)"#,
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(show)
        .bind(index)
        .execute(&mut **tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)",
        )
        .bind(LIBRARY)
        .bind(id)
        .bind(parent)
        .bind(show)
        .bind(kind)
        .execute(&mut **tx)
        .await
        .unwrap();
        if kind == "episode" {
            sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)")
                .bind(id)
                .execute(&mut **tx)
                .await
                .unwrap();
        }
    }
    episodes
}

async fn seen(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, episode: Uuid, at: i64) {
    sqlx::query(
        "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
         VALUES (?1, ?2, 1, 1, ?3, 0)",
    )
    .bind(SAM)
    .bind(episode)
    .bind(at)
    .execute(&mut **tx)
    .await
    .unwrap();
}

async fn setup() -> (tempfile::TempDir, db::Db, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'TV', 'shows', 0, 'en', 'US', 0, 0)",
    )
    .bind(LIBRARY)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (dir, db, catalog)
}

#[tokio::test]
async fn a_show_in_progress_has_its_card_behind_many_caught_up_shows() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    // One show begun long ago: its second episode is next.
    let begun = show(&mut tx, 1).await;
    seen(&mut tx, begun.0, NOW - 1_000_000).await;
    // Then twenty shows watched to the end, each more recently: more than
    // the pages a card is looked for in.
    for n in 0..20 {
        let (first, second) = show(&mut tx, 10 + n).await;
        let at = NOW - 500_000 + i64::try_from(n).unwrap() * 1000;
        seen(&mut tx, first, at).await;
        seen(&mut tx, second, at + 1).await;
    }
    tx.commit().await.unwrap();

    let all = Access::new(None, Vec::new());
    let cards = catalog.continue_watching(&all, &all, SAM, 1).await.unwrap();
    assert_eq!(cards.iter().map(|c| (c.work, c.next)).collect::<Vec<_>>(), [(begun.1, true)]);
}

#[tokio::test]
async fn an_episodes_place_is_left_out_where_its_shows_age_hides_it() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (first, _) = show(&mut tx, 1).await;
    // The show is for adults; its episode, rated apart, isn't.
    sqlx::query("UPDATE works SET min_age = 18 WHERE id = ?1")
        .bind(Uuid::from_u128(1000))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE works SET min_age = 0 WHERE id = ?1").bind(first).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let everything = Access::new(None, Vec::new());
    assert_eq!(catalog.episode_places(&everything, &[first]).await.unwrap()[&first].show, Uuid::from_u128(1000));
    let twelve = Access::new(None, vec![Rule { age: Some(12), ..Rule::default() }]);
    assert!(catalog.episode_places(&twelve, &[first]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_show_with_only_specials_here_is_watched_by_them() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (first, second) = show(&mut tx, 1).await;
    // Its one season is its specials.
    sqlx::query(r#"UPDATE works SET "index" = 0 WHERE id = ?1"#)
        .bind(Uuid::from_u128(1001))
        .execute(&mut *tx)
        .await
        .unwrap();
    seen(&mut tx, first, NOW - 2000).await;
    seen(&mut tx, second, NOW - 1000).await;
    tx.commit().await.unwrap();

    let access = Access::new(None, Vec::new());
    let shown = |status| {
        let filter = catalog::WorksFilter { watch: Some((SAM, status)), ..Default::default() };
        let catalog = catalog.clone();
        let access = access.clone();
        async move {
            let page = catalog.library_works_filtered(&access, LIBRARY, None, 10, &filter).await.unwrap();
            page.items.into_iter().map(|w| w.id).collect::<Vec<_>>()
        }
    };
    assert_eq!(shown(catalog::WatchStatus::Watched).await, [Uuid::from_u128(1000)]);
    assert!(shown(catalog::WatchStatus::NotStarted).await.is_empty());
}

#[tokio::test]
async fn a_double_file_is_watched_once_its_file_is() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (first, second) = show(&mut tx, 1).await;
    // The second is in the first's file; only the first is marked.
    sqlx::query("UPDATE copies SET part_of = ?1 WHERE id = ?2")
        .bind(first)
        .bind(second)
        .execute(&mut *tx)
        .await
        .unwrap();
    seen(&mut tx, first, NOW - 1000).await;
    tx.commit().await.unwrap();

    let filter = catalog::WorksFilter { watch: Some((SAM, catalog::WatchStatus::Watched)), ..Default::default() };
    let access = Access::new(None, Vec::new());
    let page = catalog.library_works_filtered(&access, LIBRARY, None, 10, &filter).await.unwrap();
    assert_eq!(page.items.iter().map(|w| w.id).collect::<Vec<_>>(), [Uuid::from_u128(1000)]);
}

/// What Plex knows of a title merged into another since it was found goes to
/// that one, after what Plex knows of that one itself; and what the person
/// has there by then stays: it isn't watched more times, or earlier, nor
/// rated otherwise, nor resumed from an older place.
#[tokio::test]
async fn what_plex_knows_of_a_merged_title_never_goes_over_what_is_here() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (kept, merged) = show(&mut tx, 1).await;
    // As a merge leaves them: the copy is the other's.
    sqlx::query("UPDATE copies SET work_id = ?1 WHERE work_id = ?2")
        .bind(kept)
        .bind(merged)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(merged).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let plexs = |work, days_ago: i64, views, position, rating| catalog::Brought {
        work,
        copy: Some(work),
        views,
        last_viewed: Some(NOW - days_ago * 86_400_000),
        position,
        rating: Some(rating),
    };
    let bring = async |brought: &[catalog::Brought]| {
        let mut tx = db.write().await.unwrap();
        let (counts, changes) = catalog.bring(&mut tx, SAM, brought).await.unwrap();
        tx.commit().await.unwrap();
        catalog.tell_brought(changes);
        counts
    };
    let now = async || {
        let state: (bool, i64, Option<i64>, Option<i64>) = sqlx::query_as(
            "SELECT watched, times_watched, last_watched, rating FROM work_states WHERE profile_id = ?1 AND work_id = ?2",
        )
        .bind(SAM)
        .bind(kept)
        .fetch_one(db.read())
        .await
        .unwrap();
        (state, catalog.progress(SAM, kept, "").await.unwrap().map(|p| p.position))
    };
    let counts = bring(&[plexs(merged, 30, 0, Some(90_000), 6), plexs(kept, 20, 0, None, 8)]).await;
    assert_eq!((counts.resume_points, counts.ratings), (1, 2));
    assert_eq!(now().await, ((false, 0, None, Some(8)), Some(90_000)), "its own rating, first");
    // An older place further on, and one newer but not as far.
    bring(&[plexs(merged, 40, 0, Some(120_000), 9)]).await;
    bring(&[plexs(merged, 10, 0, Some(80_000), 9)]).await;
    assert_eq!(now().await, ((false, 0, None, Some(8)), Some(90_000)));
    // Watched on Plex and not here, then watched here.
    bring(&[plexs(merged, 35, 3, None, 9)]).await;
    let watched = ((true, 3, Some(NOW - 35 * 86_400_000), Some(8)), Some(90_000));
    assert_eq!(now().await, watched);
    let counts = bring(&[plexs(merged, 5, 5, None, 2)]).await;
    assert_eq!((counts.watched, counts.ratings), (1, 1), "found here already, so counted");
    assert_eq!(now().await, watched);
}

#[tokio::test]
async fn imported_progress_recovers_duration_only_from_the_saved_copy() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (episode, other) = show(&mut tx, 1).await;
    tx.commit().await.unwrap();
    let imported = |work| catalog::Brought {
        work,
        copy: Some(work),
        views: 0,
        last_viewed: None,
        position: Some(90_000),
        rating: None,
    };
    let mut tx = db.write().await.unwrap();
    let (_, changes) = catalog.bring(&mut tx, SAM, &[imported(episode), imported(other)]).await.unwrap();
    tx.commit().await.unwrap();
    catalog.tell_brought(changes);
    let saved = catalog.progress(SAM, episode, "").await.unwrap().unwrap();
    assert_eq!((saved.position, saved.duration), (90_000, None));

    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = 600000 WHERE id = ?1").bind(episode).execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO copies (id, work_id, origin, duration, added, seq) VALUES (?1, ?2, 'scanned', 800000, 1, 0)",
    )
    .bind(Uuid::from_u128(9000))
    .bind(other)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let access = Access::new(None, Vec::new());
    let cards = catalog.people_data(SAM, &[episode, other]).await.unwrap();
    assert_eq!(cards[&episode].resume.unwrap().duration, Some(600_000));
    assert_eq!(cards[&other].resume.unwrap().duration, None);
    let episodes = catalog.show_episodes(&access, SAM, Uuid::from_u128(1000)).await.unwrap();
    let batch = catalog.shows_episodes_for(Uuid::from_u128(1000), &[(SAM, &access)]).await.unwrap();
    for rows in [&episodes, &batch[0].1] {
        let resume = rows.iter().find(|e| e.id == episode).unwrap().resume.unwrap();
        assert_eq!((resume.position, resume.duration), (90_000, Some(600_000)));
    }
    assert_eq!(catalog.progress(SAM, episode, "").await.unwrap().unwrap().duration, Some(600_000));

    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE copies SET edition_key = 'extended' WHERE id = ?1")
        .bind(episode)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM copies WHERE id = ?1").bind(other).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(catalog.progress(SAM, episode, "").await.unwrap().unwrap().duration, None);
    let removed = catalog.progress(SAM, other, "").await.unwrap().unwrap();
    assert_eq!((removed.position, removed.copy, removed.duration), (90_000, None, None));
}

#[tokio::test]
async fn shows_to_fill_uses_only_the_newest_copy_in_the_library_asked_for() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    let (episode, _) = show(&mut tx, 1).await;
    let other = Uuid::from_u128(3);
    for sql in [
        "UPDATE works SET refreshed = 100 WHERE kind = 'show'",
        "UPDATE works SET origin = 'unidentified' WHERE id = ?1",
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?3, 'Other', 'shows', 1, 'en', 'US', 0, 0)",
        "INSERT INTO locations (id, library_id, connection_id, root, position)
         VALUES (?2, ?2, ?2, '/tv', 0), (?3, ?3, ?3, '/other', 0)",
        "INSERT INTO files (id, location_id, path, size, change_seq, added)
         VALUES (?1, ?2, 'a.mkv', 1, 0, 0), (?3, ?3, 'b.mkv', 1, 0, 200)",
        "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?3, ?1, 'scanned', 200, 0)",
        "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 1, ?1), (?3, 1, ?3)",
        // Moving in set the episode's date earlier than the refresh.
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, added)
         SELECT ?3, id, parent_id, root_id, kind, 1, 50 FROM works WHERE id = ?1",
    ] {
        sqlx::query(sql).bind(episode).bind(LIBRARY).bind(other).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert!(catalog.shows_to_fill(LIBRARY, None, 10).await.unwrap().is_empty());
    let shows = catalog.shows_to_fill(other, None, 10).await.unwrap();
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0].id, Uuid::from_u128(1000));
}

#[tokio::test]
async fn shows_to_fill_pages_unlocked_shows_with_unidentified_episodes_in_id_order() {
    let (_dir, db, catalog) = setup().await;
    let mut tx = db.write().await.unwrap();
    for n in [5, 4, 3, 2, 1] {
        show(&mut tx, n).await;
    }
    let [first, locked, missing, season_only, last] = [1, 2, 3, 4, 5].map(|n| Uuid::from_u128(1000 * n));
    // Two unidentified episodes qualify the same show once. An unidentified
    // season alone, or episodes without copies, don't qualify it.
    for (sql, id) in [
        (
            "UPDATE works SET origin = 'unidentified' WHERE kind = 'season' OR (kind = 'episode' AND root_id != ?1)",
            season_only,
        ),
        ("UPDATE works SET refresh_locked = 1 WHERE id = ?1", locked),
        ("UPDATE library_works SET copies = 0 WHERE root_id = ?1", missing),
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    let page = async |after, limit| {
        catalog.shows_to_fill(LIBRARY, after, limit).await.unwrap().into_iter().map(|s| s.id).collect::<Vec<_>>()
    };
    assert_eq!(page(None, 10).await, [first, last]);
    assert_eq!(page(None, 1).await, [first]);
    assert_eq!(page(Some(first), 1).await, [last]);
    assert!(page(Some(last), 1).await.is_empty());
}
