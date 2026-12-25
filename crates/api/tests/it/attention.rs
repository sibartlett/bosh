//! What Settings → Libraries shows administrators beyond the libraries
//! themselves: Needs a match and its choices (through the candidate search
//! and the match a work's page uses too), files with problems, each
//! folder's facts and forgetting an offline one's files, and a library's
//! scan.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{Catalog, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::Matcher;
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeMovie, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;
use crate::told::told_until;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Signed(Viewer);

impl Auth for Signed {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        // Whoever the server was made for, or the member where a request says so.
        Box::pin(std::future::ready(Some(if headers.contains_key("x-member") { MEMBER } else { self.0 })))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    connections: Connections,
    matcher: Arc<Matcher>,
    blobs: metadata::Blobs,
    api: Served,
    library: Uuid,
    location: Uuid,
    /// Beast (2026), waiting once matching has run.
    beast: Uuid,
}

fn movies() -> Vec<FakeMovie> {
    vec![
        FakeMovie { runtime: 93, popularity: 0.2, ..FakeMovie::new(829402, "Beast", "2016-08-11") },
        FakeMovie { runtime: 118, ..FakeMovie::new(1094473, "The Beast", "2019-02-01") },
        FakeMovie { runtime: 131, popularity: 0.5, ..FakeMovie::new(1180221, "Beast", "2019-05-01") },
        FakeMovie { imdb: Some("tt0113277"), ..FakeMovie::new(949, "Heat", "1995-12-15") },
        FakeMovie { votes: 3, ..FakeMovie::new(1136496, "Wish", "2023-03-01") },
        FakeMovie { votes: 2400, runtime: 95, ..FakeMovie::new(1022796, "Wish", "2023-11-13") },
    ]
}

