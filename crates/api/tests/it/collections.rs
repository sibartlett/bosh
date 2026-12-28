//! Collections, rules and playlists through the API
//! (catalog.md#collections-and-playlists): administrators make and pin a
//! collection that watchers read, a refused rule says where it's wrong,
//! and playlists are their profile's alone.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{Access, EpisodeGuess, FileFacts, Guess, Mark, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };

/// Signed in as the profile the request's `x-as` header names.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kid") => Some(KID),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    catalog: catalog::Catalog,
    clock: Arc<ManualClock>,
    blobs: metadata::Blobs,
    api: Served,
}

const TITLES: [&str; 3] = ["Heat (1995)", "Alien (1979)", "Arrival (2016)"];

/// A movie library with Heat, Alien and Arrival, and Sam's household.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    for title in TITLES {
        std::fs::write(media.path().join(format!("{title}.mkv")), title.as_bytes()).unwrap();
    }
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = library.locations[0].id;
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone()).scan(location, || false).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KID, "Kid", 3, 0)] {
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
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts::Accounts::new(context.clone(), db.clone()),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(As),
    );
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let api = api.with_blobs(blobs.clone());
    Server { _dir: dir, _media: media, db, catalog, clock, blobs, api: api.into() }
}

impl Server {
    async fn send(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn ok(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(who, method, uri, body).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn work(&self, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE title = ?1").bind(title).fetch_one(self.db.read()).await.unwrap()
    }

    async fn library(&self) -> Uuid {
        self.catalog.libraries().await.unwrap()[0].id
    }

    async fn vault(&self, library: Uuid, folder: &tempfile::TempDir) -> Uuid {
        let connection = self.catalog.library(library).await.unwrap().unwrap().locations[0].connection;
        let vault = NewLibrary {
            name: "Vault".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: folder.path().to_str().unwrap().to_owned() }],
        };
        self.catalog.add_library(vault).await.unwrap().library.id
    }

    fn titles(page: &Value) -> Vec<String> {
        page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
    }
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, _| image::Rgb([(x % 256) as u8, 40, 90]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&picture).unwrap();
    out
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn administrators_make_collections_and_everyone_sees_them() {
    let s = server().await;
    let library = s.library().await;
    let (heat, alien) = (s.work("Heat").await, s.work("Alien").await);
    let uri = format!("/api/v1/libraries/{library}/collections");

    // The built-in ones are there from the start, for administrators.
    let listed = s.ok("owner", Method::GET, &uri, None).await;
    let builtins: Vec<&str> =
        listed["items"].as_array().unwrap().iter().filter_map(|c| c["made"]["builtin"].as_str()).collect();
    assert_eq!(builtins.len(), 4, "{listed}");
    assert!(listed.get("categories").is_none(), "{listed}");

    // Only administrators make one.
    let new = json!({ "title": "Late Night", "works": [alien, heat], "on_home": true });
    assert_eq!(s.send("sam", Method::POST, &uri, Some(new.clone())).await.status(), StatusCode::FORBIDDEN);
    let response = s.send("owner", Method::POST, &uri, Some(new)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let made = json(response).await;
    assert_eq!(made["count"], 2);
    assert_eq!(made["made"]["kind"], "manual");
    let id = made["id"].as_str().unwrap().to_owned();

    // A watcher reads it, without how it's made, and its works in order.
    let seen = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(seen["title"], "Late Night");
    assert!(seen.get("made").is_none());
    let works = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}/works"), None).await;
    assert_eq!(Server::titles(&works), ["Alien", "Heat"]);
    let moved = s
        .send(
            "owner",
            Method::PUT,
            &format!("/api/v1/collections/{id}/works/{heat}/position"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(moved.status(), StatusCode::NO_CONTENT);
    let works = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}/works"), None).await;
    assert_eq!(Server::titles(&works), ["Heat", "Alien"]);
    let shelf = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}/collections"), None).await;
    assert_eq!(shelf.as_array().unwrap().len(), 1);

    // On Home, after the built-in Recently Added's row for the library.
    let home = s.ok("sam", Method::GET, "/api/v1/home", None).await;
    let kinds: Vec<&str> = home["rows"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["recently_added", "collection"], "{home}");
    assert_eq!(home["rows"][1]["title"], "Late Night");
    let rows = s.ok("owner", Method::GET, "/api/v1/rows/home", None).await;
    let order: Vec<String> =
        rows["items"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_owned()).collect();
    // Recently Added, Top Unwatched (empty, so not on Home) and the new collection.
    assert_eq!(order.len(), 3);
    assert_eq!(order[2], id);
    let reversed = json!({ "collections": [order[2], order[0], order[1]] });
    let rows = s.ok("owner", Method::PUT, "/api/v1/rows/home", Some(reversed)).await;
    assert_eq!(rows["items"][0]["id"], id);
    let home = s.ok("sam", Method::GET, "/api/v1/home", None).await;
    assert_eq!(home["rows"][0]["kind"], "collection");

    // The library's home: its pinned rows.
    let here = s.ok("sam", Method::GET, &format!("/api/v1/libraries/{library}/home"), None).await;
    let titles: Vec<&str> = here["rows"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"Recently Added"), "{here}");

