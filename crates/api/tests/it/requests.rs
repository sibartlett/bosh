//! Requests and wants through the API: who may request, where a library's
//! requests go, what each profile sees of who asked, and the errors, with
//! a local stand-in for Radarr.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use context::Context;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use servarr::fake::{FakeMovie, FakeServarr};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;
use crate::told::told_until;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// The owner's other profile: an administrator's, which never requests.
const OWNERS_OTHER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(5), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of the member's account.
const KID: Viewer = Viewer { account: MEMBER.account, profile: Uuid::from_u128(6), admin: false };
const FILMS: Uuid = Uuid::from_u128(10);
const TV: Uuid = Uuid::from_u128(11);
const HEAT: Uuid = Uuid::from_u128(100);

struct Signed(Arc<Mutex<Option<Viewer>>>);

/// Whoever was last signed in, or, for an event stream that must stay
/// theirs, the profile its `x-as` header names.
impl Auth for Signed {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("member") => Some(MEMBER),
            Some("kid") => Some(KID),
            _ => *self.0.lock().unwrap(),
        };
        Box::pin(std::future::ready(viewer))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    fake: FakeServarr,
    automation: automation::Automation,
    api: Served,
    jobs: jobs::Jobs,
    signed: Arc<Mutex<Option<Viewer>>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::system();
    let fake = FakeServarr::radarr(
        KEY,
        context.now_ms(),
        vec![
            FakeMovie { tmdb: 949, imdb: "tt0113277", title: "Heat", year: 1995 },
            FakeMovie { tmdb: 950, imdb: "tt0000950", title: "Film", year: 2000 },
            FakeMovie { tmdb: 951, imdb: "tt0000951", title: "Film", year: 2000 },
        ],
    )
    .await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(radarr::Radarr)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    household(&db).await;
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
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
    let signed = Arc::new(Mutex::new(Some(OWNER)));
    let api =
        Api::new(context, db.clone(), accounts, catalog, connections, jobs.clone(), Arc::new(Signed(signed.clone())))
            .with_hooks(hooks)
            .with_automation(automation.clone());
    Server { _dir: dir, db, fake, automation, api: api.into(), jobs, signed }
}

/// The owner's account with its main profile and another; a member's with
/// its own; a movies library holding Heat with no copy; an empty shows
/// library.
async fn household(db: &db::Db) {
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (MEMBER.account, "member")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, role, main) in [(OWNER, 1, 1), (OWNERS_OTHER, 2, 0), (MEMBER, 3, 1)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'A', ?3, ?4, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (library, kind, position) in [(FILMS, "movies", 0), (TV, "shows", 1)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Library', ?2, ?3, 'en', 'US', 0, 0)",
        )
        .bind(library)
        .bind(kind)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 1995, 'provider', 0)",
    )
    .bind(HEAT)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', '949', ?1)")
        .bind(HEAT)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies) VALUES (?1, ?2, ?2, 'movie', 0)",
    )
    .bind(FILMS)
    .bind(HEAT)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

impl Server {
    fn sign_in(&self, viewer: Viewer) {
        *self.signed.lock().unwrap() = Some(viewer);
    }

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

    /// Radarr, as the owner adds it: its id.
    async fn add_radarr(&self) -> String {
        let settings = json!({ "address": self.fake.address().as_str(), "api_key": KEY });
        let added = self
            .send(Method::POST, "/api/v1/connections", Some(json!({ "integration": "radarr", "settings": settings })))
            .await;
        assert_eq!(added.status(), StatusCode::CREATED);
        json(added).await["connection"]["id"].as_str().unwrap().to_owned()
    }

    /// Radarr added, and the movies library's requests going to it.
    async fn ready(&self) -> String {
        let radarr = self.add_radarr().await;
        let set = self
            .send(
                Method::PUT,
                &format!("/api/v1/libraries/{FILMS}/import-target"),
                Some(json!({ "connection": radarr })),
            )
            .await;
        assert_eq!(set.status(), StatusCode::OK);
        radarr
    }

    /// An event stream that stays `who`'s.
    async fn events(&self, who: &str) -> Body {
        let request = Request::builder()
            .uri("/api/v1/events")
            .header("x-requested-with", "web")
            .header("x-as", who)
            .body(Body::empty())
            .unwrap();
        self.api.router().oneshot(request).await.unwrap().into_body()
    }

