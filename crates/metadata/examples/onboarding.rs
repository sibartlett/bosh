//! How soon a new server's posters show: a synthetic library matched on a
//! local stand-in for TMDB and its pictures fetched from a local stand-in
//! for its picture server, each answering after a delay as across the
//! internet. Prints when the first 20 posters, and every movie's and show's,
//! were in the catalog, and when pages showing them were told to refresh
//! (what a client sees), then when matching and fetching were done.
//!
//! ```text
//! cargo run --release -p metadata --example onboarding -- [movies] [shows] [delay ms]
//! ```
//!
//! Defaults: 500 movies, 300 shows of one to five seasons of eight episodes
//! (about 7,200 episodes), 150 ms. The picture server is TMDB's address
//! rewritten by a trigger in the bench's own database, as the real one
//! can't be reached without TLS.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout, reason = "a bench")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;
use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::Context;
use integrations::{Budget, Connections, OutsideClient, Reach, Redactor, Registry, Role, SecretKey};
use jobs::Class;
use metadata::{Blobs, Fetcher, Matcher};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeMovie, FakeSeason, FakeShow, FakeTmdb};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const SEASON_EPISODES: u32 = 8;

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |n: usize, default: u64| args.get(n).and_then(|a| a.parse().ok()).unwrap_or(default);
    let (movies, shows, delay) = (arg(1, 500), arg(2, 300), Duration::from_millis(arg(3, 150)));

    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::system();

    // The provider: movies with a few cast each, shows with seasons.
    let cast: Vec<(u64, &'static str, &'static str)> =
        (0..600).map(|n| (10_000 + n, leak(format!("Person {n}")), "Someone")).collect();
    let cast: &'static [(u64, &'static str, &'static str)] = Box::leak(cast.into_boxed_slice());
    let fake_movies: Vec<FakeMovie> = (0..movies)
        .map(|n| {
            let at = usize::try_from(n * 3 % 597).unwrap();
            FakeMovie {
                cast: &cast[at..at + 3],
                ..FakeMovie::new(1000 + n, leak(format!("Film {n}")), leak(format!("{}-05-05", 1980 + n % 40)))
            }
        })
        .collect();
    let fake = FakeTmdb::start(KEY, fake_movies).await;
    for n in 0..shows {
        let seasons = (1..=1 + u32::try_from(n % 5).unwrap())
            .map(|s| FakeSeason {
                number: s,
                episodes: (1..=SEASON_EPISODES)
                    .map(|e| FakeEpisode::new(e, leak(format!("Chapter {e}")), "2010-01-01"))
                    .collect(),
            })
            .collect();
        fake.add_show(FakeShow {
            seasons,
            ..FakeShow::new(500_000 + n, leak(format!("Series {n}")), leak(format!("{}-01-01", 1990 + n % 30)))
        });
    }

    // The picture server: a poster-sized answer to every address.
    let served = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pictures = listener.local_addr().unwrap();
    let mut body = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    body.extend_from_slice(&780u32.to_be_bytes());
    body.extend_from_slice(&1170u32.to_be_bytes());
    body.extend_from_slice(&[8, 6, 0, 0, 0]);
    body.resize(100 * 1024, 0);
    let body = Arc::new(body);
    {
        let served = served.clone();
        let router = axum::Router::new().fallback(move |uri: Uri| {
            let (served, body) = (served.clone(), body.clone());
            async move {
                tokio::time::sleep(delay).await;
                served.fetch_add(1, Ordering::Relaxed);
                // Each address its own picture, as each has its own hash.
                let mut body = (*body).clone();
                let tail = uri.path().as_bytes();
                let len = body.len();
                body[len - tail.len()..].copy_from_slice(tail);
                (StatusCode::OK, body).into_response()
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    }
    // TMDB's picture addresses lead to it.
    let to = format!("http://pictures.test:{}/", pictures.port());
    for (when, of) in [("INSERT", ""), ("UPDATE", "OF url ")] {
        for table in ["artwork", "people"] {
            let column = if table == "artwork" { "url" } else { "photo_url" };
            let of = of.replace("url", column);
            let sql = format!(
                "CREATE TRIGGER bench_{table}_{when} AFTER {when} {of}ON {table}
                 WHEN NEW.{column} LIKE 'https://image.tmdb.org/%'
                 BEGIN UPDATE {table} SET {column} = '{to}' || substr(NEW.{column}, 24) WHERE id = NEW.id; END"
            );
            let mut tx = db.write().await.unwrap();
            sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
    }

    let catalog = Catalog::new(context.clone(), db.clone());
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[5; 32]), dir.path().join("cache"));
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], serde_json::json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();

    // The libraries, as a scan leaves them: every file, nothing matched.
    let library = |name: &str, kind: &str| NewLibrary {
        name: name.into(),
        kind: kind.into(),
        language: "en".into(),
        country: "US".into(),
        locations: vec![NewLocation { connection: Uuid::from_u128(1), root: format!("/{kind}") }],
    };
    let movie_library = catalog.add_library(library("Movies", "movies")).await.unwrap();
    let show_library = catalog.add_library(library("Shows", "shows")).await.unwrap();
    let mut file = 0i64;
    let mut part = |path: String| {
        file += 1;
        NewPart { file: FileFacts { path, size: file, modified: None, version: None, fingerprint: None }, position: 0 }
    };
    for n in 0..movies {
        let guess = Guess {
            kind: "movie",
            title: format!("Film {n}"),
            year: i32::try_from(1980 + n % 40).ok(),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        let part = part(format!("Film {n}.mkv"));
        catalog.add_copy(movie_library.locations[0].id, vec![part], &guess).await.unwrap();
    }
    for n in 0..shows {
        for season in 1..=1 + i64::try_from(n % 5).unwrap() {
            for episode in 1..=i64::from(SEASON_EPISODES) {
                let guess = Guess {
                    kind: "episode",
                    title: format!("Series {n}"),
                    year: None,
                    ids: Vec::new(),
                    edition: None,
                    episode: Some(EpisodeGuess {
                        season: Some(season),
                        numbers: vec![episode],
                        show_folder: format!("Series {n}"),
                        folder: format!("Series {n}"),
                        ..EpisodeGuess::default()
                    }),
                };
                let part = part(format!("Series {n}/S{season:02}E{episode:02}.mkv"));
                catalog.add_copy(show_library.locations[0].id, vec![part], &guess).await.unwrap();
            }
        }
    }
    println!("{movies} movies, {shows} shows, {file} files; {} ms a request", delay.as_millis());
    fake.set_delay(delay);

    let blobs = Blobs::new(dir.path().join("blobs"));
    let http = OutsideClient::pinned(
        context.clone(),
        Reach::Public,
        Budget::new(context.clone(), metadata::artwork::PICTURE_LIMITS),
        Redactor::default(),
        &[("pictures.test", pictures)],
    )
    .unwrap();
    let matcher = Matcher::new(context.clone(), catalog.clone(), connections);
    let fetcher = Fetcher::new(catalog.clone(), blobs, http);
    let mut told = fetcher.changes();
    let mut matched = matcher.changes();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(matcher).handler(fetcher).build();
    {
        let jobs = jobs.clone();
        tokio::spawn(async move { jobs.run().await.unwrap() });
    }

    let clock = context.clock();
    let start = clock.elapsed();
    for added in [&movie_library, &show_library] {
        metadata::queue(&jobs, added.library.id, Class::New).await.unwrap();
    }
    let posters = || async {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM artwork a JOIN works w ON w.id = a.work_id
             WHERE w.kind IN ('movie', 'show') AND a.kind = 'poster' AND a.chosen = 1 AND a.blob IS NOT NULL",
        )
        .fetch_one(db.read())
        .await
        .unwrap();
        u64::try_from(n).unwrap()
    };
    let all = movies + shows;
    let (mut in_db20, mut in_db_all, mut seen20, mut seen_all) = (None, None, None, None);
    let mut events = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    loop {
        let told_now = tokio::select! {
            _ = tick.tick() => false,
            Some(_) = told.recv() => true,
            Some(_) = matched.recv() => true,
        };
        let at = clock.elapsed().saturating_sub(start);
        let n = posters().await;
        if n >= 20 && in_db20.is_none() {
            in_db20 = Some(at);
        }
        if n >= all && in_db_all.is_none() {
            in_db_all = Some(at);
        }
        if told_now {
            events += 1;
            if n >= 20 && seen20.is_none() {
                seen20 = Some(at);
            }
            if n >= all && seen_all.is_none() {
                seen_all = Some(at);
            }
        }
        if at > Duration::from_secs(2) && jobs.list(1).await.unwrap().is_empty() {
            break;
        }
    }
    let total = clock.elapsed().saturating_sub(start);
    let secs = |d: Option<Duration>| d.map_or("never".to_owned(), |d| format!("{:.1} s", d.as_secs_f64()));
    let fetched: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM artwork WHERE blob IS NOT NULL").fetch_one(db.read()).await.unwrap();
    let photos: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM people WHERE photo IS NOT NULL").fetch_one(db.read()).await.unwrap();
    println!("first 20 posters in the catalog: {}, told: {}", secs(in_db20), secs(seen20));
    println!("all {all} posters in the catalog: {}, told: {}", secs(in_db_all), secs(seen_all));
    println!(
        "done: {:.1} s; {fetched} pictures, {photos} photos, {} picture requests, {} TMDB requests, {events} refreshes told",
        total.as_secs_f64(),
        served.load(Ordering::Relaxed),
        fake.requests()
    );
}
