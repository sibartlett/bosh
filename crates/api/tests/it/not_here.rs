//! Titles that aren't here (automation.md#titles-that-arent-here): Search
//! everywhere, a title's page and poster, My List holding one, a person's
//! other work and More like this, for a profile with the whole server that
//! may request, once Radarr or Sonarr is added. TMDB is a local stand-in.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::Role;
use metadata_tmdb::fake::{FakeMovie, FakePart, FakePerson, FakeShow, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const KEY: &str = "0123456789abcdef0123456789abcdef";
/// The owner's main profile, an administrator's.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// Another profile of the owner's.
const GUEST: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(5), admin: true };
/// A member's main profile.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

/// Signed in as the profile the request's `x-as` header names.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("guest") => Some(GUEST),
            Some("sam") => Some(SAM),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

pub(crate) struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    pub(crate) fake: FakeTmdb,
    pub(crate) catalog: catalog::Catalog,
    pub(crate) connections: integrations::Connections,
    blobs: metadata::Blobs,
    api: Served,
    heat: Uuid,
}

/// A movie library with Heat, matched on TMDB, which knows Heat Wave and
/// The Heat Show too; the owner's household and Sam's.
pub(crate) async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(
        KEY,
        vec![
            FakeMovie {
                cast: &[(380, "Robert De Niro", "Neil McCauley")],
                popularity: 50.0,
                ..FakeMovie::new(949, "Heat", "1995-12-15")
            },
            FakeMovie { overview: "A hot summer.", popularity: 9.0, ..FakeMovie::new(500, "Heat Wave", "2003-07-01") },
            FakeMovie { popularity: 2.0, ..FakeMovie::new(501, "Ronin", "1998-09-25") },
            FakeMovie { popularity: 1.0, ..FakeMovie::new(502, "Tron", "1982-07-09") },
        ],
    )
    .await;
    // Matching Heat keeps these as they come with it.
    fake.set_related("movie", 949, &[500, 501], &[]);
    fake.add_show(
        FakeShow { popularity: 5.0, tvdb: Some(80_070), ..FakeShow::new(70, "The Heat Show", "2010-01-04") }
            .with_season(1, 6),
    );
    fake.add_person(FakePerson {
        id: 380,
        name: "Robert De Niro",
        biography: "An American actor.",
        birthday: "1943-08-17",
        place_of_birth: "New York City",
    });
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
    registry.register(Arc::new(radarr::Radarr)).unwrap();
    registry.register(Arc::new(sonarr::Sonarr)).unwrap();
    let connections = integrations::Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let local = sources_local::this_computer(&connections).await.unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Heat (1995).mkv"), b"heat").unwrap();
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: local, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone())
        .scan(library.locations[0].id, || false)
        .await
        .unwrap();
    metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone())
        .match_library(library.library.id, || false)
        .await
        .unwrap();
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in [(OWNER, "Owner", 1, 1), (GUEST, "Guest", 2, 0), (SAM, "Sam", 3, 1)] {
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
    let heat =
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM works WHERE title = 'Heat'").fetch_one(db.read()).await.unwrap();
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let hooks = automation::Hooks::new(context.clone(), db.clone());
    let automation = automation::Automation::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        None,
        hooks.clone(),
        automation::Timings::default(),
    );
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts::Accounts::new(context.clone(), db.clone()),
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(As),
    )
    .with_blobs(blobs.clone())
    .with_hooks(hooks)
    .with_automation(automation);
    Server { _dir: dir, _media: media, db, fake, catalog, connections, blobs, api: api.into(), heat }
}

impl Server {
    /// Radarr added, as somewhere requested titles go: the movies
    /// library's import target.
    pub(crate) async fn add_radarr(&self) {
        let radarr = self.connections.registry().get("radarr").unwrap().clone();
        let added = self
            .connections
            .store()
            .create(
                radarr.as_ref(),
                "Radarr",
                &[Role::Fulfiller],
                json!({ "address": "http://radarr.test:7878", "api_key": KEY }),
            )
            .await
            .unwrap();
        let library =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM libraries").fetch_one(self.db.read()).await.unwrap();
        let target = catalog::ImportTarget { connection: added.id, root_folder: None };
        assert!(self.catalog.set_import_target(library, Some(&target)).await.unwrap());
    }