/// A movie library with Beast (2026) in it, which TMDB has none of (two
/// from 2019, one from 2016: too far off to be taken by the title alone),
/// and a TMDB connection.
async fn server(viewer: Viewer) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(KEY, movies()).await;
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    // The connections' budgets go by the system's clock.
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[5; 32]),
        dir.path().join("cache"),
    );
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/movies".into() }],
        })
        .await
        .unwrap();
    let location = added.locations[0].id;
    let part = NewPart {
        file: FileFacts {
            path: "Beast (2026)/Beast.2026.1080p.WEB-DL.mkv".into(),
            size: 10,
            modified: None,
            version: None,
            fingerprint: Some(vec![1; 8]),
        },
        position: 0,
    };
    let guess =
        Guess { kind: "movie", title: "Beast".into(), year: Some(2026), ids: Vec::new(), edition: None, episode: None };
    let beast = catalog.add_copy(location, vec![part], &guess).await.unwrap();
    // As though the probe had tried its file, matching doesn't wait for it.
    let probed = async |sql: &'static str| {
        let mut tx = db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    probed("UPDATE files SET probe_tries = 1").await;
    let matcher = Matcher::new(context.clone(), catalog.clone(), connections.clone());
    let matched = matcher.match_library(added.library.id, || false).await.unwrap();
    assert_eq!(matched.waiting, 1, "{matched:?}");
    probed("UPDATE files SET probe_tries = 0").await;
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let api =
        Api::new(context, db.clone(), accounts, catalog.clone(), connections.clone(), jobs, Arc::new(Signed(viewer)))
            .with_blobs(blobs.clone());
    Server {
        _dir: dir,
        db,
        catalog,
        connections,
        matcher,
        blobs,
        api: api.into(),
        library: added.library.id,
        location,
        beast,
    }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// Another movie library, with nothing in it yet.
    async fn second_library(&self) -> catalog::LibraryDetail {
        let new = NewLibrary {
            name: "Movies 4K".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/movies-4k".into() }],
        };
        self.catalog.add_library(new).await.unwrap()
    }

    /// One film in the first library and in `other`, waiting for a match:
    /// its files name an id TMDB doesn't have.
    async fn wedding_in_both(&self, other: &catalog::LibraryDetail) -> Uuid {
        let guess = Guess {
            kind: "movie",
            title: "Our Wedding".into(),
            year: Some(2020),
            ids: vec![("tmdb", "5".into())],
            edition: None,
            episode: None,
        };
        let part = |n: u8| NewPart {
            file: FileFacts {
                path: "Our Wedding (2020).mkv".into(),
                size: i64::from(n),
                modified: None,
                version: None,
                fingerprint: Some(vec![n; 8]),
            },
            position: 0,
        };
        let wedding = self.catalog.add_copy(self.location, vec![part(8)], &guess).await.unwrap();
        let copied = self.catalog.add_copy(other.locations[0].id, vec![part(9)], &guess).await.unwrap();
        assert_eq!(copied, wedding, "one work in both");
        wedding
    }

    /// The event stream of a member whose limits show them `library` alone.
    async fn member_seeing(&self, library: Uuid) -> Body {
        let mut tx = self.db.write().await.unwrap();
        for sql in [
            "INSERT INTO accounts (id, name, created) VALUES (?1, 'kid', 0)",
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?2, ?1, 'Kid', 3, 1, 0)",
        ] {
            sqlx::query(sql).bind(MEMBER.account).bind(MEMBER.profile).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        let only = limits::Limits { libraries: Some(vec![library]), ..Default::default() };
        self.api.seer().limits().set(MEMBER.profile, only).await.unwrap();
        let request = Request::builder().uri("/api/v1/events").header("x-member", "1").body(Body::empty()).unwrap();
        self.api.router().oneshot(request).await.unwrap().into_body()
    }

    async fn get(&self, uri: &str) -> Value {
        let response = self.send(Method::GET, uri, None).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn write(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn origin(&self, work: Uuid) -> String {
        self.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap().origin
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn members_are_refused_all_but_the_scan() {
    let s = server(MEMBER).await;
    let (beast, library, location) = (s.beast, s.library, s.location);
    let file = Uuid::from_u128(9);
    let posts = [
        (format!("/api/v1/works/{beast}/match"), Some(json!({ "provider": "tmdb", "id": "1094473", "alike": true }))),
        (format!("/api/v1/libraries/needs-match/{beast}/own"), None),
        (format!("/api/v1/libraries/close-calls/{beast}/right"), None),
        (format!("/api/v1/libraries/close-calls/{beast}/match"), Some(json!({ "provider": "tmdb", "id": "1094473" }))),
        (format!("/api/v1/libraries/problems/{file}/retry"), None),
        (format!("/api/v1/libraries/{library}/locations/{location}/forget"), None),
        (format!("/api/v1/libraries/{library}/locations/{location}/scan"), None),
    ];
    for (uri, body) in posts {
        assert_eq!(s.send(Method::POST, &uri, body).await.status(), StatusCode::FORBIDDEN, "{uri}");
    }
    for uri in [
        "/api/v1/libraries/needs-match".to_owned(),
        "/api/v1/libraries/close-calls".to_owned(),
        "/api/v1/metadata/candidates?title=Beast".to_owned(),
        "/api/v1/metadata/posters/tmdb/poster1094473.jpg".to_owned(),
        "/api/v1/libraries/problems".to_owned(),
    ] {
        assert_eq!(s.send(Method::GET, &uri, None).await.status(), StatusCode::FORBIDDEN, "{uri}");
    }
    // Nothing changed.
    assert_eq!(s.origin(beast).await, "unidentified");
    // Home shows everyone the scan, and a library's folders are for
    // administrators only.
    let scan = s.get(&format!("/api/v1/libraries/{library}/scan")).await;
    assert_eq!(scan["scanning"], false);
    assert!(s.get(&format!("/api/v1/libraries/{library}")).await.get("locations").is_none());
}

#[tokio::test]
async fn a_work_waiting_shows_its_path_what_its_name_says_and_why_each_candidate_scored() {
    let s = server(OWNER).await;
    let list = s.get("/api/v1/libraries/needs-match").await;
    assert_eq!(list["total"], 1, "{list}");
    let item = &list["items"][0];
    assert_eq!(item["id"], s.beast.to_string());
    assert_eq!(item["library"]["name"], "Movies");
    assert_eq!(item["path"], "/movies/Beast (2026)/Beast.2026.1080p.WEB-DL.mkv");
    assert_eq!((item["parsed"]["title"].as_str(), item["parsed"]["year"].as_i64()), (Some("Beast"), Some(2026)));
    assert_eq!(item["files"], 1);
    assert_eq!(item["alike"], 0);
    assert_eq!(item["tried"], "2026-11-18T11:06:40Z");
    let candidates = item["candidates"].as_array().unwrap();
    assert!(candidates.len() >= 2, "{candidates:?}");
    // "The Beast" (2019) and "Beast" (2019) score alike: the same title
    // once an article is left out, and a year seven off: neither is taken,
    // even by the title alone.
    let best = &candidates[0];
    assert_eq!(best["provider"], "tmdb");
    assert!(matches!(best["id"].as_str(), Some("1094473" | "1180221")), "{best}");
    assert_eq!(best["score"], candidates[1]["score"]);
    assert_eq!(best["year"], 2019);
    assert_eq!((best["same_title"].as_bool(), best["years_off"].as_u64()), (Some(true), Some(7)));
    let reasons: Vec<(&str, bool)> = best["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["kind"].as_str().unwrap(), r["good"].as_bool().unwrap()))
        .collect();
    assert_eq!(reasons, vec![("title_same", true), ("year_off", false)]);
    // Served through Bosh, as the candidate search's are.
    let poster = best["poster"].as_str().unwrap();
    assert_eq!(poster, format!("/api/v1/metadata/posters/tmdb/poster{}.jpg", best["id"].as_str().unwrap()));
    let beast = candidates.iter().find(|c| c["id"] == "829402").unwrap();
    assert_eq!(beast["reasons"][1], json!({ "kind": "year_off", "good": false, "years_off": 10 }));

    // One library's, or another's.
    let only = s.get(&format!("/api/v1/libraries/needs-match?library={}", s.library)).await;
    assert_eq!(only["total"], 1);
    let other = s.get(&format!("/api/v1/libraries/needs-match?library={}", Uuid::from_u128(77))).await;
    assert_eq!(other["total"], 0);

    // Nothing waits for a provider while there's one.
    assert!(item.get("waiting_for").is_none(), "{item}");
    s.connections.close_all().await;
    let list = s.get("/api/v1/libraries/needs-match").await;
    assert_eq!(list["items"][0]["waiting_for"], "provider", "{list}");
}

#[tokio::test]
async fn a_close_call_is_listed_with_what_settled_it_until_its_said_right() {
    let s = server(OWNER).await;
    let part = NewPart {
        file: FileFacts {
            path: "Wish (2023)/Wish (2023) Remux-1080p.mkv".into(),
            size: 20,
            modified: None,
            version: None,
            fingerprint: Some(vec![2; 8]),
        },
        position: 0,
    };
    let guess =
        Guess { kind: "movie", title: "Wish".into(), year: Some(2023), ids: Vec::new(), edition: None, episode: None };
    let wish = s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    // The probe has tried its file: the tie isn't held for it.
    s.write("UPDATE files SET probe_tries = 1 WHERE path LIKE 'Wish%'").await;
    assert_eq!(s.matcher.match_library(s.library, || false).await.unwrap().matched, 1);
    assert_eq!(s.get("/api/v1/libraries/needs-match").await["total"], 1, "only Beast waits");

    let list = s.get("/api/v1/libraries/close-calls").await;
    assert_eq!(list["total"], 1, "{list}");
    let item = &list["items"][0];
    assert_eq!(item["id"], wish.to_string());
    assert_eq!((item["title"].as_str(), item["year"].as_i64()), (Some("Wish"), Some(2023)));
    assert_eq!(item["path"], "/movies/Wish (2023)/Wish (2023) Remux-1080p.mkv");
    assert_eq!(item["parsed"]["year"], 2023);
    assert_eq!(item["settled"], "votes");
    assert_eq!(item["matched"], "2026-11-18T11:06:40Z");
    assert_eq!((item["chosen"]["id"].as_str(), item["chosen"]["votes"].as_u64()), (Some("1022796"), Some(2400)));
    assert_eq!(item["chosen"]["poster"], "/api/v1/metadata/posters/tmdb/poster1022796.jpg");
    assert_eq!(item["runners_up"][0]["id"], "1136496");
    assert_eq!(item["runners_up"][0]["votes"], 3);
    let other = s.get(&format!("/api/v1/libraries/close-calls?library={}", Uuid::from_u128(77))).await;
    assert_eq!(other["total"], 0);

    let call = item["call"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/libraries/close-calls/{call}/right");
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 0);
    let again = s.send(Method::POST, &uri, None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.origin(wish).await, "provider", "still matched");
}

/// Wish (2023) twice: a copy whose name gives Disney's TMDB id, matched
/// for sure, and another matched by a close call into the same work. The
/// work, the copy named by its id, and the one the close call matched.
async fn wish_twice(s: &Server) -> (Uuid, Uuid, Uuid) {
    let add = async |path: &str, n: u8, ids: Vec<(&'static str, String)>| {
        let part = NewPart {
            file: FileFacts {
                path: path.into(),
                size: 20,
                modified: None,
                version: None,
                fingerprint: Some(vec![n; 8]),
            },
            position: 0,
        };
        let guess = Guess { kind: "movie", title: "Wish".into(), year: Some(2023), ids, edition: None, episode: None };
        s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap()
    };
    let work = add("Wish (2023) {tmdb-1022796}/Wish.mkv", 2, vec![("tmdb", "1022796".to_owned())]).await;
    s.write("UPDATE files SET probe_tries = 1 WHERE path LIKE 'Wish%'").await;
    assert_eq!(s.matcher.match_library(s.library, || false).await.unwrap().matched, 1);
    let other = add("Wish (2023)/Wish (2023) Remux-1080p.mkv", 3, Vec::new()).await;
    s.write("UPDATE files SET probe_tries = 1 WHERE path LIKE 'Wish%'").await;
    assert_eq!(s.matcher.match_library(s.library, || false).await.unwrap().merged, 1);
    assert_eq!(s.copies_of(other).await, [], "the work it was made for went");
    let copies = s.copies_of(work).await;
    assert_eq!(copies.len(), 2, "{copies:?}");
    let copy = |at: &str| copies.iter().find(|c| c.1.starts_with(at)).unwrap().0;
    (work, copy("Wish (2023) {"), copy("Wish (2023)/"))
}

impl Server {
    /// `work`'s copies: id, first file's path, and whether the owner placed it.
    async fn copies_of(&self, work: Uuid) -> Vec<(Uuid, String, bool)> {
        sqlx::query_as(
            "SELECT c.id, f.path, c.work_by_owner FROM copies c JOIN copy_parts p ON p.copy_id = c.id
             JOIN files f ON f.id = p.file_id WHERE c.work_id = ?1 ORDER BY f.path",
        )
        .bind(work)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }

    async fn work_of(&self, copy: Uuid) -> Uuid {
        sqlx::query_scalar("SELECT work_id FROM copies WHERE id = ?1")
            .bind(copy)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_close_call_into_a_work_matched_already_is_listed_and_said_right_for_its_copy_alone() {
    let s = server(OWNER).await;
    let (work, sure, close) = wish_twice(&s).await;
    let list = s.get("/api/v1/libraries/close-calls").await;
    assert_eq!(list["total"], 1, "{list}");
    let item = &list["items"][0];
    assert_eq!(item["id"], work.to_string());
    assert_eq!(item["path"], "/movies/Wish (2023)/Wish (2023) Remux-1080p.mkv", "the copy it matched");
    assert_eq!(item["settled"], "votes");

    let call = item["call"].as_str().unwrap();
    let uri = format!("/api/v1/libraries/close-calls/{call}/right");
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 0);
    let placed: Vec<(Uuid, bool)> = s.copies_of(work).await.into_iter().map(|c| (c.0, c.2)).collect();
    assert!(placed.contains(&(close, true)), "{placed:?}");
    assert!(placed.contains(&(sure, false)), "only the copy matched is pinned: {placed:?}");
}

#[tokio::test]
async fn choosing_another_for_a_close_call_moves_its_copy_alone() {
    let s = server(OWNER).await;
    let (work, sure, close) = wish_twice(&s).await;
    let list = s.get("/api/v1/libraries/close-calls").await;
    let call = list["items"][0]["call"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/libraries/close-calls/{call}/match");

    let refused = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "nine" }))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let none = format!("/api/v1/libraries/close-calls/{}/match", Uuid::from_u128(77));
    let none = s.send(Method::POST, &none, Some(json!({ "provider": "tmdb", "id": "1136496" }))).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);

    let chosen = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1136496" }))).await;
    assert_eq!(chosen.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 0);
    // The copy matched sure stays, with the work and what it has.
    assert_eq!(s.work_of(sure).await, work);
    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap();
    assert!(facts.ids.contains(&("tmdb".to_owned(), "1022796".to_owned())), "{:?}", facts.ids);
    assert_eq!(s.copies_of(work).await.len(), 1);
    // The other went to a work of its own, the one chosen, as the owner's.
    let moved = s.work_of(close).await;
    assert_ne!(moved, work);
    let facts = s.catalog.work_facts(&[moved]).await.unwrap().remove(&moved).unwrap();
    assert!(facts.ids.contains(&("tmdb".to_owned(), "1136496".to_owned())), "{:?}", facts.ids);
    assert!(s.copies_of(moved).await[0].2, "the owner's choice");
    // Asked again, it's gone.
    let again = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1136496" }))).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_choice_for_a_close_call_leaves_a_copy_gone_for_now_where_it_was() {
    let s = server(OWNER).await;
    let (work, sure, close) = wish_twice(&s).await;
    let call = s.get("/api/v1/libraries/close-calls").await["items"][0]["call"].as_str().unwrap().to_owned();
    // The copy matched sure is missing, its folder not holding: it may come
    // back, still Wish, so the copy the close call matched leaves it.
    s.write("UPDATE files SET missing_since = 1 WHERE path LIKE 'Wish (2023) {%'").await;
    let uri = format!("/api/v1/libraries/close-calls/{call}/match");
    let chosen = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1136496" }))).await;
    assert_eq!(chosen.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.work_of(sure).await, work);
    assert_ne!(s.work_of(close).await, work);
    let facts = s.catalog.work_facts(&[work]).await.unwrap().remove(&work).unwrap();
    assert_eq!(facts.ids, [("tmdb".to_owned(), "1022796".to_owned())]);
}

#[tokio::test]
async fn a_shows_close_call_is_said_right_for_the_show() {
    let s = server(OWNER).await;
    s.write(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (x'000000000000000000000000000000aa', 'show', x'000000000000000000000000000000aa', 'en', 'S', 's',
                 'provider', 0)",
    )
    .await;
    s.write(
        "INSERT INTO match_close_calls (id, work_id, decided, provider, settled, chosen)
         VALUES (x'000000000000000000000000000000bb', x'000000000000000000000000000000aa', 1, 'tmdb', 'votes',
                 '{\"id\": \"1\", \"title\": \"S\"}')",
    )
    .await;
    let call = Uuid::from_u128(0xbb);
    let uri = format!("/api/v1/libraries/close-calls/{call}/right");
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    let by_owner: bool = sqlx::query_scalar("SELECT match_by_owner FROM works WHERE id = ?1")
        .bind(Uuid::from_u128(0xaa))
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(by_owner, "the show is the owner's match");
}

#[tokio::test]
async fn a_close_call_whose_copy_has_gone_isnt_listed_and_one_said_right_isnt_chosen_for() {
    let s = server(OWNER).await;
    let (_, _, close) = wish_twice(&s).await;
    let call = s.get("/api/v1/libraries/close-calls").await["items"][0]["call"].as_str().unwrap().to_owned();
    s.write("UPDATE files SET missing_since = 1 WHERE path LIKE 'Wish (2023)/%'").await;
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 0, "its copy counts as none");
    let right = s.send(Method::POST, &format!("/api/v1/libraries/close-calls/{call}/right"), None).await;
    assert_eq!(right.status(), StatusCode::NOT_FOUND, "nor answered");
    s.write("UPDATE files SET missing_since = NULL").await;
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 1, "back");

    // Said right as a choice for it waits on the provider: the choice finds
    // it settled, and leaves the copy where the owner said.
    let right = format!("/api/v1/libraries/close-calls/{call}/right");
    let of = s.catalog.close_call_of(call.parse().unwrap()).await.unwrap().unwrap();
    assert_eq!(s.send(Method::POST, &right, None).await.status(), StatusCode::NO_CONTENT);
    let revision = s.catalog.work_revision(of.work).await.unwrap().unwrap();
    let found = catalog::Metadata { ids: vec![("tmdb".into(), "1136496".into())], ..Default::default() };
    let written = s.catalog.write_copy_metadata(of.work, revision, close, "tmdb", &found).await.unwrap();
    assert_eq!(written, catalog::Written::Stale);
    assert_eq!(s.work_of(close).await, of.work);
}