    // Deleted, it's gone for everyone; its works stay.
    let gone = s.send("owner", Method::DELETE, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    let missing = s.send("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

/// A library's home lists its collections in the order they're put there,
/// each with its own works in its own order, a work in several shown in each.
#[tokio::test]
async fn a_librarys_home_shows_each_collection_whole_and_in_order() {
    let s = server().await;
    let library = s.library().await;
    let (heat, alien) = (s.work("Heat").await, s.work("Alien").await);
    let mut made = Vec::new();
    for (title, works) in
        [("One", vec![alien, heat]), ("Two", vec![heat]), ("Three", vec![]), ("Four", vec![heat, alien])]
    {
        let new = json!({ "title": title, "works": works });
        let response =
            s.send("owner", Method::POST, &format!("/api/v1/libraries/{library}/collections"), Some(new)).await;
        made.push(json(response).await["id"].as_str().unwrap().to_owned());
    }
    made.reverse();
    let order = json!({ "collections": made });
    s.ok("owner", Method::PUT, &format!("/api/v1/libraries/{library}/rows"), Some(order)).await;
    let home = s.ok("sam", Method::GET, &format!("/api/v1/libraries/{library}/home"), None).await;
    let expected = [("Four", names(&["Heat", "Alien"])), ("Two", names(&["Heat"])), ("One", names(&["Alien", "Heat"]))];
    assert_eq!(rows(&home), expected, "{home}");
}

/// A home's rows: each one's name and its works' titles, in order.
fn rows(home: &Value) -> Vec<(&str, Vec<String>)> {
    let rows = home["rows"].as_array().unwrap().iter();
    rows.map(|row| (row["title"].as_str().unwrap(), Server::titles(row))).collect()
}

fn names(titles: &[&str]) -> Vec<String> {
    titles.iter().map(|&title| title.to_owned()).collect()
}

#[tokio::test]
async fn homes_rows_are_whole_in_order_and_one_for_each_name() {
    let s = server().await;
    let movies = s.library().await;
    let classics = s
        .catalog
        .add_library(NewLibrary {
            name: "Classics".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/classics".into() }],
        })
        .await
        .unwrap();
    for (n, title, year) in [(1, "Ran", 1985), (2, "Casablanca", 1942)] {
        let file = FileFacts {
            path: format!("/{title}.mkv"),
            size: n,
            modified: None,
            version: None,
            fingerprint: Some(vec![u8::try_from(n).unwrap()]),
        };
        let guess =
            Guess { kind: "movie", title: title.into(), year: Some(year), ids: vec![], edition: None, episode: None };
        s.catalog.add_copy(classics.locations[0].id, vec![NewPart { file, position: 0 }], &guess).await.unwrap();
    }
    let classics = classics.library.id;
    // Heat is for adults, everything else for anyone.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET min_age = CASE title WHEN 'Heat' THEN 17 ELSE 0 END")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    let (ran, casablanca) = (s.work("Ran").await, s.work("Casablanca").await);
    let by_year = json!({ "version": 1, "kind": "movie", "sort": { "by": "year", "descending": false },
        "match": { "all": [{ "field": "year", "op": "between", "values": [1900, 2100] }] } });
    let mut made = Vec::new();
    for (library, new) in [
        (movies, json!({ "title": "Late Night", "works": [alien, arrival, heat] })),
        (movies, json!({ "title": "Picks", "works": [heat, alien] })),
        (movies, json!({ "title": "By Year", "rule": by_year })),
        (movies, json!({ "title": "Heist", "works": [heat] })),
        (classics, json!({ "title": "Picks", "works": [ran, casablanca] })),
        (classics, json!({ "title": "By Year", "rule": by_year })),
    ] {
        let response =
            s.send("owner", Method::POST, &format!("/api/v1/libraries/{library}/collections"), Some(new)).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        made.push(json(response).await["id"].clone());
    }
    s.ok("owner", Method::PUT, "/api/v1/rows/home", Some(json!({ "collections": made }))).await;

    // Those of one name are one row, where the first is: one after the
    // other when made by hand, and merged when they share an order.
    let home = s.ok("sam", Method::GET, "/api/v1/home", None).await;
    assert_eq!(
        rows(&home),
        [
            ("Late Night", names(&["Alien", "Arrival", "Heat"])),
            ("Picks", names(&["Heat", "Alien", "Ran", "Casablanca"])),
            ("By Year", names(&["Casablanca", "Alien", "Ran", "Heat", "Arrival"])),
            ("Heist", names(&["Heat"])),
        ]
    );
    assert_eq!(home["rows"][0]["library"], json!(movies));
    assert_eq!(home["rows"][1]["library"], Value::Null, "it's of two libraries");

    // A limited profile's have only what it sees, and none is empty.
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "age": { "how": "age", "age": 12 } }))).await;
    let home = s.ok("kid", Method::GET, "/api/v1/home", None).await;
    assert_eq!(
        rows(&home),
        [
            ("Late Night", names(&["Alien", "Arrival"])),
            ("Picks", names(&["Alien", "Ran", "Casablanca"])),
            ("By Year", names(&["Casablanca", "Alien", "Ran", "Arrival"])),
        ]
    );
}

/// Severance's `number`, as its file in either of a household's TV
/// libraries names it.
fn severance(number: i64) -> Guess {
    let episode = EpisodeGuess {
        season: Some(1),
        numbers: vec![number],
        show_folder: "Severance".into(),
        folder: "Severance".into(),
        ..EpisodeGuess::default()
    };
    Guess {
        kind: "episode",
        title: "Severance".into(),
        year: None,
        // Its files name it alike, so it's one show in both libraries.
        ids: vec![("tmdb", "95396".into())],
        edition: None,
        episode: Some(episode),
    }
}

/// A rule about what's been watched judges a show by the episodes the
/// profile sees, in every library it sees (catalog.md#a-shows-watch-state),
/// wherever it's read: a collection's own page, its rows on its library's
/// home and on Home, a playlist, and the filter and the badge beside them.
#[tokio::test]
async fn a_rule_about_watching_judges_a_show_alike_wherever_its_read() {
    let s = server().await;
    // Severance's first two episodes in TV; those and its third in TV 4K.
    let (mut libraries, mut locations) = (Vec::new(), Vec::new());
    for (n, name, episodes) in [(1_u8, "TV", 1..=2), (2, "TV 4K", 1..=3)] {
        let library = s
            .catalog
            .add_library(NewLibrary {
                name: name.into(),
                kind: "shows".into(),
                language: "en".into(),
                country: "US".into(),
                locations: vec![NewLocation { connection: Uuid::from_u128(1), root: format!("/{name}") }],
            })
            .await
            .unwrap();
        for number in episodes {
            let file = FileFacts {
                path: format!("/Severance/S01E0{number}.mkv"),
                size: number,
                modified: None,
                version: None,
                fingerprint: Some(vec![n, u8::try_from(number).unwrap()]),
            };
            let part = vec![NewPart { file, position: 0 }];
            s.catalog.add_copy(library.locations[0].id, part, &severance(number)).await.unwrap();
        }
        libraries.push(library.library.id);
        locations.push(library.locations[0].id);
    }
    let (tv, tv_4k) = (libraries[0], libraries[1]);
    let show: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    let episodes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM works WHERE kind = 'episode' ORDER BY \"index\"")
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert_eq!(episodes.len(), 3, "the same episodes in both");
    // The third, only in TV 4K, is labeled to be hidden from Kid. Sam and
    // Kid have each watched the first two.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')")
        .bind(episodes[2])
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for viewer in [SAM, KID] {
        for episode in &episodes[..2] {
            s.catalog.mark_watched(viewer.profile, *episode, Mark::Watched).await.unwrap();
        }
        s.catalog.set_listed(viewer.profile, show, true).await.unwrap();
    }
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "hidden": ["Scary"] }))).await;
    // TV's drive is away: the show still plays, from TV 4K.
    s.catalog.set_reachable(locations[0], false).await.unwrap();

    // A collection of TV's for each state, on Home and on TV's home, and a
    // playlist of each profile's own.
    let states = [("Finished", "watched", "watched"), ("Part way", "in_progress", "started")];
    let rule = |state: &str| {
        json!({ "version": 1, "kind": "show",
            "match": { "all": [{ "field": "watch_state", "op": "is", "values": [state] }] } })
    };
    let mut collections = Vec::new();
    for (title, state, _) in states {
        let new = json!({ "title": title, "rule": rule(state), "on_home": true, "on_library_home": true });
        let response = s.send("owner", Method::POST, &format!("/api/v1/libraries/{tv}/collections"), Some(new)).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        collections.push(json(response).await["id"].as_str().unwrap().to_owned());
    }
    let mut playlists = Vec::new();
    for who in ["sam", "kid"] {
        for (title, state, _) in states {
            let new = json!({ "title": title, "rule": rule(state) });
            let response = s.send(who, Method::POST, "/api/v1/playlists", Some(new)).await;
            assert_eq!(response.status(), StatusCode::CREATED);
            playlists.push(json(response).await["id"].as_str().unwrap().to_owned());
        }
    }

    // Sam sees the third, not yet watched, so is part way through the
    // show, though not by TV's own episodes; Kid, who doesn't, is finished.
    // Hiding TV 4K from Home hides its rows there, and none of the show.
    let hidden: [&[Uuid]; 2] = [&[], &[tv_4k]];
    for hidden in hidden {
        for viewer in [SAM, KID] {
            s.catalog.set_hidden_libraries(viewer.profile, &Access::everything(), hidden).await.unwrap();
        }
        for (who, holds, left) in [("sam", 1, 1), ("kid", 0, 0)] {
            let home = s.ok(who, Method::GET, "/api/v1/home", None).await;
            let my_list = home["rows"].as_array().unwrap().iter().find(|r| r["kind"] == "my_list").unwrap();
            assert_eq!(my_list["items"][0]["left"], left, "My List's badge for {who}, with {hidden:?} hidden");
            let listing = s.ok(who, Method::GET, &format!("/api/v1/libraries/{tv}/works"), None).await;
            // What a card says of the show here, a card says anywhere.
            let card = |item: &Value| ["left", "copies", "available"].map(|said| item[said].clone());
            let listed = card(&listing["items"][0]);
            assert_eq!(listed[2], json!(true), "{listing}");
            assert_eq!(card(&my_list["items"][0]), listed, "My List's card for {who}, with {hidden:?} hidden");
            for (n, (title, _, filter)) in states.into_iter().enumerate() {
                let expected = if n == holds { names(&["Severance"]) } else { vec![] };
                let at = format!("{title} for {who}, with {hidden:?} hidden");
                let page = s.ok(who, Method::GET, &format!("/api/v1/libraries/{tv}/works?watch={filter}"), None).await;
                assert_eq!(Server::titles(&page), expected, "the filter: {at}");
                let page = format!("/api/v1/collections/{}/works", collections[n]);
                assert_eq!(Server::titles(&s.ok(who, Method::GET, &page, None).await), expected, "its page: {at}");
                let playlist = &playlists[n + if who == "sam" { 0 } else { states.len() }];
                let entries = s.ok(who, Method::GET, &format!("/api/v1/playlists/{playlist}/entries"), None).await;
                assert_eq!(entries["items"].as_array().unwrap().len(), expected.len(), "a playlist: {at}");
                for uri in ["/api/v1/home".to_owned(), format!("/api/v1/libraries/{tv}/home")] {
                    let home = s.ok(who, Method::GET, &uri, None).await;
                    let row = home["rows"].as_array().unwrap().iter().find(|r| r["title"] == title);
                    assert_eq!(row.map(Server::titles).unwrap_or_default(), expected, "its row in {uri}: {at}");
                    if let Some(row) = row {
                        assert_eq!(row["items"][0]["id"], json!(show));
                        assert_eq!(row["items"][0]["left"], left, "its badge in {uri}: {at}");
                        assert_eq!(card(&row["items"][0]), listed, "its card in {uri}: {at}");
                    }
                }
            }
        }
    }
}