    /// Radarr added by the owner, knowing `movies`, and the movies
    /// library's requests going to it.
    async fn take_requests(&self, movies: Vec<servarr::fake::FakeMovie>) -> servarr::fake::FakeServarr {
        let radarr = servarr::fake::FakeServarr::radarr(KEY, Context::system().now_ms(), movies).await;
        let settings = json!({ "address": radarr.address().as_str(), "api_key": KEY });
        let body = json!({ "integration": "radarr", "settings": settings });
        let added = self.send("owner", Method::POST, "/api/v1/connections", Some(body)).await;
        assert_eq!(added.status(), StatusCode::CREATED);
        let connection = json(added).await["connection"]["id"].as_str().unwrap().to_owned();
        let library =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM libraries").fetch_one(self.db.read()).await.unwrap();
        let uri = format!("/api/v1/libraries/{library}/import-target");
        self.ok("owner", Method::PUT, &uri, Some(json!({ "connection": connection }))).await;
        radarr
    }

    pub(crate) async fn send(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    pub(crate) async fn ok(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(who, method, uri, body).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn status(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> StatusCode {
        self.send(who, method, uri, body).await.status()
    }
}

pub(crate) async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

fn titles(list: &Value) -> Vec<&str> {
    list.as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn search_everywhere_finds_whats_not_here_for_those_who_may_request() {
    let s = server().await;
    let uri = "/api/v1/search/everywhere?q=heat";
    assert_eq!(s.status("owner", Method::GET, uri, None).await, StatusCode::FORBIDDEN, "nowhere to request yet");
    s.add_radarr().await;
    let asked = s.fake.requests();

    let found = s.ok("owner", Method::GET, uri, None).await;
    assert_eq!(titles(&found["items"]), ["Heat Wave", "The Heat Show"], "Heat is here, and people aren't titles");
    assert_eq!(s.fake.requests(), asked + 1, "one request to TMDB");
    let wave = &found["items"][0];
    assert_eq!((&wave["kind"], &wave["tmdb"], &wave["year"]), (&json!("movie"), &json!("500"), &json!(2003)));
    assert_eq!(wave["poster"], json!({ "address": "/api/v1/not-here/movie/500/poster" }));
    assert_eq!(found["items"][1]["kind"], "show");

    for who in ["guest", "sam"] {
        assert_eq!(s.status(who, Method::GET, uri, None).await, StatusCode::FORBIDDEN, "{who}");
    }
    assert_eq!(s.fake.requests(), asked + 1, "nor is TMDB asked for them");
    for bad in ["", "%20%20", &"x".repeat(201)] {
        let uri = format!("/api/v1/search/everywhere?q={bad}");
        assert_eq!(s.status("owner", Method::GET, &uri, None).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(s.status("owner", Method::GET, "/api/v1/search/everywhere", None).await, StatusCode::BAD_REQUEST);

    s.fake.set_down(true);
    assert_eq!(s.status("owner", Method::GET, uri, None).await, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_titles_page_is_fetched_once_and_one_here_names_its_work() {
    let s = server().await;
    s.add_radarr().await;
    let show = s.ok("owner", Method::GET, "/api/v1/not-here/show/70", None).await;
    assert_eq!(
        (&show["title"], &show["seasons"], &show["my_list"]),
        (&json!("The Heat Show"), &json!([1]), &json!(false))
    );
    let wave = s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    assert_eq!((&wave["overview"], &wave["date"]), (&json!("A hot summer."), &json!("2003-07-01")));
    let asked = s.fake.requests();
    s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    assert_eq!(s.fake.requests(), asked, "kept a week");
    // What's kept shows while TMDB is down; what isn't can't.
    s.fake.set_down(true);
    s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    assert_eq!(
        s.status("owner", Method::GET, "/api/v1/not-here/movie/502", None).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    s.fake.set_down(false);

    let here = s.send("owner", Method::GET, "/api/v1/not-here/movie/949", None).await;
    assert_eq!(here.status(), StatusCode::CONFLICT);
    assert_eq!(json(here).await["details"]["work"], s.heat.to_string());
    for missing in ["movie/404404", "person/380", "movie/abc", "movie/1234567890123"] {
        let uri = format!("/api/v1/not-here/{missing}");
        assert_eq!(s.status("owner", Method::GET, &uri, None).await, StatusCode::NOT_FOUND, "{missing}");
    }
    assert_eq!(s.status("sam", Method::GET, "/api/v1/not-here/movie/500", None).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_titles_poster_comes_through_the_server() {
    let s = server().await;
    s.add_radarr().await;
    s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    // The picture client reaches only the internet: the poster is kept as
    // if fetched.
    let (url, kept) = s.catalog.title_poster("movie", "500").await.unwrap().unwrap();
    assert_eq!((url.as_str(), kept), ("https://image.tmdb.org/t/p/w780/poster500.jpg", None));
    let png = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/public/favicon.png"))
        .unwrap_or_else(|_| b"\x89PNG\r\n\x1a\n".to_vec());
    let hash = s.blobs.put(png).await.unwrap();
    s.catalog.keep_title_poster("movie", "500", &url, &hash).await.unwrap();

    let page = s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    assert_eq!(
        page["poster"],
        json!({ "address": format!("/api/v1/not-here/movie/500/poster?v={hash}"), "hash": hash })
    );
    let poster = s.send("owner", Method::GET, "/api/v1/not-here/movie/500/poster", None).await;
    assert_eq!(poster.status(), StatusCode::OK);
    assert_eq!(s.status("sam", Method::GET, "/api/v1/not-here/movie/500/poster", None).await, StatusCode::NOT_FOUND);
    assert_eq!(s.status("owner", Method::GET, "/api/v1/not-here/movie/949/poster", None).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn my_list_holds_a_title_that_isnt_here() {
    let s = server().await;
    s.add_radarr().await;
    s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await;
    let uri = "/api/v1/not-here/movie/500/my-list";
    let put = s.ok("owner", Method::PUT, uri, Some(json!({ "listed": true }))).await;
    assert_eq!(put["listed"], true);
    assert_eq!(s.ok("owner", Method::GET, "/api/v1/not-here/movie/500", None).await["my_list"], true);
    s.ok("owner", Method::PUT, &format!("/api/v1/works/{}/my-list", s.heat), Some(json!({ "listed": true }))).await;

    let list = s.ok("owner", Method::GET, "/api/v1/my-list", None).await;
    assert_eq!(titles(&list["not_here"]), ["Heat Wave"]);
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "Heat, apart");
    // Home's My List row too, after its works.
    let home = s.ok("owner", Method::GET, "/api/v1/home", None).await;
    let row = home["rows"].as_array().unwrap().iter().find(|r| r["kind"] == "my_list").unwrap();
    assert_eq!(titles(&row["not_here"]), ["Heat Wave"], "{row}");
    assert_eq!(row["items"].as_array().unwrap().len(), 1);

    assert_eq!(s.status("owner", Method::PUT, uri, Some(json!({ "on": 1 }))).await, StatusCode::BAD_REQUEST);
    let here = "/api/v1/not-here/movie/949/my-list";
    assert_eq!(s.status("owner", Method::PUT, here, Some(json!({ "listed": true }))).await, StatusCode::CONFLICT);
    assert_eq!(s.status("sam", Method::PUT, uri, Some(json!({ "listed": true }))).await, StatusCode::NOT_FOUND);
    // One no list has named yet is fetched and kept first; one TMDB
    // doesn't know isn't there to hold.
    let unkept = "/api/v1/not-here/movie/502/my-list";
    assert_eq!(s.ok("owner", Method::PUT, unkept, Some(json!({ "listed": true }))).await["listed"], true);
    let unknown = "/api/v1/not-here/movie/9999/my-list";
    assert_eq!(s.status("owner", Method::PUT, unknown, Some(json!({ "listed": true }))).await, StatusCode::NOT_FOUND);
    let list = s.ok("owner", Method::GET, "/api/v1/my-list", None).await;
    let mut held = titles(&list["not_here"]);
    held.sort_unstable();
    assert_eq!(held, ["Heat Wave", "Tron"]);
    s.ok("owner", Method::PUT, unkept, Some(json!({ "listed": false }))).await;

    // Once it's here, My List holds the work.
    let library = sqlx::query_scalar::<_, Uuid>("SELECT id FROM libraries").fetch_one(s.db.read()).await.unwrap();
    let (wave, made) = s.catalog.work_for_title("movie", "500", library).await.unwrap().unwrap();
    assert!(made);
    let list = s.ok("owner", Method::GET, "/api/v1/my-list", None).await;
    assert!(list.get("not_here").is_none(), "{list}");
    let ids: Vec<&str> = list["items"].as_array().unwrap().iter().map(|w| w["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&wave.to_string().as_str()), "{list}");

    let taken =
        s.ok("owner", Method::PUT, "/api/v1/not-here/movie/501/my-list", Some(json!({ "listed": false }))).await;
    assert_eq!(taken["listed"], false, "Ronin, kept from Heat's match, was never in it");
}

#[tokio::test]
async fn a_persons_other_work_follows_whats_here() {
    let s = server().await;
    s.fake.set_credits(
        380,
        &[
            ("movie", 949, FakePart::Cast("Neil McCauley")),
            ("movie", 500, FakePart::Cast("Joe")),
            ("tv", 70, FakePart::Crew("Producer")),
        ],
    );
    let de_niro = sqlx::query_scalar::<_, Uuid>("SELECT id FROM people WHERE name = 'Robert De Niro'")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let uri = format!("/api/v1/people/{de_niro}");
    let theirs = s.ok("owner", Method::GET, &uri, None).await;
    assert!(theirs.get("not_here").is_none_or(|n| n.as_array().unwrap().is_empty()), "nowhere to request yet");

    s.add_radarr().await;
    let asked = s.fake.requests();
    let theirs = s.ok("owner", Method::GET, &uri, None).await;
    assert_eq!(s.fake.requests(), asked + 1, "their details and credits in one call");
    assert_eq!(theirs["works"].as_array().unwrap().len(), 1, "Heat, here");
    let other: Vec<(&str, &Value)> = theirs["not_here"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["title"]["title"].as_str().unwrap(), &t["roles"]))
        .collect();
    assert_eq!(
        other,
        [
            ("The Heat Show", &json!([{ "role": "producer" }])),
            ("Heat Wave", &json!([{ "role": "cast", "character": "Joe" }])),
        ]
    );
    s.ok("owner", Method::GET, &uri, None).await;
    assert_eq!(s.fake.requests(), asked + 1, "kept a week");

    let sams = s.ok("sam", Method::GET, &uri, None).await;
    assert!(sams.get("not_here").is_none_or(|n| n.as_array().unwrap().is_empty()));
}

#[tokio::test]
async fn more_like_this_gives_whats_not_here_after_whats_here() {
    let s = server().await;
    s.add_radarr().await;
    let uri = format!("/api/v1/works/{}/related", s.heat);
    let asked = s.fake.requests();
    let related = s.ok("owner", Method::GET, &uri, None).await;
    assert_eq!(titles(&related["not_here"]), ["Heat Wave", "Ronin"], "kept from Heat's match");
    let again = s.ok("owner", Method::GET, &format!("{uri}?limit=1"), None).await;
    assert_eq!(titles(&again["not_here"]), ["Heat Wave"]);
    assert_eq!(s.fake.requests(), asked, "asked for again only a week on");

    let sams = s.ok("sam", Method::GET, &uri, None).await;
    assert!(sams.get("not_here").is_none_or(|n| n.as_array().unwrap().is_empty()));
}

#[tokio::test]
async fn a_title_that_isnt_here_is_requested_by_its_tmdb_id() {
    let s = server().await;
    let ronin = servarr::fake::FakeMovie { tmdb: 501, imdb: "tt0122690", title: "Ronin", year: 1998 };
    let radarr = s.take_requests(vec![ronin]).await;
    let request = |who: &'static str, body: Value| s.send(who, Method::POST, "/api/v1/requests", Some(body));
    let code = |response: Response| async move {
        let status = response.status();
        (status, json(response).await)
    };

    // Not shown titles that aren't here: refused before anything's matched.
    for who in ["guest", "sam"] {
        let (status, body) = code(request(who, json!({ "tmdb": "949", "kind": "movie" })).await).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}");
        assert!(body.get("details").is_none(), "{who}: nothing of Heat");
    }
    for body in [
        json!({ "tmdb": "501" }),
        json!({ "tmdb": "501", "kind": "person" }),
        json!({ "tmdb": "0501", "kind": "movie" }),
        json!({ "tmdb": "501", "kind": "movie", "seasons": [1] }),
    ] {
        assert_eq!(request("owner", body.clone()).await.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, here) = code(request("owner", json!({ "tmdb": "949", "kind": "movie" })).await).await;
    assert_eq!((status, &here["code"]), (StatusCode::CONFLICT, &json!("already_here")));
    assert_eq!(here["details"]["work"], json!(s.heat), "request Heat by its work");
    let unkept = request("owner", json!({ "tmdb": "77", "kind": "movie" })).await;
    assert_eq!(unkept.status(), StatusCode::NOT_FOUND);

    // Ronin, kept from Heat's match and in the owner's list, is requested:
    // its work is made, matched at once, and My List holds it.
    s.ok("owner", Method::PUT, "/api/v1/not-here/movie/501/my-list", Some(json!({ "listed": true }))).await;
    let (status, made) = code(request("owner", json!({ "tmdb": "501", "kind": "movie" })).await).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let work = s.catalog.work_by_tmdb("movie", "501").await.unwrap().unwrap();
    assert_eq!(made["work"], json!(work));
    assert_eq!(made["title"], "Ronin");
    assert_eq!(radarr.movies().len(), 1, "sent to Radarr");
    let list = s.ok("owner", Method::GET, "/api/v1/my-list", None).await;
    assert!(list.get("not_here").is_none(), "{list}");
    let page = s.send("owner", Method::GET, "/api/v1/not-here/movie/501", None).await;
    assert_eq!(page.status(), StatusCode::CONFLICT, "here now");

    // Here by its request alone: refused while it's on its way, and asked
    // for again by that work once it came and went.
    let (status, going) = code(request("owner", json!({ "tmdb": "501", "kind": "movie" })).await).await;
    assert_eq!((status, &going["details"]["work"]), (StatusCode::CONFLICT, &json!(work)));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE wants SET state = 'met', ended = 7000").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, again) = code(request("owner", json!({ "tmdb": "501", "kind": "movie" })).await).await;
    assert_eq!((status, &again["id"]), (StatusCode::CREATED, &made["id"]), "{again}");
    assert_eq!(again["state"], "requested");

    let remove = format!("/api/v1/requests/{}", made["id"].as_str().unwrap());
    assert_eq!(s.send("owner", Method::DELETE, &remove, None).await.status(), StatusCode::NO_CONTENT);
    let page = s.ok("owner", Method::GET, "/api/v1/not-here/movie/501", None).await;
    assert_eq!(page["my_list"], true);
    // In no library now, it's matched as the one it goes to asks: a French
    // one by now.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE libraries SET language = 'fr', country = 'FR'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, again) = code(request("owner", json!({ "tmdb": "501", "kind": "movie" })).await).await;
    assert_eq!(status, StatusCode::CREATED, "{again}");
    assert_eq!(again["work"], json!(work));
    assert_eq!(radarr.movies().len(), 1);
    let language: String =
        sqlx::query_scalar("SELECT language FROM works WHERE id = ?1").bind(work).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(language, "fr");

    // A request that fails takes back the work it made: Tron, which Radarr
    // doesn't know, goes back to being a title in My List.
    s.ok("owner", Method::GET, "/api/v1/not-here/movie/502", None).await;
    s.ok("owner", Method::PUT, "/api/v1/not-here/movie/502/my-list", Some(json!({ "listed": true }))).await;
    let failed = request("owner", json!({ "tmdb": "502", "kind": "movie" })).await;
    assert_eq!(failed.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(s.catalog.work_by_tmdb("movie", "502").await.unwrap(), None, "taken back");
    let list = s.ok("owner", Method::GET, "/api/v1/my-list", None).await;
    assert_eq!(titles(&list["not_here"]), ["Tron"]);
}

#[tokio::test]
async fn a_show_that_isnt_here_is_requested_with_its_episodes() {
    let s = server().await;
    s.take_requests(Vec::new()).await;
    let media = tempfile::tempdir().unwrap();
    let local = sources_local::this_computer(&s.connections).await.unwrap();
    let shows = s
        .catalog
        .add_library(NewLibrary {
            name: "Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: local, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let series = servarr::fake::FakeSeries {
        tvdb: 80_070,
        tmdb: 70,
        title: "The Heat Show",
        year: 2010,
        seasons: vec![(1, vec![Some(1_262_563_200_000); 6])],
    };
    let sonarr = servarr::fake::FakeServarr::sonarr(KEY, Context::system().now_ms(), vec![series]).await;
    let settings = json!({ "address": sonarr.address().as_str(), "api_key": KEY });
    let body = json!({ "integration": "sonarr", "settings": settings });
    let added = s.send("owner", Method::POST, "/api/v1/connections", Some(body)).await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let connection = json(added).await["connection"]["id"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/libraries/{}/import-target", shows.library.id);
    s.ok("owner", Method::PUT, &uri, Some(json!({ "connection": connection }))).await;

    s.ok("owner", Method::GET, "/api/v1/not-here/show/70", None).await;
    let body = json!({ "tmdb": "70", "kind": "show", "seasons": [1] });
    let made = s.send("owner", Method::POST, "/api/v1/requests", Some(body)).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let made = json(made).await;
    let show = s.catalog.work_by_tmdb("show", "70").await.unwrap().unwrap();
    assert_eq!(made["work"], json!(show));
    assert_eq!(made["library"], json!(shows.library.id));
    let episodes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE root_id = ?1 AND kind = 'episode'")
        .bind(show)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(episodes, 6, "matched at once, its episodes listed");
    assert_eq!(sonarr.series().len(), 1, "sent to Sonarr");
}
