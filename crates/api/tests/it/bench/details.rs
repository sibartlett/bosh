//! Movie and show pages. Run alone as described in bench-results/README.md.

use super::{Call, Library, OTHERS, OWNER, PlayedTo, Size, api, json, libraries, metadata, ok, send, titles};
use axum::http::Method;
use catalog::{Access, Probed, Rule};
use sha2::{Digest, Sha256};
use std::time::Instant;
use transcoder_api::{DynamicRange, MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

fn probe(n: i64) -> Probed {
    let hd = n % 3 != 0;
    let mut streams = vec![MediaStream {
        kind: StreamKind::Video,
        codec: if hd { "h264" } else { "hevc" }.into(),
        width: Some(if hd { 1920 } else { 3840 }),
        height: Some(if hd { 1080 } else { 2160 }),
        dynamic_range: (!hd).then_some(DynamicRange::Hdr10),
        ..MediaStream::default()
    }];
    for (index, language) in [(1, "eng"), (2, "fre"), (3, "eng"), (4, "eng"), (5, "eng"), (6, "fre")] {
        let audio = index <= 4;
        streams.push(MediaStream {
            index,
            kind: if audio { StreamKind::Audio } else { StreamKind::Subtitle },
            codec: if audio { "aac" } else { "subrip" }.into(),
            language: Some(language.into()),
            title: (index == 3).then(|| "Director commentary".into()),
            channels: audio.then_some(if index == 1 { 6 } else { 2 }),
            default: index == 1,
            original: index == 2 && n % 2 == 0,
            audio_description: index == 4,
            forced: index == 5,
            bitrate: audio.then_some(160_000 + n),
            ..MediaStream::default()
        });
    }
    let info =
        MediaInfo { streams, container: Some("mkv".into()), duration_ms: Some(2_700_000 + n), ..MediaInfo::default() };
    Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) }
}