/// A change whose row is taken by another made at the same moment is
/// refused, and saves nothing: not the name sent along either.
#[tokio::test]
async fn a_change_refused_for_full_rows_saves_nothing() {
    let s = server().await;
    let library = s.library().await;
    let mut made = Vec::new();
    for n in 0..=catalog::ROWS_AT_MOST {
        let new = catalog::NewCollection {
            library,
            title: format!("Before {n}"),
            summary: None,
            rule: None,
            works: Vec::new(),
            builtin: None,
            kept_by: None,
        };
        made.push(s.catalog.add_collection(new).await.unwrap().id);
    }
    // One more fits on Home, and another change is putting its own there:
    // written, not yet committed.
    let (rows, rest) = made.split_at(catalog::ROWS_AT_MOST - 1);
    assert!(s.catalog.set_rows(catalog::RowPlace::Home, rows).await.unwrap());
    let mut other = s.db.write().await.unwrap();
    sqlx::query("UPDATE collections SET home_position = 1000 WHERE id = ?1")
        .bind(rest[0])
        .execute(&mut *other)
        .await
        .unwrap();
    let uri = format!("/api/v1/collections/{}", rest[1]);
    let change = json!({ "title": "After", "summary": "New", "on_library_home": true, "on_home": true });
    let (refused, ()) = tokio::join!(s.send("owner", Method::PATCH, &uri, Some(change)), async {
        // By now the change has read all it reads before it writes.
        for _ in 0..5 {
            s.ok("owner", Method::GET, "/api/v1/rows/home", None).await;
        }
        other.commit().await.unwrap();
    });
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = json(refused).await;
    assert!(refused["details"]["fields"]["on_home"].is_string(), "{refused}");
    let now = s.ok("owner", Method::GET, &uri, None).await;
    assert_eq!(now["title"], format!("Before {}", catalog::ROWS_AT_MOST), "{now}");
    assert_eq!((&now["summary"], &now["made"]["library_row"]), (&Value::Null, &Value::Null), "{now}");

    // Nor is a new one made.
    let uri = format!("/api/v1/libraries/{library}/collections");
    let new = json!({ "title": "Another", "on_library_home": true, "on_home": true });
    let refused = s.send("owner", Method::POST, &uri, Some(new)).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let listed = s.ok("owner", Method::GET, &format!("{uri}?limit=200"), None).await;
    assert!(!Server::titles(&listed).contains(&"Another".to_owned()));
}

#[tokio::test]
async fn a_refused_rule_says_where_it_is_wrong() {
    let s = server().await;
    let library = s.library().await;
    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] },
                            { "any": [ { "field": "colour", "op": "is", "values": ["red"] } ] } ] } });
    let response =
        s.send("owner", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule, "library": library }))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = json(response).await;
    assert_eq!(refused["details"]["condition"], json!([1, 0]));
    assert_eq!(refused["details"]["part"], "field");

    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] } ] },
        "sort": { "by": "title" } });
    let counted = s.ok("sam", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule.clone() }))).await;
    assert_eq!(counted["total"], 3);
    assert_eq!(Server::titles(&counted), ["Alien", "Arrival", "Heat"]);
    // Another profile, or a library's rule, is for administrators.
    let response =
        s.send("sam", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule, "library": library }))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // A profile that doesn't see labels can't use them.
    let labelled = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "label", "op": "is", "values": ["Kids"] } ] } });
    let response =
        s.send("kid", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Mine", "rule": labelled }))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(response).await["details"]["condition"], json!([0]));
}

