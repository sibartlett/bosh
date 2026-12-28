//! The catalog's schema (crates/db/migrations), applied to a new database:
//! it holds together, its keys and cascades do what the comments say, and
//! search's indexes follow the names.

#![allow(clippy::unwrap_used)]

use db::{Db, Schema};
use sqlx::{Sqlite, Transaction};

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

async fn exec(tx: &mut Transaction<'static, Sqlite>, sql: &'static str, ids: &[u8]) {
    let mut query = sqlx::query(sql);
    for n in ids {
        query = query.bind(id(*n));
    }
    query.execute(&mut **tx).await.unwrap();
}

async fn migrated() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    (dir, db)
}

#[tokio::test]
async fn a_new_database_is_migrated_to_the_current_schema() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
    assert_eq!(db.schema().await.unwrap(), Schema::New);
    db.migrate().await.unwrap();
    assert_eq!(db.schema().await.unwrap(), Schema::Current);
}

#[tokio::test]
async fn a_show_with_an_episode_on_two_files_holds_together() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    exec(
        &mut tx,
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
                   VALUES (?, 'TV', 'shows', 0, 'en', 'US', 0, 1)",
        &[1],
    )
    .await;
    exec(
        &mut tx,
        "INSERT INTO locations (id, library_id, connection_id, root, position)
                   VALUES (?, ?, ?, 'TV', 0)",
        &[2, 1, 3],
    )
    .await;
    // A show, its season and an episode; the show is its own root.
    exec(
        &mut tx,
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                   VALUES (?1, 'show', ?1, 'en', 'The Office', 'Office', 'provider', 1)",
        &[10],
    )
    .await;
    exec(
        &mut tx,
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
                   VALUES (?, 'season', ?, ?, 'en', 'Season 1', 'Season 1', 1, 'provider', 1)",
        &[11, 10, 10],
    )
    .await;
    exec(
        &mut tx,
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
                   VALUES (?, 'episode', ?, ?, 'en', 'Pilot', 'Pilot', 1, 'provider', 1)",
        &[12, 11, 10],
    )
    .await;
    exec(&mut tx, "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tvdb', 'show', '73244', ?)", &[10])
        .await;
    exec(&mut tx, "INSERT INTO episode_numbers (work_id, \"order\", season, number) VALUES (?, 'aired', 1, 1)", &[12])
        .await;
    // One copy on two files.
    for (file, path) in [(20, "TV/The Office/S01E01 part1.mkv"), (21, "TV/The Office/S01E01 part2.mkv")] {
        sqlx::query("INSERT INTO files (id, location_id, path, size, change_seq, added) VALUES (?, ?, ?, 1, 1, 0)")
            .bind(id(file))
            .bind(id(2))
            .bind(path)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    exec(&mut tx, "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?, ?, 'scanned', 0, 1)", &[30, 12])
        .await;
    exec(&mut tx, "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 0, ?2), (?1, 1, ?3)", &[30, 20, 21])
        .await;
    exec(
        &mut tx,
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable)
                   VALUES (?, ?, ?, ?, 'episode', 1, 1)",
        &[1, 12, 11, 10],
    )
    .await;
    // A profile's progress: the profile is another part's, so not a key.
    exec(
        &mut tx,
        "INSERT INTO progress (profile_id, work_id, position, updated, seq) VALUES (?, ?, 60000, 0, 1)",
        &[90, 12],
    )
    .await;
    tx.commit().await.unwrap();

    let broken: Vec<(String,)> =
        sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check").fetch_all(db.read()).await.unwrap();
    assert!(broken.is_empty(), "{broken:?}");

    // The same provider id can't name a second work of its kind, but the
    // same number of another kind (a TVDB episode id) is another id.
    let mut tx = db.write().await.unwrap();
    let again =
        sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tvdb', 'show', '73244', ?)")
            .bind(id(11))
            .execute(&mut *tx)
            .await;
    assert!(again.is_err());
    drop(tx);
    let mut tx = db.write().await.unwrap();
    exec(
        &mut tx,
        "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tvdb', 'episode', '73244', ?)",
        &[12],
    )
    .await;
    tx.commit().await.unwrap();

    // A parent goes only after its children.
    let mut tx = db.write().await.unwrap();
    assert!(sqlx::query("DELETE FROM works WHERE id = ?").bind(id(11)).execute(&mut *tx).await.is_err());
    drop(tx);

    // A work with copies can't go; its files going takes the parts with them.
    let mut tx = db.write().await.unwrap();
    assert!(sqlx::query("DELETE FROM works WHERE id = ?").bind(id(12)).execute(&mut *tx).await.is_err());
    drop(tx);
    let mut tx = db.write().await.unwrap();
    exec(&mut tx, "DELETE FROM locations WHERE id = ?", &[2]).await;
    tx.commit().await.unwrap();
    // Progress outlives the copy it was in.
    let mut tx = db.write().await.unwrap();
    exec(&mut tx, "UPDATE progress SET copy_id = ?", &[30]).await;
    exec(&mut tx, "DELETE FROM copies WHERE id = ?", &[30]).await;
    tx.commit().await.unwrap();
    let copy: Option<Vec<u8>> = sqlx::query_scalar("SELECT copy_id FROM progress").fetch_one(db.read()).await.unwrap();
    assert_eq!(copy, None);
    let (files, parts): (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM files), (SELECT count(*) FROM copy_parts)")
            .fetch_one(db.read())
            .await
            .unwrap();
    assert_eq!((files, parts), (0, 0));
    db.close().await;
}