#[tokio::test]
async fn choosing_another_for_a_works_only_copy_matches_the_work_again() {
    let s = server(OWNER).await;
    let part = NewPart {
        file: FileFacts {
            path: "Wish (2023)/Wish.mkv".into(),
            size: 20,
            modified: None,
            version: None,
            fingerprint: Some(vec![2; 8]),
        },
        position: 0,
    };
    let guess =
        Guess { kind: "movie", title: "Wish".into(), year: Some(2023), ids: Vec::new(), edition: None, episode: None };
    let wish = s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    s.write("UPDATE files SET probe_tries = 1 WHERE path LIKE 'Wish%'").await;
    assert_eq!(s.matcher.match_library(s.library, || false).await.unwrap().matched, 1);
    let list = s.get("/api/v1/libraries/close-calls").await;
    let call = list["items"][0]["call"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/libraries/close-calls/{call}/match");
    let chosen = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1136496" }))).await;
    assert_eq!(chosen.status(), StatusCode::NO_CONTENT);
    let facts = s.catalog.work_facts(&[wish]).await.unwrap().remove(&wish).unwrap();
    assert_eq!(facts.ids, [("tmdb".to_owned(), "1136496".to_owned())], "the same work, matched again");
    assert!(s.copies_of(wish).await[0].2);
    assert_eq!(s.get("/api/v1/libraries/close-calls").await["total"], 0);
}

#[tokio::test]
async fn searching_again_and_entering_an_id_give_candidates_with_why() {
    let s = server(OWNER).await;
    let library = s.library;
    let found = s.get(&format!("/api/v1/metadata/candidates?title=Heat&year=1995&library={library}")).await;
    let heat = &found["items"][0];
    assert_eq!(heat["id"], "949", "{found}");
    assert_eq!(heat["reasons"], json!([{ "kind": "title_same", "good": true }, { "kind": "year_same", "good": true }]));
    assert_eq!(heat["poster"], "/api/v1/metadata/posters/tmdb/poster949.jpg");
    // A search is the provider's answer now: what's kept for the work
    // waiting stays.
    let list = s.get("/api/v1/libraries/needs-match").await;
    assert_ne!(list["items"][0]["candidates"][0]["id"], "949");
    for bad in ["title=%20", "title=Beast&year=12", "year=1995"] {
        let answer = s.send(Method::GET, &format!("/api/v1/metadata/candidates?{bad}"), None).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }

    let found = s.get(&format!("/api/v1/metadata/candidates?provider=imdb&id=tt0113277&library={library}")).await;
    assert_eq!(found["items"][0]["id"], "949", "{found}");
    assert_eq!(found["items"][0]["reasons"], json!([{ "kind": "entered", "good": true }]));
    // An id TMDB doesn't know says so.
    let answer = s.send(Method::GET, "/api/v1/metadata/candidates?provider=tmdb&id=424242", None).await;
    assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(answer).await["details"]["fields"]["id"], "TMDB has no movie with that id.");
    let answer = s.send(Method::GET, "/api/v1/metadata/candidates?provider=imdb&id=tt9999999", None).await;
    assert_eq!(json(answer).await["details"]["fields"]["id"], "TMDB has no movie with that IMDb id.");
    for bad in ["provider=tvdb&id=1", "provider=imdb&id=949", "provider=tmdb"] {
        let answer = s.send(Method::GET, &format!("/api/v1/metadata/candidates?{bad}"), None).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
}

#[tokio::test]
async fn a_choice_is_the_owners_and_kept() {
    let s = server(OWNER).await;
    let uri = format!("/api/v1/works/{}/match", s.beast);
    let answer = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "424242" }))).await;
    assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY, "TMDB has no such movie");
    let answer = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1094473", "alike": true }))).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await, json!({ "work": s.beast.to_string(), "merged": false, "alike": 0 }));
    assert_eq!(s.origin(s.beast).await, "provider");
    let by_owner: Vec<bool> = sqlx::query_scalar("SELECT work_by_owner FROM copies WHERE work_id = ?")
        .bind(s.beast)
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert_eq!(by_owner, vec![true]);
    assert_eq!(s.get("/api/v1/libraries/needs-match").await["total"], 0);
    // And kept: matching passes it by.
    let matched = s.matcher.match_library(s.library, || false).await.unwrap();
    assert_eq!(matched.matched + matched.waiting, 0, "{matched:?}");
}