/// A playlist's rule can name libraries, those its profile sees alone: one
/// hidden from it is answered as one that isn't here, when it's saved,
/// counted and listed.
#[tokio::test]
async fn a_playlists_rule_names_only_libraries_its_profile_sees() {
    let s = server().await;
    let library = s.library().await;
    let folder = tempfile::tempdir().unwrap();
    let vault = s.vault(library, &folder).await;
    // Heat is in both.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         SELECT ?1, id, id, 'movie', 1, 1, 0 FROM works WHERE title = 'Heat'",
    )
    .bind(vault)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let rule = |op: &str, library: Uuid| {
        json!({ "version": 1, "kind": "movie",
            "match": { "all": [ { "field": "library", "op": op, "values": [library] } ] } })
    };
    let count = async |who: &str, rule: Value| {
        let response = s.send(who, Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule }))).await;
        let status = response.status();
        let mut body = json(response).await;
        body.as_object_mut().unwrap().remove("request_id");
        (status, body)
    };
    let made = s
        .send("kid", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Vault", "rule": rule("is", vault) })))
        .await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let made = json(made).await;
    assert_eq!(made["count"], 1);
    let entries = format!("/api/v1/playlists/{}/entries", made["id"].as_str().unwrap());
    assert_eq!(s.ok("kid", Method::GET, &entries, None).await["items"].as_array().unwrap().len(), 1);
    assert_eq!(Server::titles(&count("kid", rule("is_not", vault)).await.1), ["Alien", "Arrival"]);

    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "libraries": [library] }))).await;
    // What was made of it holds nothing, and it can't be named again.
    assert_eq!(s.ok("kid", Method::GET, &entries, None).await["items"], json!([]));
    let hidden = count("kid", rule("is", vault)).await;
    let gone = count("kid", rule("is", Uuid::from_u128(99))).await;
    assert_eq!(hidden, gone);
    assert_eq!(hidden.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        (&hidden.1["message"], &hidden.1["details"]["condition"]),
        (&json!("That library isn't here."), &json!([0]))
    );
    assert_eq!(count("kid", rule("is_not", vault)).await, gone, "nor by what isn't in it");
    assert_eq!(count("sam", rule("is", vault)).await.1["total"], 1);
    assert_eq!(count("kid", rule("is", library)).await.1["total"], 3);

    // A collection is one library's, so its rule can't name any.
    let uri = format!("/api/v1/libraries/{library}/collections");
    let new = json!({ "title": "Films", "rule": rule("is", library) });
    let refused = s.send("owner", Method::POST, &uri, Some(new)).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["details"]["part"], "field");
}

#[tokio::test]
async fn playlists_are_their_profiles_own() {
    let s = server().await;
    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    let response = s
        .send("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Sunday", "works": [heat, alien] })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let made = json(response).await;
    assert_eq!(made["count"], 2);
    let id = made["id"].as_str().unwrap().to_owned();
    // The same name again is refused, on its field.
    let again = s.send("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "sunday" }))).await;
    assert_eq!(again.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let added = s
        .ok(
            "sam",
            Method::POST,
            &format!("/api/v1/playlists/{id}/entries"),
            Some(json!({ "works": [arrival], "at": 0 })),
        )
        .await;
    let arrival_entry = added["items"][0]["id"].as_str().unwrap().to_owned();
    let entries = s.ok("sam", Method::GET, &format!("/api/v1/playlists/{id}/entries"), None).await;
    let titles: Vec<&str> =
        entries["items"].as_array().unwrap().iter().map(|e| e["work"]["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Arrival", "Heat", "Alien"]);
    let moved = s
        .send(
            "sam",
            Method::PUT,
            &format!("/api/v1/playlists/{id}/entries/{arrival_entry}/position"),
            Some(json!({ "index": 9 })),
        )
        .await;
    assert_eq!(moved.status(), StatusCode::NO_CONTENT);
    let entries = s.ok("sam", Method::GET, &format!("/api/v1/playlists/{id}/entries"), None).await;
    assert_eq!(entries["items"][2]["work"]["title"], "Arrival");
    let ticks = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}/playlists"), None).await;
    assert_eq!(ticks["playlists"], json!([id]));

    // Nobody else sees it, not even the account's other profile.
    let theirs = s.send("kid", Method::GET, &format!("/api/v1/playlists/{id}"), None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.ok("kid", Method::GET, "/api/v1/playlists", None).await["items"], json!([]));

    let removed = s.send("sam", Method::DELETE, &format!("/api/v1/playlists/{id}/entries/{arrival_entry}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let gone = s.send("sam", Method::DELETE, &format!("/api/v1/playlists/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.ok("sam", Method::GET, "/api/v1/playlists", None).await["items"], json!([]));
}

/// Each list chooses its own first four distinct visible works. Two episodes
/// can contribute the same poster, and a missing poster leaves a gap.
#[tokio::test]
async fn playlists_share_posters_but_keep_their_own_order_and_counts() {
    let s = server().await;
    let tv = s
        .catalog
        .add_library(NewLibrary {
            name: "TV".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/tv".into() }],
        })
        .await
        .unwrap();
    let mut episodes = Vec::new();
    for number in 1..=2 {
        let file = FileFacts {
            path: format!("/Severance/S01E0{number}.mkv"),
            size: number,
            modified: None,
            version: None,
            fingerprint: None,
        };
        let part = vec![NewPart { file, position: 0 }];
        episodes.push(s.catalog.add_copy(tv.locations[0].id, part, &severance(number)).await.unwrap());
    }
    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    let show: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show'").fetch_one(s.db.read()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET min_age = CASE title WHEN 'Heat' THEN 17 ELSE 0 END, runtime = 60000")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO artwork(id, work_id, kind, source, blob, chosen)
                 SELECT id, id, 'poster', 'provider', 'blob:' || printf('%064x',seq), 1
                 FROM works WHERE kind = 'show' OR title IN ('Heat', 'Alien')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let uri = "/api/v1/playlists";
    for (who, list) in [
        ("sam", json!({"title":"Private", "works":[heat]})),
        ("kid", json!({"title":"Repeat", "works":[heat,alien,alien,episodes[0],episodes[1],arrival]})),
        ("kid", json!({"title":"Gap", "works":[arrival,heat,episodes[0],episodes[1],alien]})),
        ("kid", json!({"title":"Hidden", "works":[heat]})),
        ("kid", json!({"title":"Films", "rule":{"version":1,"kind":"movie","match":{"all":[]},"sort":{"by":"title"}}})),
    ] {
        assert_eq!(s.send(who, Method::POST, uri, Some(list)).await.status(), StatusCode::CREATED);
    }
    for limited in [false, true] {
        if limited {
            let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
            s.ok("sam", Method::PUT, &limits, Some(json!({"age":{"how":"age","age":12}}))).await;
        }
        let listed = s.ok("kid", Method::GET, uri, None).await;
        assert_eq!(Server::titles(&listed), ["Films", "Gap", "Hidden", "Repeat"]);
        let rows = listed["items"].as_array().unwrap();
        for row in rows {
            let detail = format!("{uri}/{}", row["id"].as_str().unwrap());
            assert_eq!(row, &s.ok("kid", Method::GET, &detail, None).await);
        }
        let expected = if limited {
            [(2, vec![alien]), (4, vec![show, show, alien]), (0, vec![]), (5, vec![alien, show, show])]
        } else {
            [(3, vec![alien, heat]), (5, vec![heat, show, show]), (1, vec![heat]), (6, vec![heat, alien, show, show])]
        };
        for (row, (count, posters)) in rows.iter().zip(expected) {
            assert_eq!(row["count"], count);
            assert_eq!(row["runtime_minutes"].as_i64(), (count > 0).then_some(count));
            let covers = row["covers"].as_array().unwrap();
            assert_eq!(covers.len(), posters.len());
            for (cover, poster) in covers.iter().zip(posters) {
                assert!(cover["address"].as_str().unwrap().contains(&poster.to_string()));
            }
        }
    }
}

/// A list that a smart collection or playlist is made from is refused as it's
/// made smart, in words that name what the asker may see: another person's
/// playlist is private, so it's only said to be there.
#[tokio::test]
async fn a_list_in_use_isnt_made_smart_and_nobodys_playlist_is_told() {
    let s = server().await;
    let (library, heat) = (s.library().await, s.work("Heat").await);
    let uri = format!("/api/v1/libraries/{library}/collections");
    let made = s.send("owner", Method::POST, &uri, Some(json!({ "title": "Favorites", "works": [heat] }))).await;
    let id = json(made).await["id"].as_str().unwrap().to_owned();
    let named = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "collection", "op": "is", "values": [id] } ] } });
    let made = s.send("owner", Method::POST, &uri, Some(json!({ "title": "Best", "rule": named }))).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let secret = json!({ "title": "Surprise party", "rule": named });
    let made = s.send("sam", Method::POST, "/api/v1/playlists", Some(secret)).await;
    assert_eq!(made.status(), StatusCode::CREATED);

    let collection = format!("/api/v1/collections/{id}");
    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] } ] } });
    let refused = s.send("owner", Method::PATCH, &collection, Some(json!({ "title": "Now", "rule": rule }))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = json(refused).await;
    assert!(!refused.to_string().contains("Surprise party"), "{refused}");
    assert_eq!(
        refused["message"],
        "A smart rule can't use a smart collection, and this one is used by “Best” and someone else's playlist. \
         Make a new smart collection instead."
    );
    assert_eq!((&refused["details"]["condition"], &refused["details"]["part"]), (&json!([]), &json!("rule")));
    let kept = s.ok("owner", Method::GET, &collection, None).await;
    assert_eq!((&kept["title"], &kept["count"]), (&json!("Favorites"), &json!(1)), "nothing of it changed");
}

