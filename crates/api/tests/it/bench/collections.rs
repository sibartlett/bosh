//! Opening and paging through a large collection, through the HTTP router.
//! Run alone as described in bench-results/README.md.

use super::{Call, Library, OTHERS, api, json, libraries, ok, send};
use axum::http::Method;
use sha2::{Digest, Sha256};
use std::time::Instant;
use uuid::Uuid;

const MOVIES: i64 = 20_000;
const RUNS: usize = 6;

async fn movies(lib: &Library) {
    let mut tx = lib.db.write().await.unwrap();
    sqlx::query(
        "WITH RECURSIVE movie(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM movie WHERE n < ?1)
         INSERT INTO works(id, root_id, kind, language, title, sort_title, year, min_age, origin, seq, added, runtime)
         SELECT unhex(printf('%032x', n)), unhex(printf('%032x', n)), 'movie', 'en',
                printf('The Movie %05d', n), printf('Movie %05d', n), 1980 + n%45, 6 + n%12, 'provider', n,
                1700000000000 + n*60000, 5400000 FROM movie",
    )
    .bind(MOVIES)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_works(library_id, work_id, root_id, kind, copies, reachable, added)
         SELECT ?1, id, id, kind, 1, 1, added FROM works",
    )
    .bind(lib.films)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO files(id, location_id, path, size, change_seq, added, width, height, dynamic_range, probe)
         SELECT id, ?1, title || '.mkv', 4000000000, seq, added, iif(seq%3=0,3840,1920), iif(seq%3=0,2160,1080),
                iif(seq%3=0,'hdr10','sdr'), json_object('padding', printf('%02048d',seq)) FROM works",
    )
    .bind(lib.films_at)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO copies(id, work_id, duration, origin, added, seq)
                 SELECT id, id, runtime, 'scanned', added, seq FROM works",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO copy_parts(copy_id, position, file_id) SELECT id, 0, id FROM works")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
#[ignore = "local timings on a synthetic library"]
async fn browsing() {
    let dir = tempfile::tempdir().unwrap();
    let lib = libraries(dir.path()).await;
    movies(&lib).await;
    let (db, setup, _, _) = api(dir.path(), &lib.context).await;
    ok(
        &setup.router(),
        &Call {
            method: Method::PUT,
            body: Some(json!({"age": {"how":"age","age":12}})),
            ..Call::get("limits", format!("/api/v1/profiles/{}/limits", OTHERS[1].profile)).by(1)
        },
    )
    .await;
    db.close().await;
    let mut tx = lib.db.write().await.unwrap();
    let manual = Uuid::from_u128(1);
    let year = Uuid::from_u128(2);
    let resolution = Uuid::from_u128(3);
    for (id, name, condition) in [
        (manual, "Manual", None),
        (year, "Year", Some(json!({"field":"year","op":"between","values":[2000,2024]}))),
        (resolution, "Resolution", Some(json!({"field":"resolution","op":"is","values":["4k"]}))),
    ] {
        let rule = condition.map(|c| {
            json!({"version":1,"kind":"movie","match":{"all":[c]},
            "sort":{"by":"released","descending":true}})
            .to_string()
        });
        sqlx::query(
            "INSERT INTO collections(id, library_id, title, sort_title, kind, rule, sort, created, seq)
                     VALUES (?1, ?2, ?3, ?3, ?4, ?5, 'custom', 1, 1)",
        )
        .bind(id)
        .bind(lib.films)
        .bind(name)
        .bind(if rule.is_some() { "smart" } else { "manual" })
        .bind(rule)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO collection_works(collection_id, work_id, position, source)
                 SELECT ?1, id, seq*7919%20000, 'owner' FROM works WHERE seq%2=1",
    )
    .bind(manual)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    lib.db.gather_statistics().await.unwrap();
    if let Ok(path) = std::env::var("BOSH_COLLECTIONS_KEEP") {
        lib.db.copy_to(std::path::Path::new(&path)).await.unwrap();
    }
    lib.db.close().await;

    for (name, id) in [("manual", manual), ("year", year), ("resolution", resolution)] {
        for who in [1, 2] {
            let (db, app, _, _) = api(dir.path(), &lib.context).await;
            let router = app.router();
            let detail = format!("/api/v1/collections/{id}");
            let first = format!("{detail}/works?limit=120");
            let mut expected = None;
            for run in 0..RUNS {
                let mut hash = Sha256::new();
                let mut times = Vec::new();
                let mut cursor = None;
                let mut total = None;
                for step in 0..6 {
                    if step == 3 {
                        // A write unrelated to membership between the second and third pages.
                        let mut tx = db.write().await.unwrap();
                        sqlx::query("UPDATE accounts SET name = ?1 WHERE id = ?2")
                            .bind(format!("friend-{name}-{who}-{run}"))
                            .bind(OTHERS[2].account)
                            .execute(&mut *tx)
                            .await
                            .unwrap();
                        tx.commit().await.unwrap();
                    }
                    let uri = match step {
                        0 => detail.clone(),
                        1 => first.clone(),
                        2 | 3 => format!("{first}&after={}", cursor.as_ref().unwrap()),
                        4 => format!("{first}&sort=title"),
                        _ => format!("{detail}/artwork/poster"),
                    };
                    let call = Call::get(name, uri).by(who);
                    let start = Instant::now();
                    let (status, bytes) = send(&router, &call).await;
                    times.push(start.elapsed().as_micros());
                    if step == 5 {
                        // No pictures on disk. This still selects the cover for the viewer.
                        assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
                        continue;
                    }
                    assert!(status.is_success(), "{status} {}", String::from_utf8_lossy(&bytes));
                    hash.update(&bytes);
                    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    if step == 0 {
                        total = result["count"].as_i64();
                        assert_eq!(result["runtime_minutes"], total.unwrap() * 90);
                    } else {
                        assert_eq!(result["total"].as_i64(), total);
                        assert_eq!(result["items"].as_array().unwrap().len(), 120);
                        cursor = Some(result["next"].as_str().unwrap().to_owned());
                    }
                }
                let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(expected.get_or_insert_with(|| digest.clone()), &digest);
                println!(
                    "{}",
                    json!({"collection":name,"restricted":who==2,"run":run,"us":times,
                    "count":total,"sha256":digest})
                );
            }
            db.close().await;
        }
    }
}
