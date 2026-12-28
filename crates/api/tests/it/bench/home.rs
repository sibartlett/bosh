//! Home with many libraries. Run alone as described in bench-results/README.md.

use super::{
    Call, Guess, Library, OTHERS, OWNER, Size, add_library, api, json, libraries, metadata, ok, send, titles, viewing,
};
use axum::http::Method;
use catalog::{Access, RowPlace, Rule};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use uuid::Uuid;

async fn populate(lib: &mut Library, count: usize) -> Vec<Uuid> {
    let size =
        Size { movies: 48, shows: 12, seasons: 1, episodes: 4, people: 64, channels: 0, programs: 0, history: 0 };
    titles(lib, size).await;
    let mut ids = vec![lib.films, lib.family, lib.tv];
    for library in 3..count {
        let root = format!("/movies-{library}");
        let (id, location) = add_library(&lib.catalog, &format!("Movies {library}"), "movies", &root).await;
        ids.push(id);
        for i in 0..size.movies {
            // Every fourth fingerprint matches a film in the first library.
            let n = if i % 4 == 0 { 2 * i } else { library * size.movies + i };
            let guess = Guess {
                kind: "movie",
                title: format!("Film {n}"),
                year: Some(2000),
                ids: Vec::new(),
                edition: None,
                episode: None,
            };
            let work = lib.copy(location, format!("{root}/{n}.mkv"), n, &guess).await;
            if i % 4 == 0 {
                assert_eq!(work, lib.movies[n].0);
            }
            lib.clock.advance(Duration::from_secs(1));
        }
    }
    metadata(lib, size).await;
    // Keep shows visible and restrict some episodes, regardless of the scan's sequence numbers.
    let mut tx = lib.db.write().await.unwrap();
    sqlx::query(
        r#"UPDATE works SET min_age = CASE WHEN kind='episode' AND "index"=4 THEN 18 ELSE 8 END WHERE kind <> 'movie'"#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    viewing(lib, size).await;
    ids
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "local timings on synthetic libraries"]
async fn many_libraries() {
    for count in [5, 25, 100] {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = libraries(dir.path()).await;
        let mut ids = populate(&mut lib, count).await;
        let (db, app, _, _) = api(dir.path(), &lib.context).await;
        let router = app.router();
        let kid = OTHERS[1].profile;
        lib.catalog.set_profile_libraries(kid, Some(&[lib.tv]), &[lib.family]).await.unwrap();
        ids.pop();
        ok(
            &router,
            &Call {
                method: Method::PUT,
                body: Some(json!({"age": {"how":"age","age":12}, "libraries":ids})),
                ..Call::get("limits", format!("/api/v1/profiles/{kid}/limits")).by(1)
            },
        )
        .await;
        let limited = Access::new(Some(ids), vec![Rule { age: Some(12), ..Rule::default() }]);
        for (profile, access) in [(OWNER.profile, Access::everything()), (kid, limited)] {
            lib.catalog.keep_watch_states(profile, &access, false, None, &|| false).await.unwrap();
        }
        let hand: Vec<_> = lib.movies.iter().step_by(2).rev().take(20).map(|(id, _)| id).collect();
        for work in &hand {
            for who in [0, 2] {
                let call = Call {
                    method: Method::PUT,
                    body: Some(json!({"listed":true})),
                    ..Call::get("list", format!("/api/v1/works/{work}/my-list")).by(who)
                };
                let (status, _) = send(&router, &call).await;
                assert!(status.is_success() || (who == 2 && status == axum::http::StatusCode::NOT_FOUND));
            }
        }
        for layout in ["default", "recent"] {
            if layout == "recent" {
                let mut rows = Vec::new();
                let ordered = lib.catalog.profile_libraries(OWNER.profile).await.unwrap();
                for library in ordered.into_iter().take(catalog::ROWS_AT_MOST - 1) {
                    let collections = lib.catalog.library_collections(library.library.id).await.unwrap();
                    rows.push(collections.iter().find(|c| c.builtin.as_deref() == Some("recently_added")).unwrap().id);
                }
                lib.catalog.set_rows(RowPlace::Home, &rows).await.unwrap();
                ok(
                    &router,
                    &Call {
                        method: Method::POST,
                        body: Some(json!({"title":"Picks", "works":hand, "on_home":true})),
                        ..Call::get("collection", format!("/api/v1/libraries/{}/collections", lib.films))
                    },
                )
                .await;
            }
            db.gather_statistics().await.unwrap();
            for who in [0, 2] {
                let call = Call::get("home", "/api/v1/home".into()).by(who);
                let (status, expected) = send(&router, &call).await;
                assert!(status.is_success());
                let home: serde_json::Value = serde_json::from_slice(&expected).unwrap();
                let rows = home["rows"].as_array().unwrap();
                assert_eq!(home["featured"].as_array().unwrap().len(), 6);
                assert_eq!(rows[0]["kind"], "continue_watching");
                assert!(rows.iter().any(|row| row["kind"] == "my_list"));
                let recent: Vec<_> = rows.iter().filter(|row| row["kind"] == "recently_added").collect();
                let pinned = count.min(if layout == "default" { 25 } else { 49 });
                let visible = if who == 0 { pinned } else { pinned.min(count - 1) - 1 };
                assert_eq!(recent.len(), visible, "{:?}", recent.iter().map(|r| &r["title"]).collect::<Vec<_>>());
                if who == 2 {
                    assert_eq!(recent[0]["library"], json!(lib.tv));
                }
                let items: usize = rows.iter().map(|r| r["items"].as_array().unwrap().len()).sum();
                let hash: String = Sha256::digest(&expected).iter().map(|b| format!("{b:02x}")).collect();
                for clients in [1, 8] {
                    let mut us = Vec::new();
                    for _ in 0..9 {
                        let start = Instant::now();
                        let answers = futures_util::future::join_all((0..clients).map(|_| send(&router, &call))).await;
                        us.push(start.elapsed().as_micros());
                        for (status, body) in answers {
                            assert!(status.is_success());
                            assert!(body == expected, "Home changed between requests");
                        }
                    }
                    println!(
                        "{}",
                        json!({"libraries":count,"layout":layout,"restricted":who==2,"clients":clients,
                        "rows":rows.len(),"recent":recent.len(),"items":items,"us":us,"sha256":hash})
                    );
                }
            }
        }
    }
}

// Use the catalog benchmark's titles, ties and watch histories through
// the router. The main pages benchmark warms each call before timing it.
#[path = "../../../../catalog/tests/it/library_bench/shows.rs"]
mod shows;

#[tokio::test]
#[ignore = "local timings on a synthetic library"]
async fn library_first_load() {
    let dir = tempfile::tempdir().unwrap();
    let lib = libraries(dir.path()).await;
    let titles = 50_000;
    let kid = OTHERS[1].profile;
    shows::seed(&lib.db, lib.tv, titles, OWNER.profile, kid).await;
    let (db, app, _, _) = api(dir.path(), &lib.context).await;
    ok(
        &app.router(),
        &Call {
            method: Method::PUT,
            body: Some(json!({"age":{"how":"age","age":13},"libraries":[lib.tv]})),
            ..Call::get("limits", format!("/api/v1/profiles/{kid}/limits")).by(1)
        },
    )
    .await;
    db.close().await;

    for saved in [false, true] {
        for who in [0, 2] {
            let restricted = who == 2;
            if saved {
                let (profile, access) = if restricted {
                    (kid, Access::new(Some(vec![lib.tv]), vec![Rule { age: Some(13), ..Rule::default() }]))
                } else {
                    (OWNER.profile, Access::everything())
                };
                let pass = lib.catalog.keep_watch_states(profile, &access, false, None, &|| false).await.unwrap();
                assert_eq!(pass.written, u64::from(titles));
                lib.db.gather_statistics().await.unwrap();
            }
            for started in [false, true] {
                let watch = if started { "&watch=started" } else { "" };
                let uri = format!("/api/v1/libraries/{}/works?limit=60&include_stops=true{watch}", lib.tv);
                let call = Call::get("Library", uri).by(who);
                let total = (1..=titles)
                    .filter(|n| (!restricted || n % 5 != 0) && (!started || (n + u32::from(restricted)) % 3 == 1))
                    .count();
                let mut first = Vec::new();
                let mut warm = Vec::new();
                let mut expected = None;
                for _ in 0..20 {
                    let (db, app, _, _) = api(dir.path(), &lib.context).await;
                    let router = app.router();
                    for samples in [&mut first, &mut warm] {
                        let start = Instant::now();
                        let (status, body) = send(&router, &call).await;
                        samples.push(start.elapsed().as_micros());
                        assert!(status.is_success());
                        let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(page["total"], total);
                        assert_eq!(page["items"].as_array().unwrap().len(), 60);
                        assert_eq!(page["stops"].as_array().unwrap().len(), 27);
                        let hash: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
                        assert_eq!(expected.get_or_insert_with(|| hash.clone()), &hash);
                    }
                    db.close().await;
                }
                println!(
                    "{}",
                    json!({"saved":saved,"restricted":restricted,"started":started,"first_us":first,
                           "warm_us":warm,"sha256":expected})
                );
            }
        }
    }
}