/// A collection and a playlist say how long they run, of what the asker may
/// watch: a collection where it's answered by itself, and a playlist among
/// the others too (catalog.md#how-long-a-list-runs).
#[tokio::test]
async fn a_list_says_how_long_it_runs() {
    let s = server().await;
    let library = s.library().await;
    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    let mut tx = s.db.write().await.unwrap();
    for (work, minutes, age) in [(heat, 170, 17), (alien, 117, 17), (arrival, 116, 12)] {
        sqlx::query("UPDATE copies SET duration = ?2 WHERE work_id = ?1")
            .bind(work)
            .bind(minutes * 60_000 + 59_000)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE works SET min_age = ?2 WHERE id = ?1")
            .bind(work)
            .bind(age)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "age": { "how": "age", "age": 12 } }))).await;

    let uri = format!("/api/v1/libraries/{library}/collections");
    let new = json!({ "title": "Late Night", "works": [heat, arrival] });
    let made = json(s.send("owner", Method::POST, &uri, Some(new)).await).await;
    assert_eq!(made["runtime_minutes"], 287, "added up before the rest of a minute is left out");
    let collection = format!("/api/v1/collections/{}", made["id"].as_str().unwrap());
    for (who, count, minutes) in [("owner", 2, 287), ("sam", 2, 287), ("kid", 1, 116)] {
        let seen = s.ok(who, Method::GET, &collection, None).await;
        assert_eq!((&seen["count"], &seen["runtime_minutes"]), (&json!(count), &json!(minutes)), "{who}");
    }
    let sorted = s.ok("owner", Method::PATCH, &collection, Some(json!({ "sort": "title" }))).await;
    assert_eq!(sorted["runtime_minutes"], 287);
    let listed = s.ok("owner", Method::GET, &uri, None).await;
    assert!(listed["items"].as_array().unwrap().iter().all(|c| c.get("runtime_minutes").is_none()), "{listed}");

    // A smart one is as long as what its rule finds, its limit and all.
    let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [] }, "limit": 2,
        "sort": { "by": "title", "descending": false } });
    let smart = json!({ "title": "First two", "rule": rule });
    let made = json(s.send("owner", Method::POST, &uri, Some(smart.clone())).await).await;
    assert_eq!((&made["count"], &made["runtime_minutes"]), (&json!(2), &json!(234)), "{made}");
    let made = json(s.send("sam", Method::POST, "/api/v1/playlists", Some(smart)).await).await;
    assert_eq!((&made["count"], &made["runtime_minutes"]), (&json!(2), &json!(234)), "{made}");

    // A playlist, one title there twice.
    let new = json!({ "title": "Mine", "works": [arrival, heat, arrival] });
    let made = json(s.send("sam", Method::POST, "/api/v1/playlists", Some(new)).await).await;
    assert_eq!(made["runtime_minutes"], 404);
    let playlist = format!("/api/v1/playlists/{}", made["id"].as_str().unwrap());
    assert_eq!(s.ok("sam", Method::GET, &playlist, None).await["runtime_minutes"], 404);
    // Nothing in it, nothing said.
    let empty = json(s.send("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Later" }))).await).await;
    assert!(empty.get("runtime_minutes").is_none(), "{empty}");

    // A smart one looks in the libraries its rule names, so a longer copy in another counts only for the rest.
    let named = json!({ "version": 1, "kind": "movie", "limit": 1,
        "match": { "all": [ { "field": "library", "op": "is", "values": [library] } ] }, "sort": { "by": "title", "descending": false } });
    let named = json!({ "title": "One library", "rule": named });
    s.send("sam", Method::POST, "/api/v1/playlists", Some(named)).await;
    longer_elsewhere(&s, alien, 200).await;
    let listed = s.ok("sam", Method::GET, "/api/v1/playlists", None).await;
    let lengths = |listed: &Value| -> Vec<(String, Option<i64>)> {
        let items = listed["items"].as_array().unwrap();
        items.iter().map(|p| (p["title"].as_str().unwrap().to_owned(), p["runtime_minutes"].as_i64())).collect()
    };
    let expected = [("First two", Some(316)), ("Later", None), ("Mine", Some(404)), ("One library", Some(117))];
    assert_eq!(lengths(&listed), expected.map(|(title, minutes)| (title.to_owned(), minutes)));
    for playlist in listed["items"].as_array().unwrap() {
        let uri = format!("/api/v1/playlists/{}", playlist["id"].as_str().unwrap());
        assert_eq!(&s.ok("sam", Method::GET, &uri, None).await, playlist, "the same by itself");
    }
}

/// Another library, with a copy of `work` that runs `minutes`.
async fn longer_elsewhere(s: &Server, work: Uuid, minutes: i64) {
    let mut tx = s.db.write().await.unwrap();
    let id = Uuid::from_u128(11).simple().to_string();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (x'{id}', 'Elsewhere', 'movies', 2, 'en', 'US', 0, 0);
         INSERT INTO locations (id, library_id, connection_id, root, position)
         VALUES (x'{id}', x'{id}', x'{id}', '/', 1);
         INSERT INTO files (id, location_id, path, size, change_seq, added)
         VALUES (x'{id}', x'{id}', 'longer.mkv', 1, 0, 0);
         INSERT INTO copies (id, work_id, origin, added, seq, duration)
         VALUES (x'{id}', x'{}', 'scanned', 1, 0, {minutes} * 60000);
         INSERT INTO copy_parts (copy_id, position, file_id) VALUES (x'{id}', 1, x'{id}');",
        work.simple(),
    )))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// What uses a list is told before it's deleted: the smart collections and