#[tokio::test]
async fn a_choice_goes_to_the_works_named_alike_in_its_folder() {
    let s = server(OWNER).await;
    // Another work waiting in Beast's folder, named as it is once folded,
    // and one in another folder.
    let mut others = Vec::new();
    for (path, print) in [("Beast (2026)/Beast.2026.Extras.mkv", 3), ("Elsewhere/Beast.2026.mkv", 4)] {
        let part = NewPart {
            file: FileFacts {
                path: path.into(),
                size: 30,
                modified: None,
                version: None,
                fingerprint: Some(vec![print; 8]),
            },
            position: 0,
        };
        let guess = Guess {
            kind: "movie",
            title: format!("Other {print}"),
            year: Some(2026),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        others.push(s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap());
    }
    s.write("UPDATE works SET title = 'BEAST!', year = 2026 WHERE title LIKE 'Other %'").await;
    let mut tx = s.db.write().await.unwrap();
    for other in &others {
        sqlx::query("INSERT INTO match_attempts (work_id, provider, tried, candidates) VALUES (?, 'tmdb', 1, '[]')")
            .bind(other)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();

    let list = s.get("/api/v1/libraries/needs-match").await;
    let alike = |id: Uuid| {
        list["items"].as_array().unwrap().iter().find(|i| i["id"] == id.to_string()).unwrap()["alike"].clone()
    };
    assert_eq!(alike(s.beast), 1, "{list}");
    assert_eq!(alike(others[1]), 0);
    // One whose file has gone isn't listed, so it isn't offered either.
    s.write("UPDATE files SET missing_since = 1 WHERE path LIKE '%Extras.mkv'").await;
    assert_eq!(
        s.get("/api/v1/libraries/needs-match").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == s.beast.to_string())
            .unwrap()["alike"],
        0
    );
    s.write("UPDATE files SET missing_since = NULL").await;

    let uri = format!("/api/v1/works/{}/match", s.beast);
    let answer = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1094473", "alike": true }))).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["alike"], 1);
    let left = s.get("/api/v1/libraries/needs-match").await;
    let ids: Vec<&str> = left["items"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
    assert_eq!(ids, [others[1].to_string()], "the one elsewhere still waits");
}

#[tokio::test]
async fn a_choice_of_a_work_kept_apart_is_refused_and_its_candidates_stay() {
    let s = server(OWNER).await;
    let before = s.get("/api/v1/libraries/needs-match").await["items"][0]["candidates"].clone();
    assert!(before.as_array().is_some_and(|c| c.len() > 1), "{before}");
    // Another work is TMDB's 1180221 already, and the owner keeps the two
    // apart.
    let part = NewPart {
        file: FileFacts {
            path: "La Bete (2025)/La.Bete.mkv".into(),
            size: 20,
            modified: None,
            version: None,
            fingerprint: Some(vec![2; 8]),
        },
        position: 0,
    };
    let guess = Guess {
        kind: "movie",
        title: "La Bete".into(),
        year: Some(2025),
        ids: vec![("tmdb", "1180221".into())],
        edition: None,
        episode: None,
    };
    let other = s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    let (low, high) = if s.beast < other { (s.beast, other) } else { (other, s.beast) };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO works_apart (work_a, work_b) VALUES (?, ?)")
        .bind(low)
        .bind(high)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let uri = format!("/api/v1/works/{}/match", s.beast);
    let answer = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1180221" }))).await;
    assert_eq!(answer.status(), StatusCode::CONFLICT);
    let list = s.get("/api/v1/libraries/needs-match").await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["id"] == s.beast.to_string()).unwrap().clone();
    assert_eq!(item["candidates"], before, "another can still be chosen");
}

/// A work matched into one already chosen in another library tells that
/// library too: what it lists changed.
#[tokio::test]
async fn a_match_merged_into_a_work_elsewhere_tells_that_library() {
    let s = server(OWNER).await;
    let other = s.second_library().await;
    let part = NewPart {
        file: FileFacts {
            path: "The Beast (2019)/The.Beast.2160p.mkv".into(),
            size: 30,
            modified: None,
            version: None,
            fingerprint: Some(vec![3; 8]),
        },
        position: 0,
    };
    let guess = Guess {
        kind: "movie",
        title: "The Beast".into(),
        year: Some(2019),
        ids: vec![("tmdb", "1094473".into())],
        edition: None,
        episode: None,
    };
    let into = s.catalog.add_copy(other.locations[0].id, vec![part], &guess).await.unwrap();
    let mut events = s.send(Method::GET, "/api/v1/events", None).await.into_body();
    let mut kids = s.member_seeing(other.library.id).await;
    let mut others = s.api.hub().library_changes();

    let uri = format!("/api/v1/works/{}/match", s.beast);
    let answer = s.send(Method::POST, &uri, Some(json!({ "provider": "tmdb", "id": "1094473" }))).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["work"], into.to_string());
    let told = told_until(&mut events, "event: works_changed\n").await;
    assert_eq!(told.matches("event: ").count(), 1, "one event for both: {told}");
    let mut both = [s.library, other.library.id];
    both.sort_unstable();
    assert!(told.contains(&format!(r#""libraries":["{}","{}"]"#, both[0], both[1])), "{told}");
    // One who sees only the library merged into hears of that alone, and
    // of no title.
    let told = told_until(&mut kids, "event: works_changed\n").await;
    assert!(told.contains(&other.library.id.to_string()) && !told.contains(&s.library.to_string()), "{told}");
    assert!(!told.contains(&s.beast.to_string()) && !told.contains(&into.to_string()), "{told}");
    // Jellyfin apps are told of both, as before.
    assert_eq!([others.try_recv().unwrap(), others.try_recv().unwrap()], both);
}

#[tokio::test]
async fn a_work_made_the_owners_own_is_told_to_every_library_it_is_in() {
    let s = server(OWNER).await;
    let other = s.second_library().await;
    let wedding = s.wedding_in_both(&other).await;
    s.write("UPDATE files SET probe_tries = 1").await;
    s.matcher.match_library(s.library, || false).await.unwrap();
    let mut events = s.send(Method::GET, "/api/v1/events", None).await.into_body();
    let mut kids = s.member_seeing(other.library.id).await;
    let mut others = s.api.hub().library_changes();
    let uri = format!("/api/v1/libraries/needs-match/{wedding}/own");
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    let told = told_until(&mut events, "event: works_changed\n").await;
    assert_eq!(told.matches("event: ").count(), 1, "{told}");
    assert!(told.contains(&s.library.to_string()) && told.contains(&other.library.id.to_string()), "{told}");
    let told = told_until(&mut kids, "event: works_changed\n").await;
    assert!(told.contains(&other.library.id.to_string()) && !told.contains(&s.library.to_string()), "{told}");
    let mut heard = [others.try_recv().unwrap(), others.try_recv().unwrap()];
    heard.sort_unstable();
    let mut both = [s.library, other.library.id];
    both.sort_unstable();
    assert_eq!(heard, both, "Jellyfin apps too");
}

/// Editing a title's details or labels, or choosing its pictures, tells open pages
/// and Jellyfin apps of every library it's in, each profile of those it
/// sees alone.
#[tokio::test]
async fn an_edited_work_is_told_to_every_library_it_is_in() {
    let edits = [
        (Method::PATCH, "fields", json!({ "set": { "title": "Our Day" } })),
        (Method::PUT, "artwork/poster", json!({ "option": null })),
        (Method::PATCH, "artwork", json!({ "choose": { "poster": null } })),
        (Method::PUT, "labels", json!({ "labels": ["Family"] })),
    ];
    for (method, path, body) in edits {
        let s = server(OWNER).await;
        let other = s.second_library().await;
        let wedding = s.wedding_in_both(&other).await;
        let mut events = s.send(Method::GET, "/api/v1/events", None).await.into_body();
        let mut kids = s.member_seeing(other.library.id).await;
        let mut others = s.api.hub().library_changes();

        // Nothing edited, or refused: nothing told.
        for (body, status) in [(json!({}), 200), (json!({ "set": { "date": "soon" } }), 422)] {
            let answer = s.send(Method::PATCH, &format!("/api/v1/works/{wedding}/fields"), Some(body)).await;
            assert_eq!(answer.status(), status);
        }
        let nothing = json!({ "choose": {} });
        let answer = s.send(Method::PATCH, &format!("/api/v1/works/{wedding}/artwork"), Some(nothing)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        assert!(others.try_recv().is_err());

        let answer = s.send(method.clone(), &format!("/api/v1/works/{wedding}/{path}"), Some(body)).await;
        assert!(answer.status().is_success(), "{method} {path}: {}", answer.status());
        let mut both = [s.library, other.library.id];
        both.sort_unstable();
        let told = told_until(&mut events, "event: works_changed\n").await;
        assert_eq!(told.matches("event: ").count(), 1, "{method} {path}: {told}");
        assert!(told.contains(&both[0].to_string()) && told.contains(&both[1].to_string()), "{told}");
        let told = told_until(&mut kids, "event: works_changed\n").await;
        assert!(told.contains(&other.library.id.to_string()) && !told.contains(&s.library.to_string()), "{told}");
        let mut heard = [others.try_recv().unwrap(), others.try_recv().unwrap()];
        heard.sort_unstable();
        assert_eq!(heard, both, "Jellyfin apps too");

        // The next, soon after, waits to be told with those that follow.
        let told = s.api.hub().latest();
        for label in ["Kids", "Teens"] {
            let labels = Some(json!({ "labels": [label] }));
            let answer = s.send(Method::PUT, &format!("/api/v1/works/{wedding}/labels"), labels).await;
            assert_eq!(answer.status(), StatusCode::OK);
        }
        assert_eq!(s.api.hub().latest(), told, "{method} {path}: not one each");
    }
}

#[tokio::test]
async fn a_work_made_the_owners_own_keeps_its_name_and_isnt_asked_again() {
    let s = server(OWNER).await;
    let uri = format!("/api/v1/libraries/needs-match/{}/own", s.beast);
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.origin(s.beast).await, "owners_own");
    assert_eq!(s.get("/api/v1/libraries/needs-match").await["total"], 0);
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NOT_FOUND);
    // Matching passes it by from now on.
    let matched = s.matcher.match_library(s.library, || false).await.unwrap();
    assert_eq!(matched.waiting + matched.matched, 0, "{matched:?}");
    let _ = &s.connections;
}

#[tokio::test]
async fn a_candidates_poster_is_only_one_the_provider_names() {
    let s = server(OWNER).await;
    // One served before is read from the blob store: the fake's addresses
    // aren't on the public internet, so it's kept here by hand.
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0".to_vec();
    let hash = s.blobs.put(png.clone()).await.unwrap();
    s.catalog.keep_candidate_poster("tmdb", "poster949.jpg", &hash).await.unwrap();
    let answer = s.send(Method::GET, "/api/v1/metadata/posters/tmdb/poster949.jpg", None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "image/png");
    assert_eq!(answer.into_body().collect().await.unwrap().to_bytes().to_vec(), png);

    // Only a picture's name, for the provider that's connected: never an
    // address of the asker's.
    for missing in [
        "/api/v1/metadata/posters/tvdb/poster949.jpg",
        "/api/v1/metadata/posters/tmdb/.hidden",
        "/api/v1/metadata/posters/tmdb/a%2Fb.jpg",
        "/api/v1/metadata/posters/tmdb/a%3Fb.jpg",
    ] {
        assert_eq!(s.send(Method::GET, missing, None).await.status(), StatusCode::NOT_FOUND, "{missing}");
    }
}

#[tokio::test]
async fn files_with_problems_say_why_and_can_be_tried_again() {
    let s = server(OWNER).await;
    assert_eq!(s.get("/api/v1/libraries/problems").await, json!({ "items": [], "total": 0 }));
    let file: Uuid = sqlx::query_scalar("SELECT id FROM files").fetch_one(s.db.read()).await.unwrap();
    s.write(
        "UPDATE files SET probe_error = 'Invalid data found when processing input', probe_error_code = 'ffprobe',
             probe_version = 1",
    )
    .await;
    let list = s.get("/api/v1/libraries/problems").await;
    assert_eq!(list["total"], 1);
    let item = &list["items"][0];
    assert_eq!(item["id"], file.to_string());
    assert_eq!(item["kind"], "rejected");
    assert_eq!(item["reason"], "Invalid data found when processing input");
    assert_eq!(item["cause"], "ffprobe");
    assert_eq!(item["path"], "/movies/Beast (2026)/Beast.2026.1080p.WEB-DL.mkv");
    assert_eq!(item["library"]["name"], "Movies");
    assert_eq!(item["retrying"], false);
    assert!(item.get("needs_transcoder").is_none(), "it waits for a scan, or Try again: {item}");
    // Whether it's being tried, as a prober of a version takes files (this
    // server has none, so none is said here).
    let retrying = |version| {
        let catalog = s.catalog.clone();
        async move { catalog.problem_files(version).await.unwrap().items[0].retrying }
    };
    // A newer prober reads it again by itself.
    assert!(!retrying(Some(1)).await && retrying(Some(2)).await);

    let uri = format!("/api/v1/libraries/problems/{file}/retry");
    // Its folder offline, it can't be tried now.
    s.write("UPDATE locations SET reachable = 0").await;
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::CONFLICT);
    s.write("UPDATE locations SET reachable = 1").await;
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::ACCEPTED);
    // It stays, with its reason, until the probe has read it.
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!(item["reason"], "Invalid data found when processing input");
    assert!(retrying(Some(1)).await);
    assert_eq!(item["retrying"], false, "with no prober, nothing is being tried");
    assert_eq!(item["needs_transcoder"], true, "it's tried once there's one: {item}");
    // Not while its folder is offline, when the probe can't take it.
    s.write("UPDATE locations SET reachable = 0").await;
    assert!(!retrying(Some(1)).await);
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert!(item.get("needs_transcoder").is_none(), "a transcoder alone wouldn't try it: {item}");
    s.write("UPDATE locations SET reachable = 1").await;
    let probe: (Option<String>, Option<i64>) =
        sqlx::query_as("SELECT probe_error, probe_version FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(probe, (Some("Invalid data found when processing input".into()), None), "to be probed again");
    s.write("UPDATE files SET probe_error = NULL, probe_version = 1").await;
    // The server's own reason goes by its code, never as words.
    s.write("UPDATE files SET probe_error = 'its probe is too long', probe_error_code = 'probe_too_long'").await;
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!((item["kind"].as_str(), item["cause"].as_str()), (Some("rejected"), Some("probe_too_long")));
    assert!(item.get("reason").is_none(), "{item}");
    s.write("UPDATE files SET probe_error = 'Invalid data', probe_error_code = 'ffprobe'").await;
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!((item["cause"].as_str(), item["reason"].as_str()), (Some("ffprobe"), Some("Invalid data")));
    s.write("UPDATE files SET probe_error = NULL, probe_version = 1").await;
    assert_eq!(s.get("/api/v1/libraries/problems").await["total"], 0, "read");
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NOT_FOUND, "no problem now");

    // One that couldn't be opened just now.
    s.write("UPDATE files SET probe_version = NULL, probe_tries = 2, probe_retry_at = 1795000600000, probe_retry_seq = change_seq").await;
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!((item["kind"].as_str(), item["tries"].as_i64()), (Some("unreadable"), Some(2)));
    assert_eq!(item["retry_at"], "2026-11-18T11:16:40Z");
    assert!(item.get("reason").is_none());
    assert!(item.get("needs_transcoder").is_none(), "its wait isn't over: {item}");
    assert!(!retrying(Some(1)).await);
    // One an older prober read, which couldn't be opened since: Try again
    // leaves it that prober's until it's read.
    s.write("UPDATE files SET probe_version = 1, probe_retry_at = NULL").await;
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!(item["needs_transcoder"], true, "{item}");
    // The same of one it had rejected.
    s.write("UPDATE files SET probe_error = 'Invalid data', probe_error_code = 'ffprobe'").await;
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!(item["needs_transcoder"], true, "{item}");
    s.write("UPDATE files SET probe_error = NULL, probe_error_code = NULL").await;
    s.write("UPDATE files SET probe_version = NULL, probe_retry_at = 1795000600000").await;
    // Once its wait is over, it's due again.
    s.write("UPDATE files SET probe_retry_at = 1794999000000").await;
    assert!(retrying(Some(1)).await);
    s.write("UPDATE files SET probe_retry_at = 1795000600000").await;
    // Tried now, it keeps its count of tries until it's read, and failing
    // again counts on from there.
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::ACCEPTED);
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!(item["tries"], 2);
    assert!(item.get("retry_at").is_none(), "due now");
    assert_eq!(item["needs_transcoder"], true, "{item}");
    assert!(retrying(Some(1)).await);
    let due = s.catalog.files_to_probe(s.location, 1, None, 10).await.unwrap();
    assert_eq!(due.len(), 1);
    s.catalog.probe_later(&due[0]).await.unwrap();
    let item = s.get("/api/v1/libraries/problems").await["items"][0].clone();
    assert_eq!(item["tries"].as_i64(), Some(3));
    assert!(!retrying(Some(1)).await);
}

