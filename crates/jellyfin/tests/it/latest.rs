//! `/Items/Latest` as an app asks for it: only what's unwatched, however far
//! back that is, and shows alone (jellyfin.md#shows).

#![allow(clippy::unwrap_used)]

use axum::http::Method;
use uuid::Uuid;

use crate::swiftfin::{Server, film, hex, hiding, limit, names, run, server, work};

/// The library as one of movies: a film's row there is all that's asked.
async fn of_movies(s: &Server) {
    run(&s.db, "UPDATE libraries SET kind = 'movies' WHERE id = ?1", s.library).await;
}

/// Every one of `title`'s episodes or films made watched but those named.
async fn watched_but(s: &Server, user: &str, kind: &str, but: &[&str]) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO work_states (profile_id, work_id, watched, last_watched, seq)
         SELECT ?1, id, 1, 0, 0 FROM works
         WHERE kind = ?2 AND title NOT IN (SELECT value FROM json_each(?3))",
    )
    .bind(Uuid::parse_str(user).unwrap())
    .bind(kind)
    .bind(serde_json::json!(but).to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// More films than Latest reads, the unwatched ones the first to arrive.
#[tokio::test]
async fn the_unwatched_films_are_found_behind_a_hundred_watched_ones() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    of_movies(&s).await;
    for n in 0..130_u32 {
        let id = film(&s, 0x9000 + u128::from(n), &format!("Film {n:03}"), 2000).await;
        run(
            &s.db,
            "UPDATE library_works SET added = (SELECT CAST(substr(title, 6) AS INTEGER) FROM works WHERE id = ?1)
             WHERE work_id = ?1",
            id,
        )
        .await;
    }
    watched_but(&s, &user, "movie", &["Film 003", "Film 001", "Film 110"]).await;
    let latest = s.get(&token, "/Items/Latest?isPlayed=false&limit=16").await;
    assert_eq!(names(latest.as_array().unwrap()), ["Film 110", "Film 003", "Film 001"]);
    let latest = s.get(&token, "/Items/Latest?isPlayed=true&limit=3").await;
    assert_eq!(names(latest.as_array().unwrap()), ["Film 129", "Film 128", "Film 127"]);
    let latest = s.get(&token, "/Items/Latest?limit=3").await;
    assert_eq!(names(latest.as_array().unwrap()), ["Film 129", "Film 128", "Film 127"]);
}

/// More of a show's episodes than Latest reads, all watched, arrived after
/// one that isn't.
#[tokio::test]
async fn an_unwatched_episode_is_found_behind_five_hundred_watched_ones() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
         WITH RECURSIVE n(n) AS (SELECT 100 UNION ALL SELECT n + 1 FROM n WHERE n < 699)
         SELECT CAST(printf('%016d', n) AS BLOB), 'episode', w.id, ?1, 'en', 'More ' || n, 'more', n, 'provider', 0
         FROM n, works w WHERE w.parent_id = ?1 AND w.kind = 'season' AND w.\"index\" = 1",
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
         SELECT (SELECT library_id FROM library_works WHERE work_id = ?1), id, parent_id, root_id, kind, 1, 1,
                1900000000000 + \"index\"
         FROM works WHERE root_id = ?1 AND kind = 'episode' AND \"index\" >= 100",
    ] {
        sqlx::query(sql).bind(severance).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    // The double file's two, unwatched together, and one by itself.
    watched_but(&s, &user, "episode", &["Half Loop", "In Perpetuity", "The You You Are"]).await;
    let uri = "/Items/Latest?isPlayed=false&groupItems=false&limit=16";
    let latest = s.get(&token, uri).await;
    let mut found = names(latest.as_array().unwrap());
    found.sort_unstable();
    assert_eq!(found, ["Half Loop", "In Perpetuity"]);
    let latest = s.get(&token, "/Items/Latest?isPlayed=false").await;
    assert_eq!(latest[0]["Name"], "Severance");
    assert_eq!(latest[0]["ChildCount"], 2, "the double file once");
    // A double file goes by its first, whatever its second's mark.
    watched_but(&s, &user, "none", &[]).await;
    let first = work(&s.db, "episode", "In Perpetuity").await;
    run(
        &s.db,
        "INSERT INTO work_states (profile_id, work_id, watched, last_watched, seq)
                SELECT profile_id, ?1, 1, 0, 0 FROM work_states LIMIT 1",
        first,
    )
    .await;
    let latest = s.get(&token, uri).await;
    assert_eq!(names(latest.as_array().unwrap()), ["Half Loop"]);
}