/// the asker's own playlists by name, and other people's only counted.
/// Members aren't told, and it can still be deleted.
#[tokio::test]
async fn what_uses_a_collection_is_told_and_nobodys_playlist_is_named() {
    let s = server().await;
    let (library, heat) = (s.library().await, s.work("Heat").await);
    let uri = format!("/api/v1/libraries/{library}/collections");
    let made = s.send("owner", Method::POST, &uri, Some(json!({ "title": "Favorites", "works": [heat] }))).await;
    let id = json(made).await["id"].as_str().unwrap().to_owned();
    let (collection, uses) = (format!("/api/v1/collections/{id}"), format!("/api/v1/collections/{id}/uses"));
    let none = json!({ "collections": [], "playlists": [], "others": 0 });
    assert_eq!(s.ok("owner", Method::GET, &uses, None).await, none);

    let rule = |op: &str| {
        json!({ "version": 1, "kind": "movie",
            "match": { "all": [ { "field": "collection", "op": op, "values": [id] } ] } })
    };
    for (who, uri, title, op) in [
        ("owner", uri.as_str(), "Best", "is"),
        ("owner", "/api/v1/playlists", "Not those", "is_not"),
        ("sam", "/api/v1/playlists", "Surprise party", "is"),
    ] {
        let made = s.send(who, Method::POST, uri, Some(json!({ "title": title, "rule": rule(op) }))).await;
        assert_eq!(made.status(), StatusCode::CREATED);
    }
    let told = json!({ "collections": ["Best"], "playlists": ["Not those"], "others": 1 });
    assert_eq!(s.ok("owner", Method::GET, &uses, None).await, told);
    assert_eq!(s.send("sam", Method::GET, &uses, None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.send("owner", Method::DELETE, &collection, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.send("owner", Method::GET, &uses, None).await.status(), StatusCode::NOT_FOUND);
}

/// A smart list whose rule names a collection that's gone is renamed with
/// that rule sent along, as the editor does; another rule naming it is
/// refused, and nothing of that change is saved.
#[tokio::test]
async fn a_list_whose_rule_names_what_is_gone_is_renamed() {
    let s = server().await;
    let (library, heat) = (s.library().await, s.work("Heat").await);
    let uri = format!("/api/v1/libraries/{library}/collections");
    let made = s.send("owner", Method::POST, &uri, Some(json!({ "title": "Favorites", "works": [heat] }))).await;
    let id = json(made).await["id"].as_str().unwrap().to_owned();
    let rule = |values: serde_json::Value| {
        json!({ "version": 1, "kind": "movie", "sort": { "by": "title", "descending": false },
            "match": { "all": [ { "field": "collection", "op": "is", "values": values } ] } })
    };
    let mut lists = Vec::new();
    for (who, uri, list) in
        [("owner", uri.as_str(), "/api/v1/collections"), ("sam", "/api/v1/playlists", "/api/v1/playlists")]
    {
        let made = s.send(who, Method::POST, uri, Some(json!({ "title": "Best", "rule": rule(json!([id])) }))).await;
        assert_eq!(made.status(), StatusCode::CREATED);
        lists.push((who, format!("{list}/{}", json(made).await["id"].as_str().unwrap())));
    }
    let gone = s.send("owner", Method::DELETE, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);

    for (who, list) in &lists {
        let change = json!({ "title": "Better", "rule": rule(json!([id])) });
        let changed = s.ok(who, Method::PATCH, list, Some(change)).await;
        assert_eq!(changed["title"], "Better");
        let mut other = rule(json!([id]));
        other["limit"] = json!(5);
        let refused = s.send(who, Method::PATCH, list, Some(json!({ "title": "Best of all", "rule": other }))).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(json(refused).await["details"]["condition"], json!([0]));
        let kept = s.ok(who, Method::GET, list, None).await;
        let kept_rule = if *who == "owner" { &kept["made"]["rule"] } else { &kept["rule"] };
        assert_eq!((&kept["title"], &kept_rule["limit"]), (&json!("Better"), &serde_json::Value::Null));
    }
    // A new one naming it is refused as before.
    let new = json!({ "title": "Another", "rule": rule(json!([id])) });
    for (who, uri) in [("owner", uri.as_str()), ("sam", "/api/v1/playlists")] {
        assert_eq!(s.send(who, Method::POST, uri, Some(new.clone())).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}

/// A smart collection or playlist whose rule this version can't read (a
/// newer version wrote it) is shown as a smart one that can't be read, and
/// making it a list is refused in words that say what to do. Nothing else
/// that's changed on it touches the rule, and a new one takes its place.
#[tokio::test]
async fn a_rule_this_version_cant_read_is_kept_and_said() {
    let s = server().await;
    let (library, heat) = (s.library().await, s.work("Heat").await);
    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] } ] } });
    let new = json!({ "title": "Later", "rule": rule });
    let uri = format!("/api/v1/libraries/{library}/collections");
    let made = s.send("owner", Method::POST, &uri, Some(new.clone())).await;
    let collection = format!("/api/v1/collections/{}", json(made).await["id"].as_str().unwrap());
    let made = s.send("sam", Method::POST, "/api/v1/playlists", Some(new)).await;
    let playlist = format!("/api/v1/playlists/{}", json(made).await["id"].as_str().unwrap());
    assert_eq!(s.ok("owner", Method::GET, &collection, None).await["made"]["rule_unreadable"], false);
    assert_eq!(s.ok("sam", Method::GET, &playlist, None).await["rule_unreadable"], false);

    let newer = r#"{"version": 2, "kind": "movie", "mood": "calm"}"#;
    let mut tx = s.db.write().await.unwrap();
    for change in ["UPDATE collections SET rule = ?1 WHERE title = 'Later'", "UPDATE playlists SET rule = ?1"] {
        sqlx::query(change).bind(newer).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    // Each is still a smart one, that can't be read and holds nothing.
    let seen = s.ok("owner", Method::GET, &collection, None).await;
    assert_eq!((&seen["made"]["kind"], &seen["made"]["rule_unreadable"]), (&json!("smart"), &json!(true)), "{seen}");
    assert!(seen["made"]["rule"].is_null(), "{seen}");
    assert_eq!(seen["count"], 0);
    let seen = s.ok("sam", Method::GET, &playlist, None).await;
    assert_eq!((&seen["smart"], &seen["rule_unreadable"], &seen["count"]), (&json!(true), &json!(true), &json!(0)));
    assert!(seen["rule"].is_null(), "{seen}");
    let works = format!("{collection}/works");
    assert_eq!(s.ok("owner", Method::GET, &works, None).await["total"], 0);
    assert_eq!(s.send("sam", Method::GET, &works, None).await.status(), StatusCode::NOT_FOUND);
    // Nobody who can't change the collection is told of it.
    assert_eq!(s.send("sam", Method::GET, &collection, None).await.status(), StatusCode::NOT_FOUND);
    let listed = s.ok("sam", Method::GET, &uri, None).await;
    assert!(!Server::titles(&listed).contains(&"Later".to_owned()), "{listed}");

    for (who, uri) in [("owner", &collection), ("sam", &playlist)] {
        let refused = s.send(who, Method::PATCH, uri, Some(json!({ "title": "Now", "rule": null }))).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused = json(refused).await;
        assert_eq!(refused["code"], "rule_unreadable");
        assert_eq!(
            refused["message"],
            "This version of the server can't read this rule. Update the server, or give it a new rule."
        );
        assert_eq!(s.ok(who, Method::GET, uri, None).await["title"], "Later");
    }

    // Changed otherwise, each keeps its rule as it was written.
    let change = json!({ "title": "Kept", "summary": "For later.", "sort": "title", "on_home": true });
    assert_eq!(s.ok("owner", Method::PATCH, &collection, Some(change)).await["title"], "Kept");
    let change = json!({ "poster": { "kind": "work", "work": heat } });
    let picked = s.send("owner", Method::PATCH, &format!("{collection}/artwork"), Some(change)).await;
    assert_eq!(picked.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.ok("sam", Method::PATCH, &playlist, Some(json!({ "title": "Kept" }))).await["title"], "Kept");
    // Nothing can be added to a smart one, whether or not its rule is read.
    let works = Some(json!({ "works": [heat] }));
    for (who, uri) in [("owner", format!("{collection}/works")), ("sam", format!("{playlist}/entries"))] {
        assert!(s.send(who, Method::POST, &uri, works.clone()).await.status().is_client_error(), "{uri}");
    }
    let kept = "SELECT rule FROM collections WHERE title = 'Kept' UNION ALL SELECT rule FROM playlists";
    let kept: Vec<String> = sqlx::query_scalar(kept).fetch_all(s.db.read()).await.unwrap();
    assert_eq!(kept, [newer, newer]);

    // A new rule takes its place, and it's read again.
    for (who, uri) in [("owner", &collection), ("sam", &playlist)] {
        let changed = s.ok(who, Method::PATCH, uri, Some(json!({ "rule": rule }))).await;
        assert_eq!(changed["count"], 3, "{changed}");
        let how = if who == "owner" { &changed["made"] } else { &changed };
        assert_eq!((&how["rule_unreadable"], &how["rule"]["kind"]), (&json!(false), &json!("movie")));
    }
}