    async fn request(&self, body: Value) -> Response {
        self.send(Method::POST, "/api/v1/requests", Some(body)).await
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn code(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let body = json(response).await;
    (status, body["code"].clone())
}

#[tokio::test]
async fn an_administrator_sets_where_a_librarys_requests_go() {
    let s = server().await;
    let radarr = s.add_radarr().await;
    let uri = format!("/api/v1/libraries/{FILMS}/import-target");
    let none = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(none, json!({ "import_target": null }));

    // Radarr is for movies; a root folder it hasn't is refused.
    let shows = s
        .send(Method::PUT, &format!("/api/v1/libraries/{TV}/import-target"), Some(json!({ "connection": radarr })))
        .await;
    assert_eq!(code(shows).await, (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid")));
    let elsewhere = s.send(Method::PUT, &uri, Some(json!({ "connection": radarr, "root_folder": "/nowhere" }))).await;
    assert_eq!(code(elsewhere).await, (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid")));
    let unknown = s.send(Method::PUT, &uri, Some(json!({ "connection": Uuid::from_u128(9) }))).await;
    assert_eq!(code(unknown).await, (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid")));

    let set = s.send(Method::PUT, &uri, Some(json!({ "connection": radarr, "root_folder": "/media/two" }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let read = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(read, json!({ "import_target": { "connection": radarr, "root_folder": "/media/two" } }));

    s.sign_in(MEMBER);
    assert_eq!(s.send(Method::GET, &uri, None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.send(Method::PUT, &uri, Some(json!({ "connection": radarr }))).await.status(), StatusCode::FORBIDDEN);

    s.sign_in(OWNER);
    assert_eq!(s.send(Method::DELETE, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(json(s.send(Method::GET, &uri, None).await).await, json!({ "import_target": null }));
}

#[tokio::test]
async fn a_profile_is_told_where_its_requests_can_go() {
    let s = server().await;
    let options = || async { json(s.send(Method::GET, "/api/v1/requests/options", None).await).await };
    assert_eq!(
        options().await,
        json!({ "may": false, "not_here": "off", "libraries": [], "requests": false }),
        "nowhere yet"
    );

    s.ready().await;
    let ready = options().await;
    assert_eq!(ready["may"], true);
    assert_eq!(ready["libraries"], json!([{ "library": FILMS, "name": "Library", "kind": "movies" }]));

    // An administrator's other profile may not request, but is told where
    // requests go, to let others.
    s.sign_in(OWNERS_OTHER);
    let other = options().await;
    assert_eq!((&other["may"], &other["not_here"]), (&json!(false), &json!("off")));
    assert_eq!(other["libraries"], ready["libraries"]);

    // A member, only once Wanting is on.
    s.sign_in(MEMBER);
    assert_eq!(options().await, json!({ "may": false, "not_here": "off", "libraries": [], "requests": false }));
    s.sign_in(OWNER);
    let limits = format!("/api/v1/profiles/{}/limits", MEMBER.profile);
    s.send(Method::PUT, &limits, Some(json!({ "wanting": true }))).await;
    s.sign_in(MEMBER);
    assert_eq!(options().await["may"], true);
    assert_eq!(options().await["requests"], false);

    // Its requests keep their page once it may make no more.
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    s.sign_in(OWNER);
    s.send(Method::PUT, &limits, Some(json!({ "wanting": false }))).await;
    s.sign_in(MEMBER);
    let after = options().await;
    assert_eq!((&after["may"], &after["requests"]), (&json!(false), &json!(true)), "{after}");
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_profiles_the_wanting_limit_lets_request() {
    let s = server().await;
    s.ready().await;

    // A member, until an administrator turns Wanting on.
    s.sign_in(MEMBER);
    assert_eq!(code(s.request(json!({ "work": HEAT })).await).await, (StatusCode::FORBIDDEN, json!("forbidden")));
    // An administrator's other profile, never.
    s.sign_in(OWNERS_OTHER);
    assert_eq!(code(s.request(json!({ "work": HEAT })).await).await, (StatusCode::FORBIDDEN, json!("forbidden")));

    s.sign_in(OWNER);
    let limits = format!("/api/v1/profiles/{}/limits", MEMBER.profile);
    let set = s.send(Method::PUT, &limits, Some(json!({ "wanting": true }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    // A change that leaves it out keeps it.
    let set = s.send(Method::PUT, &limits, Some(json!({ "unrated": true }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let read = json(s.send(Method::GET, &limits, None).await).await;
    assert_eq!(read["limits"]["wanting"], true, "{read}");

    s.sign_in(MEMBER);
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn requests_are_listed_and_a_member_sees_only_itself_among_who_asked() {
    let s = server().await;
    s.ready().await;
    s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(json!({ "wanting": true }))).await;

    let made = s.request(json!({ "work": HEAT })).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let made = json(made).await;
    assert_eq!(made["work"], json!(HEAT));
    assert_eq!(made["kind"], "movie");
    assert_eq!(made["title"], "Heat");
    assert_eq!(made["library"], json!(FILMS));
    assert_eq!(made["episodes"], "all");
    assert_eq!(made["state"], "requested");
    assert_eq!(made["by"], json!([OWNER.profile]));
    assert_eq!(made["names"], json!(["A"]), "who asked, by name");
    assert_eq!(made["tmdb"], "949");
    assert_eq!(s.fake.movies().len(), 1, "sent to Radarr");
    assert_eq!(code(s.request(json!({ "work": HEAT })).await).await, (StatusCode::CONFLICT, json!("already_here")));

    s.sign_in(MEMBER);
    let theirs = json(s.request(json!({ "work": HEAT })).await).await;
    assert_eq!(theirs["by"], json!([MEMBER.profile]), "only itself");
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"].as_array().unwrap().len(), 1, "its own");
    assert_eq!(s.send(Method::GET, "/api/v1/requests?all=true", None).await.status(), StatusCode::FORBIDDEN);
    let wanted = json(s.send(Method::GET, "/api/v1/wanted", None).await).await;
    assert_eq!(wanted["wants"][0]["work"], json!(HEAT));
    assert_eq!(wanted["wants"][0]["reason"], "request");
    assert_eq!(wanted["wants"][0]["by"], json!([MEMBER.profile]));
    assert_eq!(s.send(Method::GET, "/api/v1/wanted?all=true", None).await.status(), StatusCode::FORBIDDEN);
    // Not its to remove.
    let owners = made["id"].as_str().unwrap();
    assert_eq!(
        s.send(Method::DELETE, &format!("/api/v1/requests/{owners}"), None).await.status(),
        StatusCode::NOT_FOUND
    );

    s.sign_in(OWNER);
    let all = json(s.send(Method::GET, "/api/v1/requests?all=true", None).await).await;
    assert_eq!(all["requests"].as_array().unwrap().len(), 2);
    let mut by: Vec<String> =
        all["requests"][0]["by"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_owned()).collect();
    by.sort();
    assert_eq!(by, [OWNER.profile.to_string(), MEMBER.profile.to_string()]);
    let wanted = json(s.send(Method::GET, "/api/v1/wanted?all=true&reason=request", None).await).await;
    assert_eq!(wanted["wants"].as_array().unwrap().len(), 1, "one shared want");
    assert_eq!(wanted["more"], false);

    let theirs = theirs["id"].as_str().unwrap();
    assert_eq!(
        s.send(Method::DELETE, &format!("/api/v1/requests/{theirs}"), None).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        s.send(Method::DELETE, &format!("/api/v1/requests/{owners}"), None).await.status(),
        StatusCode::NO_CONTENT
    );
    assert!(s.fake.movies().is_empty(), "the last request took out what it added");
    let wanted = json(s.send(Method::GET, "/api/v1/wanted?all=true", None).await).await;
    assert_eq!(wanted["wants"], json!([]));
}

#[tokio::test]
async fn a_request_says_why_it_cant_be_made() {
    let s = server().await;
    let radarr = s.add_radarr().await;
    assert_eq!(
        code(s.request(json!({ "work": HEAT })).await).await,
        (StatusCode::UNPROCESSABLE_ENTITY, json!("no_library"))
    );
    s.send(Method::PUT, &format!("/api/v1/libraries/{FILMS}/import-target"), Some(json!({ "connection": radarr })))
        .await;
    assert_eq!(
        code(s.request(json!({ "work": Uuid::from_u128(9) })).await).await,
        (StatusCode::NOT_FOUND, json!("not_found"))
    );
    assert_eq!(
        code(s.request(json!({ "work": HEAT, "episodes": "some" })).await).await,
        (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid"))
    );
    assert_eq!(
        code(s.request(json!({ "work": HEAT, "seasons": [1] })).await).await,
        (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid"))
    );
    assert_eq!(code(s.request(json!({})).await).await, (StatusCode::UNPROCESSABLE_ENTITY, json!("invalid")));

    s.fake.set_down(true);
    let down = s.request(json!({ "work": HEAT })).await;
    assert_eq!(down.status(), StatusCode::SERVICE_UNAVAILABLE);
    let down = json(down).await;
    assert_eq!(down["code"], "connection_down");
    assert_eq!(down["details"]["connection"], json!(radarr));
    assert_eq!(down["message"], "radarr answered, but it's having trouble. Try again in a moment.");
    s.fake.set_failing(502);
    let away = json(s.request(json!({ "work": HEAT })).await).await;
    assert_eq!(away["code"], "connection_down");
    assert_eq!(away["message"], "radarr can't be reached. Try again later.");
}

#[tokio::test]
async fn a_want_s_changes_are_told_to_who_asked_and_administrators() {
    let s = server().await;
    s.ready().await;
    s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(json!({ "wanting": true }))).await;
    let mut owners = s.events("owner").await;
    let mut members = s.events("member").await;
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let told = told_until(&mut owners, "event: want_changed\n").await;
    assert!(told.contains(&format!(r#""work":"{HEAT}""#)), "{told}");
    assert!(told.contains(r#""state":"wanted""#), "{told}");
    let elsewhere = tokio::time::timeout(std::time::Duration::from_millis(200), async {
        told_until(&mut members, "event: want_changed\n").await
    })
    .await;
    assert!(elsewhere.is_err(), "the member didn't ask");

    s.sign_in(MEMBER);
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let told = told_until(&mut members, "event: want_changed\n").await;
    assert!(told.contains(&format!(r#""work":"{HEAT}""#)), "{told}");
}

#[tokio::test]
async fn a_request_that_leaves_by_itself_is_told_to_who_asked_and_administrators() {
    let s = server().await;
    s.ready().await;
    s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(json!({ "wanting": true }))).await;
    // The owner's leaves; the member's was made since.
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    s.sign_in(MEMBER);
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE wants SET state = 'met', ended = 1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE requests SET made = 1 WHERE profile_id = ?1")
        .bind(OWNER.profile)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut owners = s.events("owner").await;
    let mut members = s.events("member").await;
    s.automation.forget().await;
    let told = told_until(&mut owners, r#""state":"removed""#).await;
    assert!(told.contains(&format!(r#""work":"{HEAT}""#)) && !told.contains(r#""want":"#), "{told}");

    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE requests SET made = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.automation.forget().await;
    let told = told_until(&mut members, r#""state":"removed""#).await;
    assert_eq!(told.matches("event: want_changed\n").count(), 1, "nothing of the owner's: {told}");
    told_until(&mut owners, r#""state":"removed""#).await;
}

#[tokio::test]
async fn a_member_sees_no_one_elses_recordings_among_a_works_wants() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO wants (id, work_id, reason, library_id, state, since, seq, by_profile)
         VALUES (?1, ?2, 'recording', ?3, 'wanted', 0, 0, ?4)",
    )
    .bind(Uuid::from_u128(50))
    .bind(HEAT)
    .bind(FILMS)
    .bind(OWNER.profile)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let uri = format!("/api/v1/wanted?work={HEAT}");
    let owners = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(owners["wants"].as_array().unwrap().len(), 1);
    s.sign_in(MEMBER);
    let members = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(members["wants"], json!([]), "the owner's recording isn't the member's to see");
}

#[tokio::test]
async fn requests_are_listed_a_page_at_a_time_and_only_while_the_profile_sees_them() {
    let s = server().await;
    s.ready().await;
    s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(json!({ "wanting": true }))).await;
    // Two more films, so the owner has three requests.
    let mut tx = s.db.write().await.unwrap();
    for (n, tmdb) in [(101u128, 950), (102, 951)] {
        let work = Uuid::from_u128(n);
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Film', 'film', 2000, 'provider', 0)",
        )
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', ?1, ?2)")
            .bind(tmdb.to_string())
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies) VALUES (?1, ?2, ?2, 'movie', 0)",
        )
        .bind(FILMS)
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    for work in [HEAT, Uuid::from_u128(101), Uuid::from_u128(102)] {
        assert_eq!(s.request(json!({ "work": work })).await.status(), StatusCode::CREATED);
    }
    let mut seen = Vec::new();
    let mut after = String::new();
    loop {
        let page = json(s.send(Method::GET, &format!("/api/v1/requests?limit=2{after}"), None).await).await;
        let requests = page["requests"].as_array().unwrap();
        assert!(requests.len() <= 2);
        seen.extend(requests.iter().map(|r| r["work"].as_str().unwrap().to_owned()));
        match page["next"].as_str() {
            Some(next) => after = format!("&after={next}"),
            None => break,
        }
    }
    let mut works = seen.clone();
    works.sort();
    works.dedup();
    assert_eq!(works.len(), 3, "each once, across pages: {seen:?}");
    assert_eq!(s.send(Method::GET, "/api/v1/requests?limit=0", None).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(s.send(Method::GET, "/api/v1/requests?after=zz", None).await.status(), StatusCode::BAD_REQUEST);

    s.sign_in(MEMBER);
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"].as_array().unwrap().len(), 1);
    // Its libraries narrowed to the shows: its request for Heat isn't
    // listed any more, though it's still there.
    s.sign_in(OWNER);
    let limits = format!("/api/v1/profiles/{}/limits", MEMBER.profile);
    let limited = s.send(Method::PUT, &limits, Some(json!({ "libraries": [TV] }))).await;
    assert_eq!(limited.status(), StatusCode::OK);
    s.sign_in(MEMBER);
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"], json!([]), "a title it no longer sees");
}

impl Server {
    /// `viewer` has watched `work`.
    async fn watched(&self, viewer: Viewer, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, 1, 1, 1, 1)",
        )
        .bind(viewer.profile)
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn options(&self) -> Value {
        json(self.send(Method::GET, "/api/v1/requests/options", None).await).await
    }
}

#[tokio::test]
async fn a_watched_request_is_told_and_leaves_what_a_member_has_to_see() {
    let s = server().await;
    s.ready().await;
    s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(json!({ "wanting": true }))).await;
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    s.sign_in(MEMBER);
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"][0]["watched"], false);
    assert!(listed["requests"][0].get("watched_by").is_none(), "only on everyone's, for administrators");
    assert_eq!(s.options().await["requests"], true);

    s.watched(MEMBER, HEAT).await;
    let listed = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert_eq!(listed["requests"][0]["watched"], true, "still listed: the client leaves it out of Yours");
    assert_eq!(s.options().await["requests"], false, "nothing left to watch");

    // Everyone's: each request's own profile, and who of those that asked
    // has watched it.
    s.sign_in(OWNER);
    let all = json(s.send(Method::GET, "/api/v1/requests?all=true", None).await).await;
    for request in all["requests"].as_array().unwrap() {
        let own = request["profile"] == json!(MEMBER.profile);
        assert_eq!(request["watched"], own, "{request}");
        assert_eq!(request["watched_by"], json!([MEMBER.profile]), "{request}");
    }
    let yours = json(s.send(Method::GET, "/api/v1/requests", None).await).await;
    assert!(yours["requests"][0].get("watched_by").is_none(), "not on Yours");
    s.watched(OWNER, HEAT).await;
    assert_eq!(s.options().await["requests"], true, "anyone's, for an administrator");
}

#[tokio::test]
async fn requests_are_narrowed_to_a_state() {
    let s = server().await;
    s.ready().await;
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let state = |state: &'static str| {
        let s = &s;
        async move {
            let page = json(s.send(Method::GET, &format!("/api/v1/requests?all=true&state={state}"), None).await).await;
            page["requests"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["state"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    // Narrowed by the state each request is shown in: the one request is
    // in exactly one.
    let mut found = 0;
    for each in ["requested", "searching", "downloading", "importing", "available", "gone", "failed"] {
        let shown = state(each).await;
        assert!(shown.iter().all(|s| s == each), "{each}: {shown:?}");
        found += shown.len();
    }
    assert_eq!(found, 1);
    assert!(state("failed").await.is_empty());
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE wants SET state = 'failed'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(state("failed").await, ["failed"]);
    assert!(state("requested").await.is_empty());
    // Ready while it's here, and not once it's deleted.
    s.arrived(HEAT, 7000).await;
    assert_eq!((state("available").await, state("gone").await.len()), (vec!["available".to_owned()], 0));
    s.deleted(HEAT).await;
    assert_eq!((state("available").await.len(), state("gone").await), (0, vec!["gone".to_owned()]));
    let bad = s.send(Method::GET, "/api/v1/requests?state=lost", None).await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_ready_request_says_since_when() {
    let s = server().await;
    s.ready().await;
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let first = || async { json(s.send(Method::GET, "/api/v1/requests", None).await).await["requests"][0].clone() };
    assert!(first().await.get("ready_at").is_none(), "not until it's ready");
    s.arrived(HEAT, 1_700_000_000_000).await;
    let ready = first().await;
    assert_eq!(ready["state"], "available");
    assert_eq!(ready["ready_at"], 1_700_000_000_000_i64);
    assert_eq!(ready["plays"], true);
}

#[tokio::test]
async fn a_ready_request_whose_file_has_gone_says_so() {
    let s = server().await;
    s.ready().await;
    assert_eq!(s.request(json!({ "work": HEAT })).await.status(), StatusCode::CREATED);
    let told = async || {
        let r = json(s.send(Method::GET, "/api/v1/requests", None).await).await["requests"][0].clone();
        json!([r["state"], r["here"], r["plays"], r["ready_at"], r["gone"]])
    };
    assert_eq!(told().await, json!(["requested", 0, null, null, []]));
    s.arrived(HEAT, 7000).await;
    assert_eq!(told().await, json!(["available", 1, true, 7000, []]));
    // Its folder can't be reached for now: here, but it doesn't play.
    s.reachable(HEAT, false).await;
    assert_eq!(told().await, json!(["available", 1, false, 7000, []]));
    s.reachable(HEAT, true).await;
    s.deleted(HEAT).await;
    assert_eq!(told().await, json!(["gone", 0, null, null, [{ "season": null, "waiting": false }]]));
}

/// A show's request with only part of it deleted.
#[tokio::test]
async fn a_request_with_some_of_it_deleted_is_ready_for_the_rest() {
    let s = server().await;
    s.show_requested().await;
    for episode in &EPISODES[1..] {
        s.arrived(*episode, 9000).await;
    }
    s.sign_in(OWNER);
    let told = async || {
        let r = s.listed("?all=true").await.remove(0);
        json!([r["state"], r["wanted"], r["here"], r["gone"]])
    };
    let gone = |season: u32| json!({ "season": season, "waiting": false });
    assert_eq!(told().await, json!(["available", 3, 3, []]));
    s.deleted(EPISODES[2]).await;
    assert_eq!(told().await, json!(["available", 3, 2, [gone(2)]]));
    s.deleted(EPISODES[0]).await;
    assert_eq!(told().await, json!(["available", 3, 1, [gone(1), gone(2)]]));
    s.deleted(EPISODES[1]).await;
    assert_eq!(told().await, json!(["gone", 3, 0, [gone(1), gone(2)]]));
    assert_eq!(s.listed("?all=true&state=gone").await.len(), 1);
}

const SHOW: Uuid = Uuid::from_u128(200);
/// The show's episodes: the first two of season 1, then season 2's one.
const EPISODES: [Uuid; 3] = [Uuid::from_u128(211), Uuid::from_u128(212), Uuid::from_u128(221)];

impl Server {
    /// A show, and the member's request for its seasons 1 and 2: season 1's
    /// first episode is here, its second on its way, and season 2's failed.
    async fn show_requested(&self) {
        let (first, second) = (Uuid::from_u128(210), Uuid::from_u128(220));
        let mut tx = self.db.write().await.unwrap();
        for (work, kind, parent, index) in [
            (SHOW, "show", None, None),
            (first, "season", Some(SHOW), Some(1)),
            (second, "season", Some(SHOW), Some(2)),
            (EPISODES[0], "episode", Some(first), Some(1)),
            (EPISODES[1], "episode", Some(first), Some(2)),
            (EPISODES[2], "episode", Some(second), Some(1)),
        ] {
            sqlx::query(
                "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", date, origin, seq)
                 VALUES (?1, ?2, ?3, ?4, 'en', 'Show', 'show', ?5, '2020-01-01', 'provider', 0)",
            )
            .bind(work)
            .bind(kind)
            .bind(parent)
            .bind(SHOW)
            .bind(index)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies) VALUES (?1, ?2, ?2, 'show', 0)",
        )
        .bind(TV)
        .bind(SHOW)
        .execute(&mut *tx)
        .await
        .unwrap();
        let request = Uuid::from_u128(300);
        sqlx::query(
            "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq,
                                   title_id)
             VALUES (?1, ?2, ?3, ?4, ?1, 'seasons', '[1,2]', 1, 1, 1)",
        )
        .bind(request)
        .bind(MEMBER.profile)
        .bind(SHOW)
        .bind(TV)
        .execute(&mut *tx)
        .await
        .unwrap();
        for (episode, state, note, progress, ended) in [
            (EPISODES[0], "met", None, None, Some(7000)),
            (EPISODES[1], "downloading", None, Some(0.5), None),
            (EPISODES[2], "failed", Some("ignored"), None, Some(9000)),
        ] {
            // Each want by its episode's id.
            sqlx::query(
                "INSERT INTO wants (id, work_id, reason, library_id, state, note, progress, ended, since, seq)
                 VALUES (?1, ?1, 'request', ?2, ?3, ?4, ?5, ?6, 0, 0)",
            )
            .bind(episode)
            .bind(TV)
            .bind(state)
            .bind(note)
            .bind(progress)
            .bind(ended)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query("INSERT INTO want_requests (want_id, request_id) VALUES (?1, ?2)")
                .bind(episode)
                .bind(request)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        self.on_disk(EPISODES[0]).await;
    }

    /// A copy of `work` is here, and plays.
    async fn on_disk(&self, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        for query in [
            "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)",
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable)
             SELECT r.library_id, w.id, w.parent_id, w.root_id, w.kind, 1, 1
             FROM works w JOIN library_works r ON r.work_id = w.root_id WHERE w.id = ?1
             ON CONFLICT DO UPDATE SET copies = 1, reachable = 1",
            "UPDATE library_works SET copies = 1, reachable = 1
             WHERE work_id = (SELECT root_id FROM works WHERE id = ?1)",
        ] {
            sqlx::query(query).bind(work).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    async fn reachable(&self, work: Uuid, reachable: bool) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE library_works SET reachable = ?2 WHERE work_id = ?1")
            .bind(work)
            .bind(reachable)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// `work`'s file is deleted, and its record with it.
    async fn deleted(&self, work: Uuid) {
        let mut tx = self.db.write().await.unwrap();
        for query in [
            "DELETE FROM copies WHERE work_id = ?1",
            "UPDATE library_works SET copies = 0, reachable = 0 WHERE work_id = ?1",
        ] {
            sqlx::query(query).bind(work).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// `works` get the label the member doesn't see.
    async fn hide(&self, works: &[Uuid]) {
        let mut tx = self.db.write().await.unwrap();
        for work in works {
            sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Scary')")
                .bind(work)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// `work` comes, and its want is met, at `ended`.
    async fn arrived(&self, work: Uuid, ended: i64) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE wants SET state = 'met', note = NULL, progress = NULL, ended = ?2 WHERE work_id = ?1")
            .bind(work)
            .bind(ended)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        self.on_disk(work).await;
    }

    /// Waits until the last event is number `latest`, as wants' changes are
    /// told of after the answer.
    async fn told_up_to(&self, latest: u64) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while self.api.hub().latest() < latest {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    async fn listed(&self, query: &str) -> Vec<Value> {
        let page = json(self.send(Method::GET, &format!("/api/v1/requests{query}"), None).await).await;
        page["requests"].as_array().unwrap().clone()
    }
}

#[tokio::test]
async fn a_members_request_is_told_by_the_episodes_its_profile_sees() {
    let s = server().await;
    let limits = json!({ "wanting": true, "hidden": ["Scary"] });
    let limits = s.send(Method::PUT, &format!("/api/v1/profiles/{}/limits", MEMBER.profile), Some(limits)).await;
    assert_eq!(limits.status(), StatusCode::OK);
    s.show_requested().await;
    s.sign_in(MEMBER);
    let told =
        |r: &Value| json!([r["wanted"], r["here"], r["state"], r["failure"], r["progress"], r["seasons_waiting"]]);
    let whole = json!([3, 1, "failed", "ignored", null, true]);
    assert_eq!(told(&s.listed("").await[0]), whole);

    // Season 2 hidden, then season 1's second episode: what's left is what it's told.
    s.hide(&[EPISODES[2]]).await;
    assert_eq!(told(&s.listed("").await[0]), json!([2, 1, "downloading", null, 0.5, true]));
    assert_eq!(s.listed("?state=downloading").await.len(), 1);
    assert!(s.listed("?state=failed").await.is_empty(), "narrowed by the state it's shown in");
    s.hide(&[EPISODES[1]]).await;
    let ready = s.listed("?state=available").await;
    assert_eq!(told(&ready[0]), json!([1, 1, "available", null, null, false]));
    assert_eq!(ready[0]["ready_at"], 7000);
    assert_eq!((&ready[0]["watched"], &s.options().await["requests"]), (&json!(false), &json!(true)));
    s.watched(MEMBER, EPISODES[0]).await;
    assert_eq!(s.listed("").await[0]["watched"], true, "every one it sees");
    // Deleted, it's to ask for again; what it doesn't see is still here or on its way.
    s.deleted(EPISODES[0]).await;
    let gone = &s.listed("?state=gone").await[0];
    assert_eq!(told(gone), json!([1, 0, "gone", null, null, false]));
    assert_eq!(gone["gone"], json!([{ "season": 1, "waiting": false }]));
    assert!(s.listed("?state=available").await.is_empty());
    assert_eq!(s.options().await["requests"], false);

    // None of its episodes seen: listed, so it can still be removed, with nothing said of them.
    s.hide(&[EPISODES[0]]).await;
    let none = &s.listed("?state=requested").await[0];
    assert_eq!(told(none), json!([0, 0, "requested", null, null, false]));
    assert_eq!(none["gone"], json!([]));
    assert_eq!(none["watched"], false);
    assert!(none.get("ready_at").is_none());
    assert_eq!(s.options().await["requests"], true);

    // Everyone's, for an administrator, counts them all.
    s.sign_in(OWNER);
    let all = s.listed("?all=true&state=failed").await;
    assert_eq!((told(&all[0]), &all[0]["work"]), (json!([3, 0, "failed", "ignored", null, true]), &json!(SHOW)));
    assert_eq!(all[0]["gone"], json!([{ "season": 1, "waiting": true }]));
}

impl Server {
    /// [`Server::show_requested`], and the same request by another profile
    /// of the account, which doesn't see season 2, sharing its wants.
    async fn request_shared(&self) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'B', 3, 0, 0)")
            .bind(KID.profile)
            .bind(KID.account)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        for (viewer, limits) in
            [(MEMBER, json!({ "wanting": true })), (KID, json!({ "wanting": true, "hidden": ["Scary"] }))]
        {
            let uri = format!("/api/v1/profiles/{}/limits", viewer.profile);
            assert_eq!(self.send(Method::PUT, &uri, Some(limits)).await.status(), StatusCode::OK);
        }
        self.show_requested().await;
        self.hide(&[EPISODES[2]]).await;
        let mut tx = self.db.write().await.unwrap();
        for query in [
            "INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, seasons, made, seq,
                                   title_id)
             SELECT ?1, ?2, work_id, library_id, connection_id, episodes, seasons, made, seq, title_id FROM requests",
            "INSERT INTO want_requests (want_id, request_id) SELECT wants.id, r.id FROM wants JOIN requests r
             WHERE r.id = ?1 AND r.profile_id = ?2",
        ] {
            sqlx::query(query).bind(Uuid::from_u128(301)).bind(KID.profile).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// The state `viewer`'s request is in, and once the notices are sent,
    /// how many of it are new to it, and how many it has.
    async fn told(&self, viewer: Viewer) -> (String, usize, usize) {
        self.api.notify().await.unwrap();
        self.sign_in(viewer);
        let state = self.listed("").await[0]["state"].as_str().unwrap().to_owned();
        let now = Context::system().now_ms();
        let notices = notifications::inbox::history(&self.db, viewer.profile, now).await.unwrap();
        assert!(notices.iter().all(|n| n.kind == "requests"));
        let ids: Vec<_> = notices.iter().map(|n| n.id).collect();
        notifications::inbox::mark(&self.db, viewer.profile, &ids, true).await.unwrap();
        (state, notices.iter().filter(|n| !n.seen).count(), notices.len())
    }
}

#[tokio::test]
async fn a_film_that_has_gone_is_asked_for_again_on_the_request_there_is() {
    let s = server().await;
    s.ready().await;
    let made = json(s.request(json!({ "work": HEAT })).await).await;
    assert_eq!(made["gone"], json!([]), "on its way");
    assert_eq!(code(s.request(json!({ "work": HEAT })).await).await, (StatusCode::CONFLICT, json!("already_here")));
    s.arrived(HEAT, 7000).await;
    s.deleted(HEAT).await;
    let gone = &s.listed("").await[0];
    assert_eq!((&gone["state"], &gone["gone"]), (&json!("gone"), &json!([{ "season": null, "waiting": false }])));

    let again = json(s.request(json!({ "work": HEAT })).await).await;
    assert_eq!((&again["id"], &again["state"], &again["gone"]), (&made["id"], &json!("requested"), &json!([])));
    assert_eq!(s.listed("").await.len(), 1);
}

/// Two share a request and see different episodes of it.
#[tokio::test]
async fn a_shared_request_is_ready_and_told_of_for_each_by_the_episodes_it_sees() {
    let s = server().await;
    s.request_shared().await;
    assert_eq!(s.told(MEMBER).await, ("failed".into(), 0, 0));
    assert_eq!(s.told(KID).await, ("downloading".into(), 0, 0));

    s.arrived(EPISODES[1], 8000).await;
    assert_eq!(s.told(KID).await, ("available".into(), 1, 1));
    assert_eq!(s.told(MEMBER).await, ("failed".into(), 0, 0));

    s.arrived(EPISODES[2], 9000).await;
    assert_eq!(s.told(MEMBER).await, ("available".into(), 1, 1));
    assert_eq!(s.told(KID).await, ("available".into(), 0, 1), "told once");
}

/// What a profile sees changes while its request is on its way.
#[tokio::test]
async fn a_request_made_ready_by_a_change_of_limits_alone_isnt_told_of() {
    let s = server().await;
    s.request_shared().await;
    s.hide(&[EPISODES[1]]).await;
    assert_eq!(s.told(KID).await, ("available".into(), 0, 0));
    s.arrived(EPISODES[1], 8000).await;
    assert_eq!(s.told(KID).await, ("available".into(), 0, 0), "nothing it sees arrived");
}

#[tokio::test]
async fn a_shared_requests_events_go_to_each_by_the_episodes_it_sees() {
    let s = server().await;
    s.request_shared().await;
    let (mut members, mut kids) = (s.events("member").await, s.events("kid").await);
    s.sign_in(MEMBER);
    let id = s.listed("").await[0]["id"].as_str().unwrap().to_owned();
    let before = s.api.hub().latest();
    let removed = s.send(Method::DELETE, &format!("/api/v1/requests/{id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    // Three wants, each told of to the one who left and to the one who stays.
    s.told_up_to(before + 6).await;
    s.api.hub().publish(api::Event::new(api::EventType::ServerStopping, api::Audience::Everyone, Default::default()));
    let told = async |events| {
        let told = told_until(events, "event: server_stopping\n").await;
        EPISODES.map(|e| told.contains(&format!(r#""work":"{e}""#)))
    };
    assert_eq!(told(&mut members).await, [true, true, true]);
    assert_eq!(told(&mut kids).await, [true, true, false]);
}