#[tokio::test]
async fn search_follows_the_names() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    for (rowid, name) in [(1, "Amélie"), (2, "千と千尋の神隠し"), (3, "Blade Runner")] {
        sqlx::query("INSERT INTO search_names (rowid, kind, id, name) VALUES (?, 'work', ?, ?)")
            .bind(rowid)
            .bind(id(rowid as u8))
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE search_names SET name = 'Blade Runner 2049' WHERE rowid = 3").execute(&mut *tx).await.unwrap();
    // A REPLACE takes the old name out of the indexes too.
    sqlx::query("INSERT OR REPLACE INTO search_names (rowid, kind, id, name) VALUES (2, 'work', ?, '東京物語')")
        .bind(id(2))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM search_names WHERE rowid = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let read = db.read().clone();
    let words = |q: &'static str| {
        let read = read.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT rowid FROM search_words WHERE search_words MATCH ? ORDER BY rowid")
                .bind(q)
                .fetch_all(&read)
                .await
                .unwrap()
        }
    };
    assert_eq!(words("blade 2049").await, [3], "the new name");
    assert_eq!(words("runn*").await, [3], "word starts");
    assert!(words("amelie").await.is_empty(), "removed");
    let chars = |q: &'static str| {
        let read = read.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT rowid FROM search_chars WHERE search_chars MATCH ?")
                .bind(q)
                .fetch_all(&read)
                .await
                .unwrap()
        }
    };
    assert_eq!(chars("東京物").await, [2], "the replacing name");
    assert!(chars("千尋の").await.is_empty(), "the replaced name is gone");
    for index in ["search_words", "search_chars"] {
        let check = format!("INSERT INTO {index} ({index}) VALUES ('integrity-check')");
        let mut tx = db.write().await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(check)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    db.close().await;
}

#[tokio::test]
async fn accents_are_found_without_them() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO search_names (kind, id, name) VALUES ('work', ?, 'Amélie')")
        .bind(id(1))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let found: i64 = sqlx::query_scalar("SELECT count(*) FROM search_words WHERE search_words MATCH 'amelie'")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(found, 1);
    db.close().await;
}

async fn tiers(tx: &mut Transaction<'static, Sqlite>) -> Vec<i64> {
    sqlx::query_scalar("SELECT fetch_tier FROM artwork ORDER BY id").fetch_all(&mut **tx).await.unwrap()
}

#[tokio::test]
async fn pictures_keep_the_tier_they_are_fetched_in() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    // A home video and a group, both at the top.
    for (sql, ids) in [
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'video', ?1, 'en', 't', 't', 'provider', 1)",
            &[1][..],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'video_group', ?1, 'en', 't', 't', 'provider', 1)",
            &[2],
        ),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'poster', 'provider', 'u')", &[10, 1]),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'backdrop', 'provider', 'u')", &[11, 1]),
    ] {
        exec(&mut tx, sql, ids).await;
    }
    assert_eq!(tiers(&mut tx).await, [0, 1], "a top-level work's poster, then its other pictures");
    exec(&mut tx, "UPDATE works SET parent_id = ?2, root_id = ?2 WHERE id = ?1", &[1, 2]).await;
    assert_eq!(tiers(&mut tx).await, [4, 4], "moved into a group, the rest");
    exec(&mut tx, "UPDATE works SET kind = 'video_group' WHERE id = ?", &[1]).await;
    assert_eq!(tiers(&mut tx).await, [2, 3], "a group within a group: a holder's poster, then its other pictures");
    exec(&mut tx, "UPDATE works SET kind = 'video' WHERE id = ?", &[1]).await;
    assert_eq!(tiers(&mut tx).await, [4, 4], "back to a video in the group");
    exec(&mut tx, "UPDATE artwork SET kind = 'poster' WHERE id = ?", &[11]).await;
    exec(&mut tx, "UPDATE works SET parent_id = NULL, root_id = id WHERE id = ?", &[1]).await;
    assert_eq!(tiers(&mut tx).await, [0, 0], "back at the top, a poster each");
}

