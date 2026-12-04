//! Live TV's schema (crates/db/migrations) as an older server's database
//! meets its steps: duplicate rules folded into one, recordings
//! following works the catalog removed, and recordings taking their
//! categories from the guide.

#![allow(clippy::unwrap_used)]

use db::Db;

/// A rule as folded: its id, priority, padding before, keep and count.
type FoldedRule = (Vec<u8>, i64, i64, String, Option<i64>);

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

/// A database migrated to just before `step`, at `path`.
async fn before(path: &std::path::Path, step: i64) -> sqlx::SqlitePool {
    let mut migrator =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(migrator.migrations.iter().any(|m| m.version == step));
    migrator.migrations = migrator.migrations.iter().filter(|m| m.version < step).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    migrator.run(&pool).await.unwrap();
    pool
}

async fn sql(pool: &sqlx::SqlitePool, sql: &'static str, ids: &[u8]) {
    let mut query = sqlx::query(sql);
    for n in ids {
        query = query.bind(id(*n));
    }
    query.execute(pool).await.unwrap();
}

/// A rule of profile 1: its id, kind, title, series id, program key, only
/// channel, priority, padding before and when it was made.
#[allow(clippy::too_many_arguments, reason = "one rule's columns")]
async fn rule(
    pool: &sqlx::SqlitePool,
    n: u8,
    kind: &str,
    title: &str,
    series: Option<&str>,
    key: Option<&str>,
    only: Option<u8>,
    priority: i64,
    before: i64,
    created: i64,
) {
    sqlx::query(
        "INSERT INTO live_rules (id, profile_id, library_id, kind, title, series_id, title_key, program_key,
             only_channel, priority, padding_before, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, ?9, ?10, ?11)",
    )
    .bind(id(n))
    .bind(id(1))
    .bind(id(2))
    .bind(kind)
    .bind(title)
    .bind(series)
    .bind(key)
    .bind(only.map(id))
    .bind(priority)
    .bind(before)
    .bind(created)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn duplicate_rules_fold_into_the_oldest_and_recordings_follow_removed_works() {
    const STEP: i64 = 20_270_134_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path, STEP).await;
    sql(&pool, "INSERT INTO accounts (id, name, created) VALUES (?1, 'a', 0)", &[1]).await;
    sql(&pool, "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?1, 'p', 1, 1, 0)", &[1])
        .await;
    // Quiz twice by title (case aside), a third time only on a channel;
    // a movie twice by its key, once as a program.
    rule(&pool, 10, "series", "Quiz", None, None, None, 0, 0, 1).await;
    rule(&pool, 11, "series", "QUIZ", None, None, None, 2, 60_000, 2).await;
    rule(&pool, 12, "series", "Quiz", None, None, Some(9), 0, 0, 3).await;
    rule(&pool, 13, "movie", "Heat", None, Some("m:heat:1995"), None, 0, 0, 4).await;
    rule(&pool, 14, "program", "Heat", None, Some("m:heat:1995"), None, -1, 0, 5).await;
    // The oldest Quiz keeps its latest 3, the second all; the movies
    // their latest 2 and 5.
    for (n, keep, count) in [(10u8, "latest", Some(3)), (13, "latest", Some(2)), (14, "latest", Some(5))] {
        sqlx::query("UPDATE live_rules SET keep = ?2, keep_count = ?3 WHERE id = ?1")
            .bind(id(n))
            .bind(keep)
            .bind(count)
            .execute(&pool)
            .await
            .unwrap();
    }
    // What the second Quiz recorded.
    sql(
        &pool,
        "INSERT INTO live_recordings (id, rule_id, profile_id, library_id, program_key, channel_id, channel_name,
             program_start, program_stop, start, stop, title, state, created)
         VALUES (?1, ?2, ?3, ?4, 'se:quiz:1:1', ?5, 'One', 0, 1, 0, 1, 'Quiz', 'deleted', 0)",
        &[20, 11, 1, 2, 9],
    )
    .await;
    // Two recordings whose works went before: one with its copy, now of
    // another work, one with nothing.
    sql(
        &pool,
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', 'provider', 1)",
        &[30],
    )
    .await;
    sql(&pool, "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'recorded', 0, 1)", &[40, 30])
        .await;
    for (n, work, copy) in [(21u8, 98u8, Some(40u8)), (22, 99, None)] {
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, work_id, copy_id, channel_id,
                 channel_name, program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, 'm:heat:1995', ?4, ?5, ?3, 'One', 0, 1, 0, 1, 'Heat', 'recorded', 0)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(2))
        .bind(id(work))
        .bind(copy.map(id))
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let rules: Vec<FoldedRule> =
        sqlx::query_as("SELECT id, priority, padding_before, keep, keep_count FROM live_rules ORDER BY created")
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(
        rules,
        [
            (id(10), 2, 60_000, "all".into(), None),
            (id(12), 0, 0, "all".into(), None),
            (id(13), 0, 0, "latest".into(), Some(7)),
        ],
        "the oldest kept, with the highest priority, the widest padding and the keeping that deletes least; \
         one only on a channel is another"
    );
    let owner: Vec<u8> = sqlx::query_scalar("SELECT rule_id FROM live_recordings WHERE id = ?1")
        .bind(id(20))
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(owner, id(10), "what the folded rule recorded is the oldest's");
    let works: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT work_id FROM live_recordings WHERE id IN (?1, ?2) ORDER BY id")
            .bind(id(21))
            .bind(id(22))
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(works, [Some(id(30)), None], "one follows its copy, the other has none");
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('live_rules')").fetch_all(db.read()).await.unwrap();
    assert!(!columns.contains(&"title_key".to_owned()));

    // The database keeps them one a program or series from now on.
    let mut tx = db.write().await.unwrap();
    let again = sqlx::query(
        "INSERT INTO live_rules (id, profile_id, library_id, kind, title, rule_key, created)
         VALUES (?1, ?2, ?3, 'series', 'Quiz', 'series:t:quiz', 9)",
    )
    .bind(id(15))
    .bind(id(1))
    .bind(id(2))
    .execute(&mut *tx)
    .await;
    assert!(again.is_err(), "a second Quiz on any channel is refused");
    drop(tx);
    db.close().await;
}

