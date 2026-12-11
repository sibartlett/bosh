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
    let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
    assert_eq!(db.schema().await.unwrap(), Schema::New);
    db.migrate().await.unwrap();
    assert_eq!(db.schema().await.unwrap(), Schema::Current);
    (dir, db)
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

#[tokio::test]
async fn titles_from_names_scanned_as_local_become_generated() {
    let (_dir, db) = migrated().await;
    let mut tx = db.write().await.unwrap();
    for (n, origin, sources) in [
        (1, "unidentified", r#"{"title":"local","year":"local"}"#),
        (2, "unidentified", r#"{"title":"local"}"#),
        (3, "provider", r#"{"title":"local","year":"local"}"#),
        (4, "unidentified", r#"{"title":"owner","year":"local"}"#),
    ] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, field_sources, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', ?2, ?3, 1)",
        )
        .bind(id(n))
        .bind(origin)
        .bind(sources)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    // As an older server's database meets it.
    let mut tx = db.write().await.unwrap();
    sqlx::raw_sql(include_str!("../../migrations/20261203000000_catalog_name_sources.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let sources: Vec<String> =
        sqlx::query_scalar("SELECT field_sources FROM works ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(
        sources,
        [
            r#"{"title":"generated","year":"generated"}"#,
            r#"{"title":"generated"}"#,
            r#"{"title":"local","year":"local"}"#,
            r#"{"title":"owner","year":"generated"}"#,
        ]
    );
}

#[tokio::test]
async fn libraries_with_the_servers_language_or_country_go_on_following_it() {
    // As an older server's database meets the step that records whether a
    // library follows the server's.
    const STEP: i64 = 20_261_227_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    sqlx::query("UPDATE catalog_defaults SET language = 'fr', country = 'GB'").execute(&pool).await.unwrap();
    for (n, language, country) in [(1, "fr", "GB"), (2, "en", "GB"), (3, "fr", "US"), (4, "de", "IE")] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Movies', 'movies', ?2, ?3, ?4, 0, 1)",
        )
        .bind(id(n))
        .bind(i64::from(n))
        .bind(language)
        .bind(country)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.schema().await.unwrap(), Schema::Older);
    db.migrate().await.unwrap();
    let follows: Vec<(bool, bool)> =
        sqlx::query_as("SELECT language_follows, country_follows FROM libraries ORDER BY position")
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(follows, [(true, true), (false, true), (true, false), (false, false)]);
    db.close().await;
}

#[tokio::test]
async fn locations_walked_before_have_had_their_first_scan() {
    // As an older server's database meets the step that records when a
    // location was last read to the end.
    const STEP: i64 = 20_261_229_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', 0, 1)",
    )
    .bind(id(1))
    .execute(&pool)
    .await
    .unwrap();
    // One walked with files found, one never walked, and one walked but
    // never found (offline at each try).
    for (n, walked) in [(2, Some(1_795_000_000_000_i64)), (3, None), (4, Some(1_795_000_000_000))] {
        sqlx::query(
            "INSERT INTO locations (id, library_id, connection_id, root, position, walked_at)
             VALUES (?1, ?2, ?3, '/movies' || ?4, ?4, ?5)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(9))
        .bind(i64::from(n))
        .bind(walked)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO files (id, location_id, path, size, change_seq, added) VALUES (?1, ?2, 'Heat.mkv', 1, 1, 0)",
    )
    .bind(id(5))
    .bind(id(2))
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let scanned: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT scanned_at FROM locations ORDER BY position").fetch_all(db.read()).await.unwrap();
    assert_eq!(scanned, [Some(1_795_000_000_000), None, None]);
    db.close().await;
}

#[tokio::test]
async fn works_waiting_before_close_calls_are_decided_again() {
    // As an older server's database meets the step that takes matches as
    // close calls: what waited under the old rules is tried at once.
    const STEP: i64 = 20_270_104_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Wish', 'wish', 'unidentified', 1)",
    )
    .bind(id(1))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO match_attempts (work_id, tried, provider) VALUES (?1, 1795000000000, 'tmdb')")
        .bind(id(1))
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let tried: Vec<i64> = sqlx::query_scalar("SELECT tried FROM match_attempts").fetch_all(db.read()).await.unwrap();
    assert_eq!(tried, [0], "tried again at the matcher's next run");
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
async fn the_step_that_keeps_tiers_gives_pictures_already_there_theirs() {
    // As an older server's database meets the step that keeps each
    // picture's fetch tier.
    const STEP: i64 = 20_270_138_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    for (sql, ids) in [
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'show', ?1, 'en', 't', 't', 'provider', 1)",
            &[1][..],
        ),
        (
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'season', ?2, ?2, 'en', 't', 't', 'provider', 1)",
            &[2, 1],
        ),
        (
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'episode', ?2, ?3, 'en', 't', 't', 'provider', 1)",
            &[3, 2, 1],
        ),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'poster', 'provider', 'u')", &[10, 1]),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'backdrop', 'provider', 'u')", &[11, 1]),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'poster', 'provider', 'u')", &[12, 2]),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'backdrop', 'provider', 'u')", &[13, 2]),
        ("INSERT INTO artwork (id, work_id, kind, source, url) VALUES (?, ?, 'thumb', 'provider', 'u')", &[14, 3]),
    ] {
        let mut query = sqlx::query(sql);
        for n in ids {
            query = query.bind(id(*n));
        }
        query.execute(&pool).await.unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let tiers: Vec<i64> =
        sqlx::query_scalar("SELECT fetch_tier FROM artwork ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(tiers, [0, 1, 2, 3, 4], "the show's poster, its backdrop, the season's two, the episode's still");
    db.close().await;
}

#[tokio::test]
async fn box_sets_leave_collections_and_keep_nothing_of_them() {
    // As an older server's database meets the step that makes box sets
    // their own: the collections made for them go, the rest keep their
    // rows in order, and the setting goes.
    const STEP: i64 = 20_270_139_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    for (sql, ids) in [
        (
            r#"INSERT INTO libraries (id, name, kind, position, language, country, settings, created, seq)
               VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', '{"collections":{"tmdb":true}}', 0, 0)"#,
            &[1][..],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'First', 'first', 'provider', 1)",
            &[2],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Second', 'second', 'provider', 1)",
            &[3],
        ),
        (
            "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?, 'tmdb', '10', 'The Collection')",
            &[2],
        ),
        (
            "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?, 'tmdb', '10', 'The Collection')",
            &[3],
        ),
        (
            "INSERT INTO collections (id, library_id, title, sort_title, kind, home_position, created, seq)
             VALUES (?, ?, 'The Collection', 'collection', 'provider', 1, 0, 0)",
            &[4, 1],
        ),
        (
            "INSERT INTO collections (id, library_id, title, sort_title, kind, home_position, created, seq)
             VALUES (?, ?, 'Mine', 'mine', 'manual', 2, 0, 0)",
            &[5, 1],
        ),
        (
            "INSERT INTO collection_works (collection_id, work_id, position, source) VALUES (?, ?, 0, 'provider')",
            &[4, 2],
        ),
        (
            "INSERT INTO artwork (id, work_id, kind, source, url, chosen) VALUES (?, ?, 'poster', 'provider', 'u', 1)",
            &[6, 2],
        ),
    ] {
        let mut query = sqlx::query(sql);
        for n in ids {
            query = query.bind(id(*n));
        }
        query.execute(&pool).await.unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let sets: Vec<(String, String, String)> =
        sqlx::query_as("SELECT provider, provider_id, name FROM box_sets").fetch_all(db.read()).await.unwrap();
    assert_eq!(sets, [("tmdb".into(), "10".into(), "The Collection".into())], "one, as given");
    let found: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM search_names WHERE kind = 'box_set'")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(found, 1);
    let rows: Vec<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT id, home_position FROM collections").fetch_all(db.read()).await.unwrap();
    assert_eq!(rows, [(id(5), 1)], "the rest move up");
    let settings: String = sqlx::query_scalar("SELECT settings FROM libraries").fetch_one(db.read()).await.unwrap();
    assert!(!settings.contains("collections"), "{settings}");
    let kept: Vec<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT work_id, fetch_tier FROM artwork").fetch_all(db.read()).await.unwrap();
    assert_eq!(kept, [(id(2), 0)], "a work's pictures stay as they were");
    db.close().await;
}

#[tokio::test]
async fn collections_leave_their_categories_and_count_as_changed_when_made() {
    // As an older server's database meets the step that drops collection
    // categories: the collections stay, out of them, each last changed
    // when it was made.
    const STEP: i64 = 20_270_140_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    for (sql, ids) in [
        (
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', 0, 0)",
            &[1][..],
        ),
        (
            "INSERT INTO collection_categories (id, library_id, builtin, position) VALUES (?, ?, 'highlights', 0)",
            &[2, 1],
        ),
        ("INSERT INTO collection_categories (id, library_id, title, position) VALUES (?, ?, 'Moods', 1)", &[3, 1]),
        (
            "INSERT INTO collections (id, library_id, category_id, title, sort_title, kind, created, seq)
             VALUES (?, ?, ?, 'Late Night', 'late night', 'manual', 1700, 0)",
            &[4, 1, 3],
        ),
        (
            "INSERT INTO collections (id, library_id, title, sort_title, kind, created, seq)
             VALUES (?, ?, 'Mine', 'mine', 'manual', 1800, 0)",
            &[5, 1],
        ),
    ] {
        let mut query = sqlx::query(sql);
        for n in ids {
            query = query.bind(id(*n));
        }
        query.execute(&pool).await.unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let kept: Vec<(Vec<u8>, i64, i64)> =
        sqlx::query_as("SELECT id, created, updated FROM collections ORDER BY created")
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(kept, [(id(4), 1700, 1700), (id(5), 1800, 1800)]);
    let gone: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'collection_categories' OR sql LIKE '%category_id%'",
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    assert_eq!(gone, 0, "nothing of the categories is left");
    db.close().await;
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
async fn sort_titles_hold_turkish_dotted_and_dotless_i_as_an_i() {
    // As an older server's database meets the step that folds sort titles
    // as catalog::alike does: İ lowered had become an i and a dot above.
    const STEP: i64 = 20_270_470_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let mut before =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(before.migrations.iter().any(|m| m.version == STEP));
    before.migrations = before.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    before.run(&pool).await.unwrap();
    for (n, title, sort) in [
        (1, "İstanbul", "i\u{307}stanbul"),
        (2, "Işık", "işık"),
        // Owners' sort titles, lowered by SQLite (ASCII only) and by Rust.
        (3, "Anything", "İzmir"),
        (4, "Other", "i\u{307}zmit"),
        // Already as alike makes it: left as it was.
        (5, "Işık", "işik"),
        (6, "Heat", "heat"),
    ] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'tr', ?2, ?3, 'provider', 1)",
        )
        .bind(id(n))
        .bind(title)
        .bind(sort)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 1, 'tr', 'TR', 0, 1)",
    )
    .bind(id(1))
    .execute(&pool)
    .await
    .unwrap();
    for (n, title, sort) in [(7, "İzmir Films", "i\u{307}zmir films"), (8, "Heat", "heat")] {
        sqlx::query(
            "INSERT INTO collections (id, library_id, title, sort_title, kind, created, seq)
             VALUES (?1, ?2, ?3, ?4, 'manual', 0, 1)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(title)
        .bind(sort)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE catalog_seq SET value = 5").execute(&pool).await.unwrap();
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let sorts: Vec<String> =
        sqlx::query_scalar("SELECT sort_title FROM works ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(sorts, ["istanbul", "işik", "izmir", "izmit", "işik", "heat"]);
    let changed: Vec<i64> = sqlx::query_scalar("SELECT seq FROM works ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(changed, [6, 6, 6, 6, 1, 1]);
    let collections: Vec<(String, i64)> =
        sqlx::query_as("SELECT sort_title, seq FROM collections ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(collections, [("izmir films".to_owned(), 6), ("heat".to_owned(), 1)]);
    db.close().await;
}