#[tokio::test]
async fn a_folder_says_how_it_finds_changes_and_an_offline_ones_files_can_be_forgotten() {
    let s = server(OWNER).await;
    let library = s.get(&format!("/api/v1/libraries/{}", s.library)).await;
    let folder = &library["locations"][0];
    assert_eq!(folder["files"], 1);
    assert_eq!(folder["watched"], false);
    assert_eq!(folder["walk_every_hours"], 6);
    assert!(folder.get("last_scanned").is_none() && folder.get("offline_since").is_none(), "{folder}");

    // Scanning a folder now, as Scan now does: what the probe rejected is
    // tried again.
    s.write("UPDATE files SET probe_error = 'Invalid data', probe_version = 1").await;
    let scan = format!("/api/v1/libraries/{}/locations/{}/scan", s.library, s.location);
    assert_eq!(s.send(Method::POST, &scan, None).await.status(), StatusCode::ACCEPTED);
    let versions: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT probe_version FROM files WHERE probe_error IS NOT NULL")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(versions, vec![None]);
    let elsewhere = format!("/api/v1/libraries/{}/locations/{}/scan", s.library, Uuid::from_u128(8));
    assert_eq!(s.send(Method::POST, &elsewhere, None).await.status(), StatusCode::NOT_FOUND);

    let forget = format!("/api/v1/libraries/{}/locations/{}/forget", s.library, s.location);
    assert_eq!(s.send(Method::POST, &forget, None).await.status(), StatusCode::CONFLICT, "it's online");
    s.catalog.set_scanned(s.location, 1_794_990_000_000).await.unwrap();
    s.catalog.set_reachable(s.location, false).await.unwrap();
    let folder = s.get(&format!("/api/v1/libraries/{}", s.library)).await["locations"][0].clone();
    assert_eq!(folder["reachable"], false);
    assert_eq!(folder["offline_since"], "2026-11-18T11:06:40Z");
    assert_eq!(folder["last_scanned"], "2026-11-18T08:20:00Z");

    let answer = s.send(Method::POST, &forget, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await, json!({ "files": 1 }));
    let folder = s.get(&format!("/api/v1/libraries/{}", s.library)).await["locations"][0].clone();
    assert_eq!(folder["files"], 0, "the folder stays, without its files");
    let elsewhere = format!("/api/v1/libraries/{}/locations/{}/forget", s.library, Uuid::from_u128(8));
    assert_eq!(s.send(Method::POST, &elsewhere, None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_librarys_scan_counts_its_files_past_it() {
    let s = server(OWNER).await;
    let scan = s.get(&format!("/api/v1/libraries/{}/scan", s.library)).await;
    assert_eq!((&scan["scanning"], &scan["first"]), (&json!(false), &json!(false)));
    assert!(scan.get("seconds_left").is_none());
    // Beast waits in Needs a match: identified as far as it goes, with
    // nothing to fetch.
    assert_eq!(
        (scan["files"].as_i64(), scan["identified"].as_i64(), scan["fetched"].as_i64()),
        (Some(1), Some(1), Some(1))
    );
    let missing = s.send(Method::GET, &format!("/api/v1/libraries/{}/scan", Uuid::from_u128(5)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

const BAD_LIMIT: &str = "`limit` must be a number from 1 to 200.";
const BAD_AFTER: &str = "That page's place can't be read: start from the first page.";

impl Server {
    /// The ids on each page of `uri`, `limit` a page, from `after`; each
    /// page but the last full, and the last without `next`. Each page counts
    /// `total`.
    async fn ids(&self, uri: &str, limit: usize, mut after: Option<String>, total: usize) -> Vec<String> {
        let sep = if uri.contains('?') { '&' } else { '?' };
        let mut seen = Vec::new();
        loop {
            let mut asked = format!("{uri}{sep}limit={limit}");
            if let Some(after) = &after {
                asked.push_str(&format!("&after={after}"));
            }
            let page = self.get(&asked).await;
            assert_eq!(page["total"].as_u64(), Some(total as u64), "{asked}: {page}");
            let items = page["items"].as_array().unwrap();
            seen.extend(items.iter().map(|i| i["id"].as_str().unwrap().to_owned()));
            match page.get("next").and_then(Value::as_str) {
                Some(next) => {
                    assert_eq!(items.len(), limit, "{asked}: {page}");
                    after = Some(next.to_owned());
                }
                None => {
                    assert!(items.len() <= limit);
                    return seen;
                }
            }
        }
    }

    /// The place a page of `uri`, `limit` long, ends at, and its ids.
    async fn first(&self, uri: &str, limit: usize) -> (Vec<String>, String) {
        let sep = if uri.contains('?') { '&' } else { '?' };
        let page = self.get(&format!("{uri}{sep}limit={limit}")).await;
        let ids = page["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap().to_owned()).collect();
        (ids, page["next"].as_str().unwrap().to_owned())
    }

    /// A work waiting, with a file of its own: its id.
    async fn waiting(&self, n: u8) -> Uuid {
        let part = NewPart {
            file: FileFacts {
                path: format!("Nothing {n} (2026)/Nothing {n}.mkv"),
                size: 10,
                modified: None,
                version: None,
                fingerprint: Some(vec![10 + n; 8]),
            },
            position: 0,
        };
        let guess = Guess {
            kind: "movie",
            title: format!("Nothing {n}"),
            year: Some(2026),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        let work = self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
        self.on("INSERT INTO match_attempts (work_id, tried, provider) VALUES (?1, 0, 'tmdb')", work, 0).await;
        work
    }

    /// `sql` run with `id` as ?1 and `n` as ?2, if it has one.
    async fn on(&self, sql: &'static str, id: Uuid, n: i64) {
        let mut tx = self.db.write().await.unwrap();
        let query = sqlx::query(sql).bind(id);
        let query = if sql.contains("?2") { query.bind(n) } else { query };
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

/// `seen` holds each once, and `kept` in its order.
fn each_once(seen: &[String], kept: &[String]) {
    let unique: std::collections::HashSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "doubled: {seen:?}");
    let in_order: Vec<&String> = seen.iter().filter(|id| kept.contains(id)).collect();
    assert_eq!(in_order, kept.iter().collect::<Vec<_>>());
}

#[tokio::test]
async fn the_lists_needing_attention_page_as_they_change() {
    let s = server(OWNER).await;
    for n in 1..=7 {
        s.waiting(n).await;
    }
    // Most added at once: ties on when, then by id.
    s.write("UPDATE library_works SET added = added + 1 WHERE work_id IN (SELECT work_id FROM library_works ORDER BY work_id LIMIT 3)").await;
    let uri = "/api/v1/libraries/needs-match";
    let whole = s.ids(uri, 200, None, 8).await;
    assert_eq!(whole.len(), 8);
    for limit in [1, 3, 5] {
        assert_eq!(s.ids(uri, limit, None, 8).await, whole, "by {limit}");
    }
    assert_eq!(s.ids(&format!("{uri}?library={}", s.library), 3, None, 8).await, whole);
    // The work a page ends on is matched, as is one not seen yet, and
    // another comes to wait.
    let (seen, next) = s.first(uri, 3).await;
    for id in [&seen[2], &whole[5]] {
        s.on("DELETE FROM match_attempts WHERE work_id = ?1", id.parse().unwrap(), 0).await;
    }
    s.waiting(8).await;
    let mut all = seen.clone();
    all.extend(s.ids(uri, 3, Some(next), 7).await);
    let kept: Vec<String> = whole.iter().filter(|id| **id != whole[5]).cloned().collect();
    each_once(&all, &kept);
    assert!(!all.contains(&whole[5]));

    // Five are matched by a close call, three at the same time.
    let matched: Vec<String> = kept[..5].to_vec();
    for (n, id) in matched.iter().enumerate() {
        let work: Uuid = id.parse().unwrap();
        s.on("UPDATE works SET origin = 'provider' WHERE id = ?1", work, 0).await;
        s.on(
            "INSERT INTO match_close_calls (id, copy_id, decided, provider, settled, chosen)
             SELECT ?1, id, ?2, 'tmdb', 'votes', '{\"id\": \"1\", \"title\": \"Something\"}'
             FROM copies WHERE work_id = ?1",
            work,
            1_795_000_000_000 + i64::try_from(n.min(2)).unwrap(),
        )
        .await;
    }
    let uri = "/api/v1/libraries/close-calls";
    let whole = s.ids(uri, 200, None, 5).await;
    let mut expected = matched.clone();
    let decided = |id: &String| matched.iter().position(|m| m == id).unwrap().min(2);
    expected.sort_by_key(|id| std::cmp::Reverse((decided(id), id.parse::<Uuid>().unwrap())));
    assert_eq!(whole, expected, "the latest first, then by id");
    for limit in [1, 2, 4] {
        assert_eq!(s.ids(uri, limit, None, 5).await, whole, "by {limit}");
    }
    let (seen, next) = s.first(uri, 2).await;
    s.on("DELETE FROM match_close_calls WHERE id = ?1", seen[1].parse().unwrap(), 0).await;
    let mut all = seen.clone();
    all.extend(s.ids(uri, 2, Some(next), 4).await);
    each_once(&all, &whole);

    // Every file a problem: by path, then id.
    s.write("UPDATE files SET probe_error = 'Invalid data', probe_version = 1").await;
    let uri = "/api/v1/libraries/problems";
    let whole = s.ids(uri, 200, None, 9).await;
    for limit in [1, 2, 4] {
        assert_eq!(s.ids(uri, limit, None, 9).await, whole, "by {limit}");
    }
    let (seen, next) = s.first(uri, 4).await;
    // The one it ends on is read, as is one not seen; another goes wrong.
    for id in [&seen[3], &whole[6]] {
        s.on("UPDATE files SET probe_error = NULL WHERE id = ?1", id.parse().unwrap(), 0).await;
    }
    let mut all = seen.clone();
    all.extend(s.ids(uri, 4, Some(next), 7).await);
    let kept: Vec<String> = whole.iter().filter(|id| **id != whole[6]).cloned().collect();
    each_once(&all, &kept);

    // Each list's `limit` and `after`.
    let history = format!("{}{}", "0".repeat(32), hex("12"));
    let set = format!("{}{}", "0".repeat(32), hex("\"x\""));
    for uri in ["/api/v1/libraries/needs-match", "/api/v1/libraries/close-calls", "/api/v1/libraries/problems"] {
        for limit in ["1", "200"] {
            s.get(&format!("{uri}?limit={limit}")).await;
        }
        for limit in ["0", "201", "-1"] {
            let response = s.send(Method::GET, &format!("{uri}?limit={limit}"), None).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri} {limit}");
            assert_eq!(json(response).await["message"], BAD_LIMIT);
        }
        let other = if uri.ends_with("problems") { &history } else { &set };
        for after in ["zz", "abc", "", other] {
            let response = s.send(Method::GET, &format!("{uri}?after={after}"), None).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri} {after}");
            assert_eq!(json(response).await["message"], BAD_AFTER);
        }
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}