#[tokio::test]
async fn a_recording_follows_its_copy_when_its_work_goes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (sql, ids) in [
        ("INSERT INTO accounts (id, name, created) VALUES (?1, 'a', 0)", &[1][..]),
        ("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?1, 'p', 1, 1, 0)", &[1]),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', 'provider', 1)",
            &[30],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Heat', 'Heat', 'provider', 1)",
            &[31],
        ),
        (
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Other', 'Other', 'provider', 1)",
            &[32],
        ),
        ("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?2, 'recorded', 0, 1)", &[40, 30]),
    ] {
        let mut query = sqlx::query(sql);
        for n in ids {
            query = query.bind(id(*n));
        }
        query.execute(&mut *tx).await.unwrap();
    }
    for (n, work, copy) in [(20u8, 30u8, Some(40u8)), (21, 32, None)] {
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, work_id, copy_id, channel_id,
                 channel_name, program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, 'm:heat:', ?4, ?5, ?3, 'One', 0, 1, 0, 1, 'Heat', 'recorded', 0)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(2))
        .bind(id(work))
        .bind(copy.map(id))
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // A merge: the copy moves, then the work goes. A prune: it goes.
    sqlx::query("UPDATE copies SET work_id = ?2 WHERE work_id = ?1")
        .bind(id(30))
        .bind(id(31))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(id(30)).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(id(32)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let works: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT work_id FROM live_recordings ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(works, [Some(id(31)), None]);
    db.close().await;
}