/// How many rows the connection has written in all, triggers' included.
async fn written(tx: &mut Transaction<'static, Sqlite>) -> i64 {
    sqlx::query_scalar("SELECT total_changes()").fetch_one(&mut **tx).await.unwrap()
}

#[tokio::test]
async fn a_picture_recorded_with_its_tier_is_written_once() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    for n in [1, 2, 3] {
        exec(
            &mut tx,
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 't', 't', 'provider', 1)",
            &[n],
        )
        .await;
    }
    // Movies' first posters, so other triggers write for each alike; the
    // first of all writes more, once.
    exec(
        &mut tx,
        "INSERT INTO artwork (id, work_id, kind, source, url, fetch_tier) VALUES (?, ?, 'poster', 'provider', 'u', 0)",
        &[9, 3],
    )
    .await;
    let before = written(&mut tx).await;
    exec(
        &mut tx,
        "INSERT INTO artwork (id, work_id, kind, source, url, fetch_tier) VALUES (?, ?, 'poster', 'provider', 'u', 0)",
        &[10, 1],
    )
    .await;
    let given = written(&mut tx).await - before;
    let before = written(&mut tx).await;
    exec(
        &mut tx,
        "INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'poster', 'provider', 'u')",
        &[11, 2],
    )
    .await;
    assert_eq!(written(&mut tx).await - before, given + 1, "without its tier, the trigger writes it after");
    assert_eq!(tiers(&mut tx).await, [0, 0, 0]);
}

#[tokio::test]
async fn a_box_sets_pictures_are_with_the_top_level_works() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    for (sql, ids) in [
        (
            "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (?, 'tmdb', '10', 'The Collection', 'collection', 0, 0)",
            &[1][..],
        ),
        ("INSERT INTO artwork (id, box_set_id, kind, source, url) VALUES (?, ?, 'poster', 'provider', 'u')", &[10, 1]),
        (
            "INSERT INTO artwork (id, box_set_id, kind, source, url) VALUES (?, ?, 'backdrop', 'provider', 'u')",
            &[11, 1],
        ),
    ] {
        exec(&mut tx, sql, ids).await;
    }
    assert_eq!(tiers(&mut tx).await, [0, 1], "its poster with theirs, its backdrop next");
    let both = sqlx::query(
        "INSERT INTO artwork (id, work_id, box_set_id, kind, source) VALUES (?1, ?2, ?2, 'poster', 'owner')",
    )
    .bind(id(12))
    .bind(id(1))
    .execute(&mut *tx)
    .await;
    assert!(both.is_err(), "one owner each");
    exec(&mut tx, "DELETE FROM box_sets WHERE id = ?", &[1]).await;
    assert!(tiers(&mut tx).await.is_empty(), "they go with it");
}

#[tokio::test]
async fn item_data_preserves_existing_history_and_yields_to_native_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("before.db")).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for step in [
        include_str!("../../migrations/20270700000000_baseline.sql"),
        include_str!("../../migrations/20270701000000_catalog_files_by_folder.sql"),
        include_str!("../../migrations/20270702000000_catalog_works_by_name.sql"),
    ] {
        sqlx::raw_sql(step).execute(&mut *tx).await.unwrap();
    }
    exec(
        &mut tx,
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
        VALUES (?1, 'movie', ?1, 'en', 'Film', 'Film', 'provider', 1)",
        &[1],
    )
    .await;
    exec(
        &mut tx,
        "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
        VALUES (?1, ?2, 1, 3, 400, 1)",
        &[2, 1],
    )
    .await;
    sqlx::raw_sql(include_str!("../../migrations/20270703000000_catalog_item_data.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    let state: (i64, i64, i64, Option<i64>) =
        sqlx::query_as("SELECT watched, times_watched, last_watched, item_play_count FROM work_states")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(state, (1, 3, 400, None));
    exec(&mut tx, "UPDATE work_states SET item_play_count = 3, item_position_ticks = 42, item_rating = 8.1", &[]).await;
    exec(&mut tx, "UPDATE work_states SET listed = 5", &[]).await;
    let count: i64 = sqlx::query_scalar("SELECT item_play_count FROM work_states").fetch_one(&mut *tx).await.unwrap();
    assert_eq!(count, 3);
    exec(
        &mut tx,
        "INSERT INTO progress (profile_id, work_id, position, updated, seq)
        VALUES (?1, ?2, 8000, 500, 2)",
        &[2, 1],
    )
    .await;
    let state: (Option<i64>, Option<i64>, f64) =
        sqlx::query_as("SELECT item_play_count, item_position_ticks, item_rating FROM work_states")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(state, (None, None, 8.1));
}