#[tokio::test]
async fn a_library_lists_its_collections_in_the_order_asked_and_finds_them_by_name() {
    let s = server().await;
    let library = s.library().await;
    let heat = s.work("Heat").await;
    let uri = format!("/api/v1/libraries/{library}/collections");
    for title in ["Zoë’s Picks", "Late Night", "Autumn Évenings"] {
        s.clock.advance(std::time::Duration::from_secs(60));
        let new = json!({ "title": title, "works": [heat] });
        assert_eq!(s.send("owner", Method::POST, &uri, Some(new)).await.status(), StatusCode::CREATED);
    }
    // A to Z unless asked, the built-in ones among them.
    let listed = s.ok("sam", Method::GET, &uri, None).await;
    let titles = Server::titles(&listed);
    assert_eq!(titles.first().map(String::as_str), Some("Autumn Évenings"), "{titles:?}");
    assert_eq!(titles.last().map(String::as_str), Some("Zoë’s Picks"), "{titles:?}");
    // Newest first.
    let added = s.ok("sam", Method::GET, &format!("{uri}?sort=added"), None).await;
    assert_eq!(Server::titles(&added)[..3], ["Autumn Évenings", "Late Night", "Zoë’s Picks"]);
    // Last changed first: Late Night, renamed, comes up.
    s.clock.advance(std::time::Duration::from_secs(60));
    let late = listed["items"].as_array().unwrap().iter().find(|c| c["title"] == "Late Night").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let renamed = s
        .send(
            "owner",
            Method::PATCH,
            &format!("/api/v1/collections/{late}"),
            Some(json!({ "title": "Late Late Night" })),
        )
        .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let updated = s.ok("sam", Method::GET, &format!("{uri}?sort=updated"), None).await;
    assert_eq!(Server::titles(&updated)[0], "Late Late Night");
    // By name, accents and case aside: a built-in one by the name people read.
    let found = s.ok("sam", Method::GET, &format!("{uri}?q=%20zoe%20"), None).await;
    assert_eq!(Server::titles(&found), ["Zoë’s Picks"]);
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=recently&sort=title"), None).await;
    assert_eq!(Server::titles(&found), ["Recently Added", "Recently Released"]);
    for q in ["evenings%20autumn", "EVE%20aut", "utumn"] {
        let found = s.ok("owner", Method::GET, &format!("{uri}?q={q}"), None).await;
        assert_eq!(Server::titles(&found), ["Autumn Évenings"], "{q}");
    }
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=evenings%20winter"), None).await;
    assert!(Server::titles(&found).is_empty(), "every word is asked for");
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=%21%21%21"), None).await;
    assert!(Server::titles(&found).is_empty(), "punctuation alone finds nothing");
    // An order there isn't, or too long a search, is refused.
    let refused = s.send("sam", Method::GET, &format!("{uri}?sort=rating"), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let long = "a".repeat(201);
    let refused = s.send("sam", Method::GET, &format!("{uri}?q={long}"), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

/// A collection's cover is composed of its works' posters, served by the
/// server; an administrator chooses a poster of its own or one of its
/// works', and no backdrop; an empty one has no cover.
#[tokio::test]
async fn a_collections_cover_is_composed_or_chosen() {
    let s = server().await;
    let library = s.library().await;
    let (heat, alien) = (s.work("Heat").await, s.work("Alien").await);
    for (n, work) in [(1_u128, heat), (2, alien)] {
        let hash = s.blobs.put(jpeg(200 + n as u32, 300)).await.unwrap();
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
             VALUES (?1, ?2, 'poster', 'provider', ?3, 200, 300, 1)",
        )
        .bind(Uuid::from_u128(900 + n))
        .bind(work)
        .bind(format!("blob:{hash}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let uri = format!("/api/v1/libraries/{library}/collections");
    let made =
        json(s.send("owner", Method::POST, &uri, Some(json!({ "title": "Pair", "works": [heat, alien] }))).await).await;
    let id = made["id"].as_str().unwrap().to_owned();
    let empty = json(s.send("owner", Method::POST, &uri, Some(json!({ "title": "Nothing", "works": [] }))).await).await;
    assert!(empty["poster"].is_null(), "{empty}");
    // An administrator opens and lists an empty one, to manage it; others
    // don't see it.
    let empty_id = empty["id"].as_str().unwrap();
    s.ok("owner", Method::GET, &format!("/api/v1/collections/{empty_id}"), None).await;
    let listed = s.ok("owner", Method::GET, &uri, None).await;
    assert!(listed["items"].as_array().unwrap().iter().any(|c| c["id"] == empty_id), "{listed}");
    let hidden = s.send("sam", Method::GET, &format!("/api/v1/collections/{empty_id}"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let listed = s.ok("sam", Method::GET, &uri, None).await;
    assert!(listed["items"].as_array().unwrap().iter().all(|c| c["id"] != empty_id), "{listed}");

    // Composed: served at the size it's made.
    let seen = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    let address = seen["poster"]["address"].as_str().unwrap().to_owned();
    assert!(address.starts_with(&format!("/api/v1/collections/{id}/artwork/poster?v=")), "{seen}");
    assert_eq!(seen["poster"]["width"], 960);
    let answer = s.send("sam", Method::GET, &address, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let picture = image::load_from_memory(&bytes(answer).await).unwrap();
    assert_eq!((picture.width(), picture.height()), (960, 1440));
    // Damaged in the store, it's gone at once, and made again when next
    // asked for.
    let key = address.rsplit_once("?v=").unwrap().1;
    let made: String = sqlx::query_scalar("SELECT blob FROM composed_covers WHERE key = ?1")
        .bind(key)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let made = made.trim_start_matches("blob:").to_owned();
    std::fs::write(s._dir.path().join("blobs").join(&made[..2]).join(&made), b"cut short").unwrap();
    assert_eq!(s.send("sam", Method::GET, &address, None).await.status(), StatusCode::NOT_FOUND);
    let again = s.send("sam", Method::GET, &address, None).await;
    assert_eq!(again.status(), StatusCode::OK, "composed again");
    assert!(s.blobs.read(&made).await.unwrap().is_some(), "and whole");

    // The choices, for administrators only.
    let choices = format!("/api/v1/collections/{id}/artwork");
    assert_eq!(s.send("sam", Method::GET, &choices, None).await.status(), StatusCode::FORBIDDEN);
    let artwork = s.ok("owner", Method::GET, &choices, None).await;
    assert_eq!(artwork["poster"]["chosen"], "automatic");
    assert_eq!(artwork["poster"]["works"].as_array().unwrap().len(), 2, "{artwork}");

    // A picture uploaded, chosen; a film's; and no backdrop.
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/artwork/pictures")
        .header("x-requested-with", "web")
        .header("x-as", "owner")
        .header("content-type", "image/jpeg");
    let added = s.api.router().oneshot(request.body(Body::from(jpeg(600, 900))).unwrap()).await.unwrap();
    assert_eq!(added.status(), StatusCode::OK);
    let added = json(added).await;
    assert_eq!((added["width"].as_u64(), added["height"].as_u64()), (Some(600), Some(900)));
    // Not chosen yet, it's noted, so nothing clears it away meanwhile.
    let noted: Vec<String> = sqlx::query_scalar("SELECT hash FROM pictures_waiting WHERE added IS NOT NULL")
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert_eq!(noted, [added["hash"].as_str().unwrap()]);
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/artwork/pictures")
        .header("x-requested-with", "web")
        .header("x-as", "owner")
        .header("content-type", "image/jpeg");
    let refused = s.api.router().oneshot(request.body(Body::from("not a picture")).unwrap()).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let change = json!({ "poster": { "kind": "picture", "picture": added["hash"] }, "backdrop": { "kind": "none" } });
    assert_eq!(s.send("sam", Method::PATCH, &choices, Some(change.clone())).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.send("owner", Method::PATCH, &choices, Some(change)).await.status(), StatusCode::NO_CONTENT);
    let seen = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    let hash = added["hash"].as_str().unwrap();
    assert_eq!(seen["poster"]["address"], format!("/api/v1/collections/{id}/artwork/poster?v={hash}"));
    assert!(seen["backdrop"].is_null(), "{seen}");
    let artwork = s.ok("owner", Method::GET, &choices, None).await;
    assert_eq!((&artwork["poster"]["chosen"], &artwork["backdrop"]["chosen"]), (&json!("own"), &json!("none")));
    let change = json!({ "poster": { "kind": "work", "work": alien } });
    assert_eq!(s.send("owner", Method::PATCH, &choices, Some(change)).await.status(), StatusCode::NO_CONTENT);
    let seen = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    assert!(seen["poster"]["address"].as_str().unwrap().contains(&alien.to_string()), "{seen}");

    // Refused: a picture never added, TMDB's, a link off the internet.
    for pick in [json!({ "kind": "picture", "picture": "0".repeat(64) }), json!({ "kind": "tmdb" })] {
        let answer = s.send("owner", Method::PATCH, &choices, Some(json!({ "poster": pick }))).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let link = json!({ "url": "file:///etc/passwd" });
    let answer = s.send("owner", Method::POST, "/api/v1/artwork/pictures/link", Some(link)).await;
    assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn collection_search_keeps_each_librarys_first_page_and_access_checks() {
    let s = server().await;
    let library = s.library().await;
    let heat = s.work("Heat").await;
    let folder = tempfile::tempdir().unwrap();
    let vault = s.vault(library, &folder).await;
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "libraries": [library] }))).await;

    // The empty collection comes first for the owner. Watchers skip it
    // and fill the first page with later matches.
    let uri = format!("/api/v1/libraries/{library}/collections");
    for n in 0..52 {
        let works = if n == 0 { vec![] } else { vec![heat] };
        let new = json!({ "title": format!("Évening {n:02}"), "works": works });
        assert_eq!(s.send("owner", Method::POST, &uri, Some(new)).await.status(), StatusCode::CREATED);
    }
    let missing = Uuid::nil();
    let path = format!("/api/v1/search/collections?libraries={vault},{library},{missing}");
    for who in ["owner", "sam", "kid"] {
        for q in ["even", "recently", "absent"] {
            let pages = s.ok(who, Method::GET, &format!("{path}&q={q}"), None).await;
            assert_eq!(pages.as_array().unwrap().len(), 3);
            assert_eq!(pages[2]["status"], 404);
            assert_eq!(pages[2]["code"], "not_found");
            if who == "kid" {
                assert_eq!(pages[0], pages[2]);
            } else {
                let one = format!("/api/v1/libraries/{vault}/collections?q={q}");
                assert_eq!(pages[0], s.ok(who, Method::GET, &one, None).await);
            }
            let page = s.ok(who, Method::GET, &format!("{uri}?q={q}"), None).await;
            assert_eq!(pages[1], page);
            if q == "even" {
                assert_eq!(Server::titles(&page).len(), 50);
                assert!(page["next"].is_string());
                assert_eq!(page["items"][0]["made"].is_object(), who == "owner");
            }
        }
    }
}

#[tokio::test]
async fn collection_search_bounds_the_request() {
    let s = server().await;
    let uri = "/api/v1/search/collections";
    let id = s.library().await.to_string();
    assert_eq!(s.send("", Method::GET, uri, None).await.status(), StatusCode::UNAUTHORIZED);
    for query in [
        format!("libraries={id}"),
        "q=test&libraries=".into(),
        format!("q=test&libraries={id},bad"),
        format!("q=test&libraries={}", vec![id.clone(); 9].join(",")),
    ] {
        assert_eq!(s.send("sam", Method::GET, &format!("{uri}?{query}"), None).await.status(), StatusCode::BAD_REQUEST);
    }
    let long = format!("{uri}?libraries={id}&q={}", "a".repeat(201));
    assert_eq!(s.send("sam", Method::GET, &long, None).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
}
