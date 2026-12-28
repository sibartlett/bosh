//! The main pages' calls timed on a large generated library, without the
//! database's statistics and with them (ops.md#the-databases-statistics).
//! Ignored by default, as timings mean nothing in a debug build or beside
//! other tests; run it alone, in a release build:
//!
//! ```text
//! cargo nextest run -p api --release --run-ignored only bench::main_pages --no-capture
//! ```
//!
//! It prints a table of each call's median and 90th percentile, in
//! milliseconds, and the calls whose answers differ between the two (the
//! statistics change plans, never results). Everything it makes comes from
//! fixed numbers, so each run builds the same library. `BOSH_BENCH_SCALE`
//! (1 unless set) multiplies the library's size, `BOSH_BENCH_RUNS` (25) the
//! timed requests of each call, and `BOSH_BENCH_KEEP=<file>` keeps a copy of
//! the database without statistics there, to look at its plans with
//! `EXPLAIN QUERY PLAN`. `BOSH_BENCH_FULL_ANALYZE=1` gathers the
//! statistics with a full `ANALYZE` rather than the server's sampled one,
//! to compare. The shows' watch states are kept first, as the upkeep keeps
//! them on a running server. `BOSH_BENCH_ANSWERS=<folder>` writes each call's answer
//! there, to compare two builds' answers.

#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::cast_precision_loss)]
#![allow(clippy::disallowed_methods, reason = "a benchmark times real requests, on the real clock")]

use std::fmt::Write as _;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api::{Api, Auth, Viewer};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::get;
use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart, PlayedTo};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// The clock's time while the library is made: 2026-11-18.
const NOW_SECS: u64 = 1_795_000_000;
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// The household's other profiles, each with plays, a list and history.
const OTHERS: [Viewer; 3] = [
    Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false },
    Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false },
    Viewer { account: Uuid::from_u128(6), profile: Uuid::from_u128(7), admin: false },
];

const ADJECTIVES: [&str; 24] = [
    "Silent",
    "Broken",
    "Golden",
    "Hidden",
    "Last",
    "Midnight",
    "Crimson",
    "Frozen",
    "Distant",
    "Wild",
    "Burning",
    "Lost",
    "Secret",
    "Electric",
    "Hollow",
    "Iron",
    "Paper",
    "Quiet",
    "Restless",
    "Savage",
    "Velvet",
    "Wandering",
    "Bright",
    "Dark",
];
const NOUNS: [&str; 40] = [
    "River",
    "Kingdom",
    "Harbor",
    "Garden",
    "Empire",
    "Signal",
    "Mirror",
    "Orchard",
    "Station",
    "Voyage",
    "Summer",
    "Winter",
    "Machine",
    "Island",
    "Letter",
    "Promise",
    "Shadow",
    "Storm",
    "Tower",
    "Valley",
    "Witness",
    "Highway",
    "Planet",
    "Circus",
    "Frontier",
    "Lighthouse",
    "Detective",
    "Hotel",
    "Engine",
    "Forest",
    "Desert",
    "Archive",
    "Comet",
    "Harvest",
    "Bridge",
    "Canyon",
    "Theory",
    "Orbit",
    "Crown",
    "Ballad",
];
const GENRES: [&str; 12] = [
    "Drama",
    "Comedy",
    "Action",
    "Thriller",
    "Science Fiction",
    "Documentary",
    "Animation",
    "Crime",
    "Romance",
    "Horror",
    "Family",
    "Mystery",
];
const RATINGS: [(&str, i64); 5] = [("G", 0), ("PG", 8), ("PG-13", 13), ("R", 17), ("NC-17", 18)];

/// Who's asking, by the `x-as` header: the owner unless another is named.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let who = headers.get("x-as").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok());
        let viewer = match who {
            Some(n) if n > 0 => OTHERS.get(n - 1).copied(),
            _ => Some(OWNER),
        };
        Box::pin(std::future::ready(viewer))
    }
}

/// The library's size, scaled by `BOSH_BENCH_SCALE`.
#[derive(Debug, Clone, Copy)]
struct Size {
    /// Movies in each of the two movie libraries.
    movies: usize,
    shows: usize,
    seasons: usize,
    episodes: usize,
    people: usize,
    channels: usize,
    /// Each channel's programs, an hour each, from an hour before now.
    programs: usize,
    /// History's plays for each profile.
    history: usize,
}