#[tokio::test]
async fn a_movies_rule_folded_into_a_shows_library_takes_back_its_movies_library() {
    const STEP: i64 = 20_270_147_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path, STEP).await;
    sql(&pool, "INSERT INTO accounts (id, name, created) VALUES (?1, 'a', 0)", &[1]).await;
    sql(&pool, "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?1, 'p', 1, 1, 0)", &[1])
        .await;
    for (n, kind) in [(2u8, "shows"), (3, "movies"), (4, "movies")] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, ?2, ?3, 'en', 'GB', 0, 1)",
        )
        .bind(id(n))
        .bind(kind)
        .bind(i64::from(n))
        .execute(&pool)
        .await
        .unwrap();
    }
    // Heat's rule (its guide's own id), folded into a shows library,
    // recorded into movies library 4 last; Quiz's, an episode's recorded
    // into the shows library, stays; a movie's rule in a shows library
    // with nothing recorded has no library to take back.
    for (n, title, key) in
        [(10u8, "Heat", "id:crid://x/123"), (11, "Quiz", "se:quiz:1:1"), (12, "Ronin", "m:ronin:1998")]
    {
        sqlx::query(
            "INSERT INTO live_rules (id, profile_id, library_id, kind, title, rule_key, program_key, created)
             VALUES (?1, ?2, ?3, 'program', ?4, 'one:' || ?5, ?5, 0)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(2))
        .bind(title)
        .bind(key)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (n, rule, library, state, created) in [
        (20u8, 10u8, 3u8, "recorded", 1i64),
        (21, 10, 4, "deleted", 2),
        (22, 10, 2, "scheduled", 3),
        (23, 11, 2, "scheduled", 3),
        (24, 11, 2, "recorded", 1),
    ] {
        sqlx::query(
            "INSERT INTO live_recordings (id, rule_id, profile_id, library_id, program_key, channel_id, channel_name,
                 program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, ?4, 'k', ?3, 'One', 0, 1, 0, 1, 'T', ?5, ?6)",
        )
        .bind(id(n))
        .bind(id(rule))
        .bind(id(1))
        .bind(id(library))
        .bind(state)
        .bind(created)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let rules: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT id, library_id FROM live_rules ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(rules, [(id(10), id(4)), (id(11), id(2)), (id(12), id(2))]);
    let recordings: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT id, library_id FROM live_recordings ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(
        recordings,
        [(id(20), id(3)), (id(21), id(4)), (id(22), id(4)), (id(23), id(2)), (id(24), id(2))],
        "what it has scheduled goes there; what it recorded stays"
    );
    db.close().await;
}

#[tokio::test]
async fn recordings_without_categories_take_them_from_the_guide_where_it_still_has_their_program() {
    const STEP: i64 = 20_270_154_000_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path, STEP).await;
    sql(&pool, "INSERT INTO accounts (id, name, created) VALUES (?1, 'a', 0)", &[1]).await;
    sql(&pool, "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?1, 'p', 1, 1, 0)", &[1])
        .await;
    sql(
        &pool,
        "INSERT INTO connections (id, integration, name, roles, config, created, updated)
         VALUES (?1, 'xmltv', 'Guide', '[]', '{}', 0, 0)",
        &[3],
    )
    .await;
    sql(&pool, "INSERT INTO live_guides (connection_id, position) VALUES (?1, 0)", &[3]).await;
    sql(
        &pool,
        "INSERT INTO live_channels (id, name, guide, guide_channel, created) VALUES (?1, 'One', ?2, 'one.uk', 0)",
        &[4, 3],
    )
    .await;
    // The guide still has the news at 100 and the quiz at 200, with
    // categories, and a film at 300 without.
    for (start, title, categories) in
        [(100i64, "News", r#"["News"]"#), (200, "Quiz", r#"["Game Show"]"#), (300, "Film", "[]")]
    {
        sqlx::query(
            "INSERT INTO live_programs (guide, channel, start, stop, title, categories)
             VALUES (?1, 'one.uk', ?2, ?3, ?4, ?5)",
        )
        .bind(id(3))
        .bind(start)
        .bind(start + 50)
        .bind(title)
        .bind(categories)
        .execute(&pool)
        .await
        .unwrap();
    }
    // The news recorded before categories were kept; the quiz's program
    // now another at its time; the film's has none; one with its own;
    // one the guide has moved on from.
    for (n, start, title, categories) in [
        (20u8, 100i64, "News", "[]"),
        (21, 200, "Darts", "[]"),
        (22, 300, "Film", "[]"),
        (23, 100, "News", r#"["Movie"]"#),
        (24, 10, "Old News", "[]"),
    ] {
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, channel_id, channel_name,
                 program_start, program_stop, start, stop, title, state, created, categories)
             VALUES (?1, ?2, ?3, 'k', ?4, 'One', ?5, ?5, ?5, ?5, ?6, 'recorded', 0, ?7)",
        )
        .bind(id(n))
        .bind(id(1))
        .bind(id(2))
        .bind(id(4))
        .bind(start)
        .bind(title)
        .bind(categories)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let categories: Vec<(Vec<u8>, String)> =
        sqlx::query_as("SELECT id, categories FROM live_recordings ORDER BY id").fetch_all(db.read()).await.unwrap();
    assert_eq!(
        categories,
        [
            (id(20), r#"["News"]"#.to_owned()),
            (id(21), "[]".to_owned()),
            (id(22), "[]".to_owned()),
            (id(23), r#"["Movie"]"#.to_owned()),
            (id(24), "[]".to_owned()),
        ]
    );
    db.close().await;
}
