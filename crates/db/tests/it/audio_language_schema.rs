//! The audio language's steps (crates/db/migrations) as an older
//! server's database meets them: a profile left on "The original
//! language", which stored none, moves to the original-language rule it
//! promised, and works matched before their original language was kept
//! are asked for again.

#![allow(clippy::unwrap_used)]

const STEP: i64 = 20_270_240_000_000;

fn id(n: u8) -> Vec<u8> {
    let mut id = vec![0; 16];
    id[15] = n;
    id
}

/// A database migrated to just before [`STEP`] (the first of the two), at
/// `path`.
async fn before(path: &std::path::Path) -> sqlx::SqlitePool {
    let mut migrator =
        sqlx::migrate::Migrator::new(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")))
            .await
            .unwrap();
    assert!(migrator.migrations.iter().any(|m| m.version == STEP));
    migrator.migrations = migrator.migrations.iter().filter(|m| m.version < STEP).cloned().collect::<Vec<_>>().into();
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    migrator.run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn profiles_left_on_the_original_language_take_the_original_rule() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
        .bind(id(1))
        .execute(&pool)
        .await
        .unwrap();
    // One left on "The original language" (none stored), one on French.
    for (profile, audio) in [(2, None), (3, Some("fr"))] {
        sqlx::query(
            "INSERT INTO profiles (id, account_id, name, role, main, created, audio_language)
             VALUES (?1, ?2, 'p', 3, 0, 0, ?3)",
        )
        .bind(id(profile))
        .bind(id(1))
        .bind(audio)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = db::Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let audio = |profile: u8| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>("SELECT audio_language FROM profiles WHERE id = ?1")
                .bind(id(profile))
                .fetch_one(db.read())
                .await
                .unwrap()
        }
    };
    assert_eq!(audio(2).await.as_deref(), Some("original"));
    assert_eq!(audio(3).await.as_deref(), Some("fr"), "a language set stays");
    // A profile made after it has none: its own language.
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'q', 3, 0, 0)")
        .bind(id(4))
        .bind(id(1))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(audio(4).await, None);
}

#[tokio::test]
async fn works_matched_without_an_original_language_are_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bosh.db");
    let pool = before(&path).await;
    // A movie and a show matched before, a movie that has one, and one
    // never matched; each fetched once (`credits_refreshed`, `refreshed`).
    let works = [
        (1, "movie", "provider", "{}"),
        (2, "show", "provider", r#"{"content_ratings":{}}"#),
        (3, "movie", "provider", r#"{"original_language":"ja"}"#),
        (4, "movie", "unidentified", "{}"),
        (5, "movie", "provider", "not json"),
        (6, "show", "provider", "{}"),
    ];
    for (n, kind, origin, details) in works {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq, details,
                                refreshed, credits_refreshed, refresh_locked)
             VALUES (?1, ?2, ?1, 'en', 't', 't', ?3, 0, ?4, 9, 9, ?5)",
        )
        .bind(id(n))
        .bind(kind)
        .bind(origin)
        .bind(details)
        .bind(n == 6)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let db = db::Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    let marks = |n: u8| {
        let db = db.clone();
        async move {
            sqlx::query_as::<_, (Option<i64>, Option<i64>)>(
                "SELECT refreshed, credits_refreshed FROM works WHERE id = ?1",
            )
            .bind(id(n))
            .fetch_one(db.read())
            .await
            .unwrap()
        }
    };
    assert_eq!(marks(1).await, (Some(9), None), "the movie: its credits' catch-up asks again");
    assert_eq!(marks(2).await, (Some(9), Some(9)), "a show is asked as shows are filled: no mark");
    assert_eq!(marks(3).await, (Some(9), Some(9)), "it has one");
    assert_eq!(marks(4).await, (Some(9), Some(9)), "not matched");
    assert_eq!(marks(5).await, (Some(9), None), "details that can't be read have none");
    assert_eq!(marks(6).await, (Some(9), Some(9)), "locked against refreshes: left as it is");
}