impl Size {
    fn scaled() -> Self {
        let scale: f64 = std::env::var("BOSH_BENCH_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let n = |base: usize| ((base as f64) * scale).round().max(1.0) as usize;
        Self {
            movies: n(1500),
            shows: n(500),
            seasons: 4,
            episodes: 12,
            people: n(6000),
            channels: n(1200),
            programs: 36,
            history: n(1500),
        }
    }
}

/// A title from the `n`th of the words' pairs: some share words, as a
/// library's do, so searches find several.
fn title(n: usize) -> String {
    let adjective = ADJECTIVES[n % ADJECTIVES.len()];
    let noun = NOUNS[(n / ADJECTIVES.len()) % NOUNS.len()];
    match n / (ADJECTIVES.len() * NOUNS.len()) {
        0 => format!("The {adjective} {noun}"),
        round => format!("{adjective} {noun} {}", round + 1),
    }
}

struct Library {
    db: db::Db,
    clock: Arc<ManualClock>,
    context: Context,
    catalog: Catalog,
    films: Uuid,
    family: Uuid,
    tv: Uuid,
    films_at: Uuid,
    family_at: Uuid,
    tv_at: Uuid,
    /// Works and their copies, as they're made.
    movies: Vec<(Uuid, Uuid)>,
    episodes: Vec<(Uuid, Uuid)>,
}

impl Library {
    /// Adds a file's copy, and says its work.
    async fn copy(&self, location: Uuid, path: String, n: usize, guess: &Guess) -> Uuid {
        let size = i64::try_from(n).unwrap() + 1;
        let fingerprint = Some(u64::try_from(n).unwrap().to_le_bytes().to_vec());
        let file = FileFacts { path, size, modified: None, version: None, fingerprint };
        self.catalog.add_copy(location, vec![NewPart { file, position: 0 }], guess).await.unwrap()
    }
}

async fn add_library(catalog: &Catalog, name: &str, kind: &str, root: &str) -> (Uuid, Uuid) {
    let added = catalog
        .add_library(NewLibrary {
            name: name.into(),
            kind: kind.into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: root.into() }],
        })
        .await
        .unwrap();
    (added.library.id, added.locations[0].id)
}

/// The libraries: two of movies, one of shows, each with a folder.
async fn libraries(dir: &Path) -> Library {
    let db = crate::database(dir).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW_SECS));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (OTHERS[0].account, "family"), (OTHERS[2].account, "friend")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in
        [(OWNER, "Owner", 1, 1), (OTHERS[0], "Sam", 3, 1), (OTHERS[1], "Kim", 3, 0), (OTHERS[2], "Alex", 3, 1)]
    {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, ?5, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let mut made = Vec::new();
    for (name, kind, root) in [("Films", "movies", "/films"), ("Family", "movies", "/family"), ("TV", "shows", "/tv")] {
        made.push(add_library(&catalog, name, kind, root).await);
    }
    Library {
        db,
        clock,
        context,
        catalog,
        films: made[0].0,
        family: made[1].0,
        tv: made[2].0,
        films_at: made[0].1,
        family_at: made[1].1,
        tv_at: made[2].1,
        movies: Vec::new(),
        episodes: Vec::new(),
    }
}