/// Shows alone are shows, grouped or not, as they're items of their own to
/// Jellyfin; and kept by whether all their episodes here are watched.
#[tokio::test]
async fn shows_alone_are_listed_as_shows() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    for group in ["", "&groupItems=false", "&groupItems=true"] {
        let latest = s.get(&token, &format!("/Items/Latest?includeItemTypes=Series{group}")).await;
        let latest = latest.as_array().unwrap();
        let mut found = names(latest);
        found.sort_unstable();
        assert_eq!(found, ["Bluey", "Severance"], "{group}");
        assert!(latest.iter().all(|i| i["Type"] == "Series"), "{group}: {latest:?}");
    }
    let bluey = work(&s.db, "show", "Bluey").await;
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(bluey)), None, Some(&token)).await;
    for (played, name) in [("false", "Severance"), ("true", "Bluey")] {
        let uri = format!("/Items/Latest?includeItemTypes=Series&groupItems=false&isPlayed={played}");
        assert_eq!(names(s.get(&token, &uri).await.as_array().unwrap()), [name]);
    }
}

/// Severance, whose newest episode came last and is labeled "Gore", its
/// others first; and Bluey, between them.
async fn arrived(s: &Server) -> Uuid {
    let [severance, bluey] = [work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await];
    for (show, sql) in [
        (severance, "UPDATE library_works SET added = 1000 + (kind = 'show') * 1000 WHERE root_id = ?1"),
        (bluey, "UPDATE library_works SET added = 1500 WHERE root_id = ?1"),
    ] {
        run(&s.db, sql, show).await;
    }
    let newest = work(&s.db, "episode", "Half Loop").await;
    run(&s.db, "UPDATE library_works SET added = 2000 WHERE work_id = ?1", newest).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", newest).await;
    severance
}

/// Every episode of `show` labeled "Gore".
async fn all_gore(s: &Server, show: Uuid) {
    run(
        &s.db,
        "INSERT OR IGNORE INTO work_tags (work_id, kind, value)
         SELECT id, 'label', 'Gore' FROM works WHERE root_id = ?1 AND kind = 'episode'",
        show,
    )
    .await;
}

/// Each is where the newest of its episodes the profile sees puts it, and
/// one with none to it isn't there.
#[tokio::test]
async fn shows_alone_go_by_the_episodes_a_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = arrived(&s).await;
    let shows = async || {
        let latest = s.get(&token, "/Items/Latest?includeItemTypes=Series").await;
        names(latest.as_array().unwrap()).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(shows().await, ["Severance", "Bluey"]);
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(shows().await, ["Bluey", "Severance"]);
    all_gore(&s, severance).await;
    assert_eq!(shows().await, ["Bluey"]);
}

/// A show's date, and a library sorted by it, go by the newest of its
/// episodes the profile sees; one with none to it has no date, and is last.
#[tokio::test]
async fn a_shows_date_created_is_the_newest_episodes_a_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = arrived(&s).await;
    let uri = format!(
        "/Items?ParentId={}&Recursive=true&IncludeItemTypes=Series&SortBy=DateCreated&SortOrder=Descending\
         &Fields=DateCreated",
        hex(s.library)
    );
    let dated = async || {
        let item = |i: &serde_json::Value| (i["Name"].as_str().unwrap().to_owned(), i["DateCreated"].clone());
        s.items(&token, &uri).await.iter().map(item).collect::<Vec<_>>()
    };
    let at = |name: &str, second: &str| (name.to_owned(), serde_json::json!(second));
    let bluey = at("Bluey", "1970-01-01T00:00:01.5000000Z");
    assert_eq!(dated().await, [at("Severance", "1970-01-01T00:00:02.0000000Z"), bluey.clone()]);
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(dated().await, [bluey.clone(), at("Severance", "1970-01-01T00:00:01.0000000Z")]);
    all_gore(&s, severance).await;
    assert_eq!(dated().await, [bluey, ("Severance".to_owned(), serde_json::Value::Null)]);
}