async fn fixture(lib: &mut Library) -> [Uuid; 2] {
    let size = Size { movies: 0, shows: 1, seasons: 2, episodes: 12, people: 64, channels: 0, programs: 0, history: 0 };
    titles(lib, size).await;
    titles(lib, Size { movies: 1, seasons: 40, episodes: 25, ..size }).await;
    metadata(lib, size).await;
    let mut tx = lib.db.write().await.unwrap();
    sqlx::query(r#"UPDATE works SET date = '2020-01-01', min_age = iif(kind = 'episode' AND "index" % 5 = 0, 18, 8)"#)
        .execute(&mut *tx)
        .await
        .unwrap();
    // Another copy of each movie and every fourth episode.
    sqlx::query(
        r#"INSERT INTO files(id, location_id, path, size, change_seq, added)
        SELECT unhex(printf('%032x', c.seq)), f.location_id, f.path || '.2', f.size, f.change_seq, f.added+1
        FROM files f JOIN copy_parts p ON p.file_id=f.id JOIN copies c ON c.id=p.copy_id JOIN works w ON c.work_id=w.id
        WHERE w.kind='movie' OR w."index"%4=0"#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO copies(id, work_id, origin, added, seq)
        SELECT f.id,c.work_id,'scanned',c.added+1,c.seq+100000 FROM copies c JOIN files f ON f.id=unhex(printf('%032x', c.seq))")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO copy_parts(copy_id, position, file_id) SELECT id, 0, id FROM files WHERE path LIKE '%.2'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE library_works SET copies=2, reachable=2 WHERE work_id IN (SELECT work_id FROM copies GROUP BY work_id HAVING count(*)=2)")
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    for location in [lib.tv_at, lib.films_at] {
        for file in lib.catalog.files_to_probe(location, 1, None, 2000).await.unwrap() {
            assert!(lib.catalog.probed(&file, &probe(file.size + i64::from(file.path.ends_with(".2")))).await.unwrap());
        }
    }
    let mut shows = [Uuid::nil(); 2];
    for (show, start) in shows.iter_mut().zip([0, 24]) {
        *show = sqlx::query_scalar("SELECT root_id FROM works WHERE id=?1")
            .bind(lib.episodes[start].0)
            .fetch_one(lib.db.read())
            .await
            .unwrap();
        for profile in [OWNER.profile, OTHERS[1].profile] {
            lib.catalog.mark_watched(profile, lib.episodes[start].0, catalog::Mark::Watched).await.unwrap();
            let (work, copy) = lib.episodes[start + 1];
            lib.catalog
                .played_to(&PlayedTo {
                    profile,
                    work,
                    copy,
                    edition_key: String::new(),
                    position: 240_000,
                    duration: Some(2_700_000),
                    credits: None,
                })
                .await
                .unwrap();
        }
    }
    shows
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "local timings on a synthetic library"]
async fn pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = libraries(dir.path()).await;
    let shows = fixture(&mut lib).await;
    let (db, app, _, _) = api(dir.path(), &lib.context).await;
    let router = app.router();
    ok(
        &router,
        &Call {
            method: Method::PUT,
            body: Some(json!({"age": {"how":"age","age":12}})),
            ..Call::get("limits", format!("/api/v1/profiles/{}/limits", OTHERS[1].profile)).by(1)
        },
    )
    .await;
    let limited = Access::new(None, vec![Rule { age: Some(12), ..Rule::default() }]);
    let viewers = [(0, OWNER.profile, Access::everything()), (2, OTHERS[1].profile, limited)];
    for (_, profile, access) in &viewers {
        lib.catalog.keep_watch_states(*profile, access, false, None, &|| false).await.unwrap();
    }
    db.gather_statistics().await.unwrap();
    if let Ok(path) = std::env::var("BOSH_DETAILS_KEEP") {
        db.copy_to(std::path::Path::new(&path)).await.unwrap();
    }
    for (name, id) in [("movie", lib.movies[0].0), ("typical", shows[0]), ("large", shows[1])] {
        let route = if name == "movie" { "works" } else { "shows" };
        for (who, profile, access) in &viewers {
            let call = Call::get(name, format!("/api/v1/{route}/{id}")).by(*who);
            let expected = ok(&router, &call).await;
            assert_eq!(expected["available"], true);
            assert_eq!(expected["formats"]["audio_description"], true);
            if name == "movie" {
                assert_eq!(expected["copies"].as_array().unwrap().len(), 2);
                assert_eq!(expected["copies"][0]["audio_tracks"].as_array().unwrap().len(), 4);
                assert_eq!(expected["copies"][0]["files"].is_array(), *who == 0);
            } else {
                assert_eq!(
                    expected["episodes"],
                    match (name, *who) {
                        ("typical", 0) => 24,
                        ("typical", _) => 20,
                        (_, 0) => 1000,
                        _ => 800,
                    }
                );
                assert_eq!(expected["watched_episodes"], 1);
                assert_eq!(expected["next"]["why"], "resume");
            }
            let digest = Sha256::digest(serde_json::to_vec(&expected).unwrap());
            let hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            for clients in [1, 8] {
                let mut us = Vec::new();
                for _ in 0..9 {
                    let start = Instant::now();
                    let answers = futures_util::future::join_all((0..clients).map(|_| send(&router, &call))).await;
                    us.push(start.elapsed().as_micros());
                    for (status, bytes) in answers {
                        assert!(status.is_success());
                        assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(), expected);
                    }
                }
                println!("{}", json!({"page":name,"restricted":*who==2,"clients":clients,"us":us,"sha256":hash}));
            }
            if name == "movie" {
                continue;
            }
            let catalog = &lib.catalog;
            let mut times = Vec::new();
            for _ in 0..9 {
                let start = Instant::now();
                catalog.show_formats(access, id).await.unwrap();
                let formats = start.elapsed().as_micros();
                let start = Instant::now();
                catalog.show_episodes(access, *profile, id).await.unwrap();
                let episodes = start.elapsed().as_micros();
                let start = Instant::now();
                catalog.show_seasons(access, *profile, id).await.unwrap();
                times.push([formats, episodes, start.elapsed().as_micros()]);
            }
            println!("{}", json!({"page":name,"restricted":*who==2,"formats_episodes_seasons_us":times}));
        }
    }
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe=NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    for (who, _, access) in viewers {
        let mut times = Vec::new();
        for _ in 0..9 {
            let start = Instant::now();
            let formats = lib.catalog.show_formats(&access, shows[1]).await.unwrap();
            times.push(start.elapsed().as_micros());
            assert!(formats.audio.is_empty());
            assert_eq!(formats.pictures.len(), 2);
        }
        println!("{}", json!({"page":"large","restricted":who==2,"no_probe_us":times}));
    }
}