/// The movies and episodes, as a scan would add them, a minute apart.
async fn titles(lib: &mut Library, size: Size) {
    for n in 0..size.movies * 2 {
        let (location, folder) = if n % 2 == 0 { (lib.films_at, "films") } else { (lib.family_at, "family") };
        let name = title(n);
        let year = 1950 + i32::try_from(n % 75).unwrap();
        let guess = Guess {
            kind: "movie",
            title: name.clone(),
            year: Some(year),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        let work = lib.copy(location, format!("/{folder}/{name} ({year}).mkv"), n, &guess).await;
        lib.movies.push((work, Uuid::nil()));
        lib.clock.advance(Duration::from_secs(60));
    }
    let base = size.movies * 2;
    for show in 0..size.shows {
        let name = title(base + show);
        for season in 1..=size.seasons {
            for episode in 1..=size.episodes {
                let n = base + (show * size.seasons + season - 1) * size.episodes + episode;
                let (s, e) = (i64::try_from(season).unwrap(), i64::try_from(episode).unwrap());
                let guess = Guess {
                    kind: "episode",
                    title: name.clone(),
                    year: None,
                    ids: Vec::new(),
                    edition: None,
                    episode: Some(EpisodeGuess {
                        season: Some(s),
                        numbers: vec![e],
                        show_folder: name.clone(),
                        folder: name.clone(),
                        ..EpisodeGuess::default()
                    }),
                };
                let path = format!("/tv/{name}/Season {s}/{name} S{s:02}E{e:02}.mkv");
                let work = lib.copy(lib.tv_at, path, n, &guess).await;
                lib.episodes.push((work, Uuid::nil()));
            }
        }
        lib.clock.advance(Duration::from_secs(60));
    }
    // Each copy's work.
    for list in [&mut lib.movies, &mut lib.episodes] {
        for (work, copy) in list.iter_mut() {
            *copy = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1 ORDER BY seq LIMIT 1")
                .bind(*work)
                .fetch_one(lib.db.read())
                .await
                .unwrap();
        }
    }
}

/// What matching would have written: ratings, dates, ages, runtimes,
/// genres, people and their credits.
async fn metadata(lib: &Library, size: Size) {
    let mut tx = lib.db.write().await.unwrap();
    // The works' facts, spread from their sequence numbers.
    sqlx::query(
        "UPDATE works SET origin = 'provider',
             audience_rating = (seq * 7919 % 90) / 10.0, audience_votes = seq * 31 % 5000,
             critic_rating = (seq * 104729 % 100) / 10.0,
             summary = 'A story told at length, as providers write them, about ' || title || '.',
             runtime = CASE kind WHEN 'movie' THEN 5400000 + seq % 3600000 WHEN 'episode' THEN 2700000 END,
             refreshed = ?1",
    )
    .bind(i64::try_from(NOW_SECS).unwrap() * 1000)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE works SET date = printf('%04d-%02d-%02d', year, 1 + seq % 12, 1 + seq % 28)
         WHERE kind = 'movie' AND year IS NOT NULL",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // Episodes air a week apart, each show from its own year.
    sqlx::query(
        "UPDATE works SET date = date((SELECT 1990 + r.seq % 35 FROM works r WHERE r.id = works.root_id) || '-01-01',
                 '+' || (((SELECT s.\"index\" FROM works s WHERE s.id = works.parent_id) - 1) * 365 + \"index\" * 7) || ' days')
         WHERE kind = 'episode'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE works SET year = CAST(substr(date, 1, 4) AS INTEGER) WHERE kind = 'episode'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE works SET date = (SELECT min(e.date) FROM works e WHERE e.root_id = works.id AND e.kind = 'episode'),
             status = CASE seq % 3 WHEN 0 THEN 'continuing' ELSE 'ended' END
         WHERE kind = 'show'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE works SET year = CAST(substr(date, 1, 4) AS INTEGER) WHERE kind = 'show'")
        .execute(&mut *tx)
        .await
        .unwrap();
    for (n, (rating, age)) in RATINGS.iter().enumerate() {
        sqlx::query(
            "UPDATE works SET content_rating = ?1, rating_country = 'US', min_age = ?2
             WHERE root_id IN (SELECT id FROM works WHERE parent_id IS NULL AND seq % 5 = ?3)",
        )
        .bind(rating)
        .bind(age)
        .bind(i64::try_from(n).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE copies SET duration = 2700000 + seq % 600000").execute(&mut *tx).await.unwrap();
    // Two or three genres for each movie and show.
    for (n, genre) in GENRES.iter().enumerate() {
        sqlx::query(
            "INSERT INTO work_tags (work_id, kind, value, position)
             SELECT id, 'genre', ?1, 0 FROM works WHERE parent_id IS NULL
               AND (seq % 12 = ?2 OR seq * 7 % 12 = ?2 OR (seq % 3 = 0 AND seq * 5 % 12 = ?2))",
        )
        .bind(genre)
        .bind(i64::try_from(n).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    // People, and eight credits for each movie and show.
    let mut people = Vec::with_capacity(size.people);
    for n in 0..size.people {
        let id = Uuid::from_u128(0xbe00_0000_0000 + u128::try_from(n).unwrap());
        let (first, last) = (NOUNS[n % NOUNS.len()], ADJECTIVES[(n / NOUNS.len()) % ADJECTIVES.len()]);
        let name = format!("{first} {last}{}", n / (NOUNS.len() * ADJECTIVES.len()));
        sqlx::query(
            "INSERT INTO people (id, name, sort_name, language, seq)
             VALUES (?1, ?2, ?3, 'en', (SELECT coalesce(max(seq), 0) + 1 FROM people))",
        )
        .bind(id)
        .bind(&name)
        .bind(&name)
        .execute(&mut *tx)
        .await
        .unwrap();
        people.push(id);
    }
    let roots: Vec<(Uuid, i64)> = sqlx::query_as("SELECT id, seq FROM works WHERE parent_id IS NULL ORDER BY seq")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    for (work, seq) in roots {
        let seq = usize::try_from(seq).unwrap();
        for position in 0..8 {
            let person = people[(seq * 13 + position * 977) % people.len()];
            let role = if position < 6 { "actor" } else { "director" };
            let character = if position < 6 { format!("Role {position}") } else { String::new() };
            sqlx::query(
                "INSERT OR IGNORE INTO credits (work_id, person_id, role, character, position, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'provider')",
            )
            .bind(work)
            .bind(person)
            .bind(role)
            .bind(character)
            .bind(i64::try_from(position).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    tx.commit().await.unwrap();
}

/// Each profile's viewing: places to go on from, whole shows and movies
/// watched, and History's plays.
async fn viewing(lib: &Library, size: Size) {
    let profiles = [OWNER, OTHERS[0], OTHERS[1], OTHERS[2]];
    for (p, viewer) in profiles.iter().enumerate() {
        // Twenty movies and twenty episodes part watched.
        for n in 0..20 {
            for (list, step) in [(&lib.movies, 37 + p), (&lib.episodes, 211 + p)] {
                let (work, copy) = list[(n * step + p * 5) % list.len()];
                lib.clock.advance(Duration::from_secs(600));
                let played = PlayedTo {
                    profile: viewer.profile,
                    work,
                    copy,
                    edition_key: String::new(),
                    position: 900_000,
                    duration: Some(2_700_000),
                    credits: None,
                };
                lib.catalog.played_to(&played).await.unwrap();
            }
        }
        // Some shows' first seasons and some movies watched.
        let per_show = size.seasons * size.episodes;
        for show in (p..size.shows).step_by(25) {
            for (work, _) in &lib.episodes[show * per_show..show * per_show + size.episodes] {
                lib.clock.advance(Duration::from_secs(60));
                lib.catalog.mark_watched(viewer.profile, *work, catalog::Mark::Watched).await.unwrap();
            }
        }
        for (work, _) in lib.movies.iter().skip(p).step_by(15) {
            lib.clock.advance(Duration::from_secs(60));
            lib.catalog.mark_watched(viewer.profile, *work, catalog::Mark::Watched).await.unwrap();
        }
    }
    // History: each profile's plays, over the last year or so.
    let mut tx = lib.db.write().await.unwrap();
    let now = i64::try_from(NOW_SECS).unwrap() * 1000;
    for (p, viewer) in profiles.iter().enumerate() {
        for n in 0..size.history {
            let (list, library) = if n % 3 == 0 { (&lib.movies, lib.films) } else { (&lib.episodes, lib.tv) };
            let (work, copy) = list[(n * 101 + p * 17) % list.len()];
            let started = now - i64::try_from(n * 4 + p).unwrap() * 3_600_000;
            let id = Uuid::from_u128((u128::try_from(p).unwrap() << 64) + u128::try_from(n).unwrap() + 1);
            sqlx::query(
                "INSERT INTO history (id, profile_id, work_id, copy_id, started, played, position, finished,
                     library_id, duration, ended, updated)
                 VALUES (?1, ?2, ?3, ?4, ?5, 2400000, 2400000, ?6, ?7, 2700000, ?8, ?8)",
            )
            .bind(id)
            .bind(viewer.profile)
            .bind(work)
            .bind(copy)
            .bind(started)
            .bind(n % 4 != 0)
            .bind(library)
            .bind(started + 2_400_000)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    tx.commit().await.unwrap();
}

/// The clock's time, in milliseconds since 1970: on from [`NOW_SECS`] by
/// the minutes the library's making moved it.
fn now_ms(context: &Context) -> i64 {
    let since = context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

fn xmltv_time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap().strftime("%Y%m%d%H%M%S +0000").to_string()
}

/// A provider's lineup and guide, served on this computer.
async fn serve_live(size: Size, now: i64) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let groups = ["News", "Sports", "Movies", "Kids", "Music", "Documentary", "Entertainment", "Local"];
    let mut playlist = format!("#EXTM3U url-tvg=\"{base}/guide.xml\"\n");
    let mut xml = String::from("<?xml version=\"1.0\"?><tv>");
    for c in 0..size.channels {
        let group = groups[c % groups.len()];
        let name = format!("{} {}", NOUNS[c % NOUNS.len()], c);
        let _ = writeln!(playlist, "#EXTINF:-1 tvg-id=\"ch{c}\" group-title=\"{group}\",{name}\n{base}/s/{c}.ts");
        let _ = write!(xml, "<channel id=\"ch{c}\"><display-name>{name}</display-name></channel>");
    }
    let hour = 3_600_000;
    let start = (now / hour - 1) * hour;
    for c in 0..size.channels {
        for p in 0..size.programs {
            let at = start + i64::try_from(p).unwrap() * hour;
            let title = title(c * 7 + p);
            let _ = write!(
                xml,
                "<programme start=\"{}\" stop=\"{}\" channel=\"ch{c}\"><title>{title}</title>\
                 <desc>What happens in {title}.</desc><category>{}</category></programme>",
                xmltv_time(at),
                xmltv_time(at + hour),
                GENRES[(c + p) % GENRES.len()],
            );
        }
    }
    xml.push_str("</tv>");
    let app = Router::new()
        .route("/list.m3u", get(move || std::future::ready(playlist.clone())))
        .route("/guide.xml", get(move || std::future::ready(xml.clone())));
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

/// The server's API over the database at `dir`, with Live TV.
async fn api(dir: &Path, context: &Context) -> (db::Db, Api, live::Live, integrations::Connections) {
    let db = db::Db::open(&dir.join("bosh.db")).await.unwrap();
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let live = live::Live::new(context.clone(), db.clone(), connections.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let machine = playback::Machine::new(playback.clone(), dir.to_path_buf());
    let api = Api::new(context.clone(), db.clone(), accounts, catalog, connections.clone(), jobs, Arc::new(As))
        .with_live(live.clone())
        .with_playback(playback)
        .with_machine(machine);
    (db, api, live, connections)
}

/// Live TV's provider, its channels and two days of guide.
async fn live_tv(dir: &Path, context: &Context, size: Size) {
    let base = serve_live(size, now_ms(context)).await;
    let (db, _, live, connections) = api(dir, context).await;
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let info =
        connections.store().create(m3u.as_ref(), "IPTV", &[integrations::Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    for guide in live.all_guides().await.unwrap() {
        live.refresh_guide(guide).await.unwrap();
    }
    db.close().await;
}

/// One call: what it's called, who asks, how.
struct Call {
    name: String,
    who: usize,
    method: Method,
    uri: String,
    body: Option<Value>,
}

impl Call {
    fn get(name: &str, uri: String) -> Self {
        Self { name: name.into(), who: 0, method: Method::GET, uri, body: None }
    }

    fn by(mut self, who: usize) -> Self {
        self.who = who;
        self
    }
}

async fn send(api: &Router, call: &Call) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .method(call.method.clone())
        .uri(&call.uri)
        .header("x-requested-with", "web")
        .header("x-as", call.who.to_string());
    let (request, body) = match &call.body {
        Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
        None => (request, Body::empty()),
    };
    let response = api.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status();
    (status, response.into_body().collect().await.unwrap().to_bytes().to_vec())
}

async fn ok(api: &Router, call: &Call) -> Value {
    let (status, body) = send(api, call).await;
    assert!(status.is_success(), "{} {}: {status} {}", call.method, call.uri, String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

/// My List, collections on Home, and a smart collection.
async fn lists(dir: &Path, lib: &Library) {
    let (db, api, _, _) = api(dir, &lib.context).await;
    let api = api.router();
    for (p, who) in [0, 1, 2, 3].into_iter().enumerate() {
        for n in 0..40 {
            let (work, _) = lib.movies[(n * 53 + p * 11) % lib.movies.len()];
            lib.clock.advance(Duration::from_secs(60));
            let call = Call {
                method: Method::PUT,
                body: Some(json!({ "listed": true })),
                ..Call::get("list", format!("/api/v1/works/{work}/my-list")).by(who)
            };
            ok(&api, &call).await;
        }
    }
    let hand: Vec<Uuid> = lib.movies.iter().step_by(32).take(60).map(|(w, _)| *w).collect();
    let made = [
        json!({ "title": "Staff Picks", "works": hand, "on_home": true }),
        json!({ "title": "Top Dramas", "on_home": true, "rule": { "version": 1, "kind": "movie",
            "match": { "all": [ { "field": "genre", "op": "is", "values": ["Drama"] } ] },
            "sort": { "by": "audience_rating", "descending": true }, "limit": 50 } }),
        json!({ "title": "Nineties", "on_home": true, "rule": { "version": 1, "kind": "movie",
            "match": { "all": [ { "field": "year", "op": "between", "values": [1990, 1999] } ] },
            "sort": { "by": "released", "descending": true } } }),
    ];
    for body in made {
        let call = Call {
            method: Method::POST,
            body: Some(body),
            ..Call::get("collection", format!("/api/v1/libraries/{}/collections", lib.films))
        };
        ok(&api, &call).await;
    }
    // The longest lists there are: every film, a playlist chosen by hand, and every episode.
    let everything =
        |kind: &str| json!({ "version": 1, "kind": kind, "match": { "all": [] }, "sort": { "by": "title" } });
    let hand: Vec<Uuid> = lib.movies.iter().take(1000).map(|(w, _)| *w).collect();
    for (uri, body) in [
        (
            format!("/api/v1/libraries/{}/collections", lib.films),
            json!({ "title": "Every Film", "rule": everything("movie") }),
        ),
        ("/api/v1/playlists".into(), json!({ "title": "By Hand", "works": hand })),
        ("/api/v1/playlists".into(), json!({ "title": "Every Episode", "rule": everything("episode") })),
    ] {
        ok(&api, &Call { method: Method::POST, body: Some(body), ..Call::get("long list", uri) }).await;
    }
    many_playlists(&api, lib).await;
    db.close().await;
}

/// Three hundred playlists of one profile: most chosen by hand, from none to
/// a thousand titles each, films and episodes; one in ten smart, long and
/// short.
async fn many_playlists(api: &Router, lib: &Library) {
    let titles: Vec<Uuid> = lib.movies.iter().chain(&lib.episodes).map(|(w, _)| *w).collect();
    for n in 0..300 {
        let title = format!("List {n}");
        let body = if n % 10 == 9 {
            let kind = if n % 20 == 9 { "movie" } else { "episode" };
            let mut rule = json!({ "version": 1, "kind": kind, "sort": { "by": "title" },
                "match": { "all": [ { "field": "year", "op": "between", "values": [1960 + n / 10, 2026] } ] } });
            if n % 30 != 9 {
                rule["limit"] = json!(50);
            }
            json!({ "title": title, "rule": rule })
        } else {
            let most = [0, 8, 25, 60, 200, 1000][n % 6];
            let works: Vec<Uuid> = (0..most).map(|at| titles[(n * 997 + at * 31) % titles.len()]).collect();
            json!({ "title": title, "works": works })
        };
        let call = Call::get("playlist", "/api/v1/playlists".into()).by(1);
        ok(api, &Call { method: Method::POST, body: Some(body), ..call }).await;
    }
}

/// The calls timed: what the web client asks for on each main page.
async fn calls(api: &Router, lib: &Library) -> Vec<Call> {
    let read = lib.db.read();
    let movie: Uuid = sqlx::query_scalar(
        "SELECT id FROM works WHERE kind = 'movie' ORDER BY seq
         LIMIT 1 OFFSET (SELECT count(*) / 2 FROM works WHERE kind = 'movie')",
    )
    .fetch_one(read)
    .await
    .unwrap();
    let show: Uuid = sqlx::query_scalar(
        "SELECT id FROM works WHERE kind = 'show' ORDER BY seq
         LIMIT 1 OFFSET (SELECT count(*) / 2 FROM works WHERE kind = 'show')",
    )
    .fetch_one(read)
    .await
    .unwrap();
    let episode: Uuid = sqlx::query_scalar(
        "SELECT id FROM works WHERE kind = 'episode' AND root_id = ?1 ORDER BY date LIMIT 1 OFFSET 5",
    )
    .bind(show)
    .fetch_one(read)
    .await
    .unwrap();
    let person: Uuid = sqlx::query_scalar("SELECT person_id FROM credits WHERE work_id = ?1 LIMIT 1")
        .bind(movie)
        .fetch_one(read)
        .await
        .unwrap();
    let pinned = ok(api, &Call::get("collections", format!("/api/v1/libraries/{}/collections", lib.films))).await;
    let playlists = ok(api, &Call::get("playlists", "/api/v1/playlists".into())).await;
    let id_of = |lists: &Value, title: &str| {
        let mut lists = lists["items"].as_array().unwrap().iter();
        lists.find(|c| c["title"] == title).map(|c| c["id"].as_str().unwrap().to_owned()).unwrap()
    };
    let picks = id_of(&pinned, "Top Dramas");
    let hour = 3_600_000;
    let from = now_ms(&lib.context) / hour * hour;
    let to = from + 3 * hour;
    let (films, tv) = (lib.films, lib.tv);
    let by_rating = json!({ "rule": { "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["the"] } ] },
        "sort": { "by": "audience_rating", "descending": true } }, "library": films });
    let shows_rule = |field: &str, sort: &str| {
        json!({ "rule": { "version": 1, "kind": "show",
            "match": { "all": [ { "field": field, "op": "is", "values": ["in_progress"] } ] },
            "sort": { "by": sort, "descending": true } }, "library": tv })
    };
    let copies_rule = |kind: &str, library: Uuid| {
        json!({ "rule": { "version": 1, "kind": kind,
            "match": { "all": [ { "field": "resolution", "op": "is_not", "values": ["4k"] },
                                { "field": "hdr", "op": "is", "values": [false] },
                                { "field": "audio_language", "op": "is_not", "values": ["fra"] } ] } },
            "library": library })
    };
    let latest_rule = json!({ "rule": { "version": 1, "kind": "show",
        "match": { "all": [ { "field": "latest_episode", "op": "not_in_last", "values": [1], "unit": "years" } ] },
        "sort": { "by": "latest_episode", "descending": true } }, "library": tv });
    // A playlist's: it looks everywhere but for the library it names.
    let in_library = json!({ "rule": { "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "library", "op": "is", "values": [films] },
                            { "field": "title", "op": "contains", "values": ["the"] } ] },
        "sort": { "by": "audience_rating", "descending": true } } });
    vec![
        Call::get("Home", "/api/v1/home".into()),
        Call::get("Home (another profile)", "/api/v1/home".into()).by(1),
        Call::get("Libraries", "/api/v1/libraries".into()),
        Call::get("Library home: movies", format!("/api/v1/libraries/{films}/home")),
        Call::get("Library home: family", format!("/api/v1/libraries/{}/home", lib.family)),
        Call::get("Library home: shows", format!("/api/v1/libraries/{tv}/home")),
        Call::get("Browse movies", format!("/api/v1/libraries/{films}/works?limit=60")),
        Call::get("Browse shows", format!("/api/v1/libraries/{tv}/works?limit=60")),
        Call::get("Browse shows: latest episode", format!("/api/v1/libraries/{tv}/works?limit=60&sort=latest_episode")),
        Call::get("Browse shows: released", format!("/api/v1/libraries/{tv}/works?limit=60&sort=released")),
        Call::get("Browse movies: genre", format!("/api/v1/libraries/{films}/works?limit=60&genre=Drama")),
        Call::get("Browse movies: not started", format!("/api/v1/libraries/{films}/works?limit=60&watch=not_started")),
        Call::get("Browse shows: started", format!("/api/v1/libraries/{tv}/works?limit=60&watch=started")),
        Call::get("Browse shows: watched", format!("/api/v1/libraries/{tv}/works?limit=60&watch=watched")),
        Call::get("Browse movies: available", format!("/api/v1/libraries/{films}/works?limit=60&available=true")),
        Call::get("Genres", format!("/api/v1/libraries/{films}/genres")),
        Call {
            method: Method::POST,
            body: Some(by_rating),
            ..Call::get("Sort by rating (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(shows_rule("watch_state", "last_watched")),
            ..Call::get("Shows in progress, last watched (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(shows_rule("watch_state", "times_watched")),
            ..Call::get("Shows in progress, times watched (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(copies_rule("movie", films)),
            ..Call::get("Movies by what their files aren't (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(copies_rule("show", tv)),
            ..Call::get("Shows by what their files aren't (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(latest_rule),
            ..Call::get("Shows by their latest episode (rule)", "/api/v1/rules/count".into())
        },
        Call {
            method: Method::POST,
            body: Some(in_library),
            ..Call::get("Movies in a library (rule)", "/api/v1/rules/count".into())
        },
        Call::get("Collection's works", format!("/api/v1/collections/{picks}/works")),
        Call::get("Collection: 50 films", format!("/api/v1/collections/{picks}")),
        Call::get("Collection: every film", format!("/api/v1/collections/{}", id_of(&pinned, "Every Film"))),
        Call::get("Playlists: 300", "/api/v1/playlists".into()).by(1),
        Call::get("Playlist: by hand", format!("/api/v1/playlists/{}", id_of(&playlists, "By Hand"))),
        Call::get("Playlist: every episode", format!("/api/v1/playlists/{}", id_of(&playlists, "Every Episode"))),
        Call::get("Movie details", format!("/api/v1/works/{movie}")),
        Call::get("Show details", format!("/api/v1/shows/{show}")),
        Call::get("Season", format!("/api/v1/shows/{show}/seasons/2")),
        Call::get("Episode details", format!("/api/v1/works/{episode}")),
        Call::get("Person", format!("/api/v1/people/{person}")),
        Call::get("Search: common word", "/api/v1/search?q=the".into()),
        Call::get("Search: a title", "/api/v1/search?q=silent%20river".into()),
        Call::get("Search: nothing", "/api/v1/search?q=zzyzx".into()),
        Call::get("My List", "/api/v1/my-list".into()),
        Call::get("My List (another profile)", "/api/v1/my-list".into()).by(1),
        Call::get("Activity: history", "/api/v1/activity/history".into()),
        Call::get("Activity: dashboard", "/api/v1/activity/dashboard".into()),
        Call::get("Live: channels", "/api/v1/live/channels?limit=60".into()),
        Call::get("Live: guide", format!("/api/v1/live/guide?from={from}&to={to}&limit=40")),
        Call::get("Live: guide, a group", format!("/api/v1/live/guide?from={from}&to={to}&limit=40&q=news")),
        Call::get("Live: watched most", format!("/api/v1/live/guide?from={from}&to={to}&limit=12&watched_most=true")),
        Call::get("Live: lineup", "/api/v1/live/lineup?limit=60".into()),
    ]
}

/// Each call's median and 90th percentile, in milliseconds, and its answer.
async fn time(api: &Router, calls: &[Call], runs: usize) -> Vec<(f64, f64, Vec<u8>)> {
    let mut timed = Vec::new();
    for call in calls {
        let (status, body) = send(api, call).await;
        assert!(status.is_success(), "{} {}: {status} {}", call.method, call.uri, String::from_utf8_lossy(&body));
        let mut took = Vec::with_capacity(runs);
        for _ in 0..runs {
            let start = Instant::now();
            send(api, call).await;
            took.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        took.sort_by(f64::total_cmp);
        let at = |q: f64| took[((took.len() - 1) as f64 * q).round() as usize];
        timed.push((at(0.5), at(0.9), body));
    }
    timed
}

/// Every movie's and show's poster chosen and not fetched yet, as after a
/// first match: what fetching pictures reads first. Taken away again with
/// `keep` false, so the pages are timed without them.
async fn posters(lib: &Library, keep: bool) {
    let mut tx = lib.db.write().await.unwrap();
    if !keep {
        sqlx::query("DELETE FROM artwork WHERE url LIKE 'https://image.tmdb.org/t/p/w780/%'")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        return;
    }
    sqlx::query(
        "INSERT INTO artwork (id, work_id, kind, source, url, rank, chosen, fetch_tier)
         SELECT randomblob(16), id, 'poster', 'provider', 'https://image.tmdb.org/t/p/w780/' || hex(id) || '.jpg', 0, 1, 0
         FROM works WHERE parent_id IS NULL",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// The median and 90th percentile, in milliseconds, of reading the first
/// page of pictures to fetch: those Home and grids show first, and the
/// rest in order.
async fn fetch_reads(catalog: &Catalog, runs: usize) -> [(f64, f64); 2] {
    let mut shown = Vec::new();
    let mut rest = Vec::new();
    for _ in 0..runs {
        let started = Instant::now();
        assert!(!catalog.artwork_shown_first_past(&[], &[], 32).await.unwrap().is_empty());
        shown.push(started.elapsed().as_secs_f64() * 1000.0);
        let started = Instant::now();
        assert!(!catalog.artwork_to_fetch_past(&[], &[], 32).await.unwrap().is_empty());
        rest.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    [shown, rest].map(|mut times| {
        times.sort_by(f64::total_cmp);
        (times[times.len() / 2], times[(times.len() * 9 / 10).min(times.len() - 1)])
    })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a benchmark: run alone, in a release build (see the module's comment)"]
async fn main_pages_with_and_without_statistics() {
    let size = Size::scaled();
    let runs: usize = std::env::var("BOSH_BENCH_RUNS").ok().and_then(|s| s.parse().ok()).unwrap_or(25).max(1);
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let mut lib = libraries(dir.path()).await;
    titles(&mut lib, size).await;
    metadata(&lib, size).await;
    viewing(&lib, size).await;
    lists(dir.path(), &lib).await;
    live_tv(dir.path(), &lib.context, size).await;
    let counts: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, count(*) FROM works GROUP BY kind UNION ALL SELECT 'history', count(*) FROM history
         UNION ALL SELECT 'credits', count(*) FROM credits UNION ALL SELECT 'live_programs', count(*) FROM live_programs
         UNION ALL SELECT 'live_channels', count(*) FROM live_channels",
    )
    .fetch_all(lib.db.read())
    .await
    .unwrap();
    println!("Made in {:.0} s: {counts:?}", started.elapsed().as_secs_f64());
    // The shows' watch states, as the upkeep keeps them a minute after
    // start (catalog.md#a-shows-watch-state): no profile here has limits.
    let keeping = Instant::now();
    let kept = lib.catalog.keep_all_watch_states(&catalog::SeesEverything, false, None, &|| false).await.unwrap();
    println!("Watch states of {} shows kept in {:.0} ms", kept.shows, keeping.elapsed().as_secs_f64() * 1000.0);
    lib.db.close().await;
    if let Ok(keep) = std::env::var("BOSH_BENCH_KEEP") {
        let (db, _, _, _) = api(dir.path(), &lib.context).await;
        let _ = std::fs::remove_file(&keep);
        db.copy_to(Path::new(&keep)).await.unwrap();
        db.close().await;
    }

    // Without statistics, as every database had before they were gathered.
    let (db, api_before, _, _) = api(dir.path(), &lib.context).await;
    let api_before = api_before.router();
    let stats: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE name = 'sqlite_stat1'")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(stats, 0, "nothing has gathered statistics yet");
    let lib = Library { db: db.clone(), ..lib };
    let calls = calls(&api_before, &lib).await;
    let before = time(&api_before, &calls, runs).await;
    posters(&lib, true).await;
    let reads = fetch_reads(&Catalog::new(lib.context.clone(), db.clone()), runs).await;
    posters(&lib, false).await;
    let gathering = Instant::now();
    let tables = if std::env::var_os("BOSH_BENCH_FULL_ANALYZE").is_some() {
        // Every row of every index read, for comparison.
        let mut tx = db.write().await.unwrap();
        sqlx::query("ANALYZE").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        vec!["all".to_owned()]
    } else {
        db.gather_statistics().await.unwrap()
    };
    let gathered = gathering.elapsed();
    db.close().await;

    // With them, on connections opened since.
    let (db, api_after, _, _) = api(dir.path(), &lib.context).await;
    let api_after = api_after.router();
    let after = time(&api_after, &calls, runs).await;
    db.close().await;

    let mut table = format!(
        "Statistics of {} tables gathered in {:.0} ms\n\n| Call | Without (median / p90 ms) | With (median / p90 ms) |\n|---|---|---|\n",
        tables.len(),
        gathered.as_secs_f64() * 1000.0
    );
    let mut differ = Vec::new();
    for ((call, (b50, b90, b_body)), (a50, a90, a_body)) in calls.iter().zip(&before).zip(&after) {
        let _ = writeln!(table, "| {} | {b50:.1} / {b90:.1} | {a50:.1} / {a90:.1} |", call.name);
        if b_body != a_body {
            differ.push(call.name.clone());
        }
    }
    // Timed without statistics only, every top-level work's poster waiting.
    let names = ["Pictures to fetch: Home's and grids' posters first", "Pictures to fetch: the rest"];
    for (name, (b50, b90)) in names.iter().zip(reads) {
        let _ = writeln!(table, "| {name} | {b50:.1} / {b90:.1} | — |");
    }
    println!("{table}");
    println!("Answers that differ with statistics: {differ:?}");
    if let Ok(keep) = std::env::var("BOSH_BENCH_ANSWERS") {
        // Each call's answer, to compare with another build's.
        std::fs::create_dir_all(&keep).unwrap();
        for (call, (_, _, body)) in calls.iter().zip(&after) {
            let name: String = call.name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            std::fs::write(Path::new(&keep).join(format!("{name}.json")), body).unwrap();
        }
    }
}

mod collections;
mod details;
mod home;
mod playlist_reads;
