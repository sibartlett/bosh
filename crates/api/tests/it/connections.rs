//! Adding TMDB as a connection, and a library's works matched on it, with
//! a local stand-in for TMDB.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use metadata_tmdb::fake::{FakeMovie, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    media: tempfile::TempDir,
    fake: FakeTmdb,
    db: db::Db,
    connections: integrations::Connections,
    api: Served,
    jobs: jobs::Jobs,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server(viewer: Option<Viewer>) -> Server {
    server_with(viewer, Vec::new()).await
}

/// With the connections its environment sets.
async fn server_with(viewer: Option<Viewer>, configured: Vec<integrations::Configured>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(
        KEY,
        vec![FakeMovie {
            imdb: Some("tt0113277"),
            overview: "Bank robbers.",
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        }],
    )
    .await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(smtp::Smtp)).unwrap();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
    // The connections' budgets go by the system's clock: a manual one
    // would never let a window pass.
    let connections = integrations::Connections::with_configured(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
        configured,
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let scanner = scan::Scanner::with_follow_ups(
        context.clone(),
        catalog.clone(),
        connections.clone(),
        vec![scan::FollowUp::Library(metadata::MATCH)],
        None,
    );
    let matcher = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(scanner).handler(matcher).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api =
        Api::new(context, db.clone(), accounts, catalog, connections.clone(), jobs.clone(), Arc::new(Signed(viewer)));
    let media = tempfile::tempdir().unwrap();
    let film = media.path().join("Heat (1995)/Heat (1995).mkv");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(&film, vec![7; 4096]).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
    Server { _dir: dir, media, fake, db, connections, api: api.into(), jobs }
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
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn an_administrator_adds_tmdb_and_movies_are_matched() {
    let s = server(Some(OWNER)).await;
    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": KEY } })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let added = json(added).await;
    assert_eq!(added["connection"]["integration"], "tmdb");
    assert_eq!(added["connection"]["roles"], json!(["metadata_provider"]));
    assert_eq!(added["connection"]["secrets_set"], json!(["api_key"]));
    assert_eq!(added["connection"]["health"]["state"], "online");
    assert_eq!(added["facts"][0]["key"], "tmdb.key");
    assert!(!added.to_string().contains(KEY), "the key is never sent back");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();

    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert!(listed["items"].as_array().unwrap().iter().any(|c| c["id"] == id.as_str()));
    assert!(!listed.to_string().contains(KEY));

    let root = s.media.path().to_str().unwrap();
    let library = json(
        s.send(
            Method::POST,
            "/api/v1/libraries",
            Some(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": root }] })),
        )
        .await,
    )
    .await;
    let library = library["id"].as_str().unwrap().to_owned();
    let works = format!("/api/v1/libraries/{library}/works");
    let mut listed = Value::Null;
    // Matching follows the scan that found it.
    for _ in 0..500 {
        listed = json(s.send(Method::GET, &works, None).await).await;
        if listed["items"][0]["origin"] == "provider" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let work = &listed["items"][0];
    assert_eq!(work["origin"], "provider", "{listed}");
    assert_eq!(work["title"], "Heat");
    assert_eq!(work["original_title"], "Heat");
    assert_eq!(work["summary"], "Bank robbers.");
    assert_eq!(
        work["ids"],
        json!([{ "provider": "imdb", "value": "tt0113277" }, { "provider": "tmdb", "value": "949" }])
    );

    let removed = s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let again = s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_connection_that_doesnt_open_isnt_kept() {
    let s = server(Some(OWNER)).await;
    let refused = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": "ffffffffffffffffffffffffffffffff" } })),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["details"]["reason"], "tmdb.key_refused");
    assert!(s.fake.requests() > 0, "TMDB was asked");
    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert_eq!(listed["items"], json!([]));

    for body in [
        json!({ "integration": "nothing" }),
        json!({ "integration": "local" }),
        json!({ "integration": "tmdb", "settings": { "unknown": 1 } }),
        json!({ "integration": "tmdb", "name": "" }),
    ] {
        let bad = s.send(Method::POST, "/api/v1/connections", Some(body.clone())).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

#[tokio::test]
async fn a_key_is_never_sent_back_but_its_last_four_characters() {
    let s = server(Some(OWNER)).await;
    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": KEY } })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let added = json(added).await;
    assert_eq!(added["connection"]["secret_endings"], json!({ "api_key": "cdef" }));
    let listed = s.send(Method::GET, "/api/v1/connections", None).await;
    let text = String::from_utf8(listed.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(!text.contains(KEY), "{text}");
    let listed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(listed["items"][0]["secrets_set"], json!(["api_key"]));
    assert_eq!(listed["items"][0]["secret_endings"], json!({ "api_key": "cdef" }));
}

#[tokio::test]
async fn a_change_that_doesnt_open_leaves_the_connection_as_it_was() {
    let s = server(Some(OWNER)).await;
    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": KEY } })),
        )
        .await;
    let id = json(added).await["connection"]["id"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/connections/{id}");

    let refused = s
        .send(Method::PATCH, &uri, Some(json!({ "settings": { "api_key": "ffffffffffffffffffffffffffffffff" } })))
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["details"]["reason"], "tmdb.key_refused");
    // Without a key of its own, and no project key at a test's address.
    let none = s.send(Method::PATCH, &uri, Some(json!({ "settings": { "api_key": null } }))).await;
    assert_eq!(none.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(none).await["details"]["reason"], "tmdb.no_key");
    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert_eq!(listed["items"][0]["secret_endings"], json!({ "api_key": "cdef" }), "the key it had");
    assert_eq!(listed["items"][0]["health"]["state"], "online", "and open with it");

    let renamed = s.send(Method::PATCH, &uri, Some(json!({ "name": "The Movie Database" }))).await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let renamed = json(renamed).await;
    assert_eq!(renamed["connection"]["name"], "The Movie Database");
    assert_eq!(renamed["connection"]["secret_endings"], json!({ "api_key": "cdef" }), "a secret not sent stays");
    assert_eq!(renamed["facts"][0]["key"], "tmdb.key");

    let gone = s.send(Method::PATCH, &format!("/api/v1/connections/{}", Uuid::from_u128(9)), Some(json!({}))).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    let local = sources_local::this_computer(&s.connections).await.unwrap();
    let kept = s.send(Method::PATCH, &format!("/api/v1/connections/{local}"), Some(json!({ "name": "x" }))).await;
    assert_eq!(kept.status(), StatusCode::CONFLICT, "this computer's connection doesn't change");
}

#[tokio::test]
async fn the_integrations_say_which_keys_the_build_carries() {
    let s = server(Some(OWNER)).await;
    let listed = json(s.send(Method::GET, "/api/v1/integrations", None).await).await;
    let ids: Vec<&str> = listed["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["local", "smtp", "tmdb"]);
    for key in ["username", "password"] {
        assert_eq!(listed["items"][1]["settings_schema"]["properties"][key]["writeOnly"], true);
    }
    // TMDB at a test's address never uses the project's key.
    assert_eq!(listed["items"][2]["built_in"], json!([]));
    assert_eq!(listed["items"][2]["roles"], json!(["metadata_provider"]));
    // Its settings' form, in the request's words rather than the catalog's
    // keys.
    let key = &listed["items"][2]["settings_schema"]["properties"]["api_key"];
    assert_eq!(key["title"], "API key");
    assert_eq!(key["description"], "Your TMDB API key or read access token, from your account's API settings.");
    assert_eq!(key["writeOnly"], true);
    assert_eq!(listed["items"][0]["settings_schema"]["type"], "object");
}

/// Every title and description in each integration's settings schema is a
/// key of the server's catalogs, however the schema was made.
#[tokio::test]
async fn every_settings_schemas_words_are_keys() {
    fn check(value: &serde_json::Value, integration: &str, words: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (name, value) in map {
                    match value {
                        serde_json::Value::String(key) if name == "title" || name == "description" => {
                            if !i18n::english_keys().any(|known| known == key) {
                                words.push(format!("{integration}: {key:?}"));
                            }
                        }
                        other => check(other, integration, words),
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| check(item, integration, words)),
            _ => {}
        }
    }
    let s = server(Some(OWNER)).await;
    let mut words = Vec::new();
    for integration in s.connections.registry().all() {
        check(&integration.config_schema().to_value(), integration.id(), &mut words);
    }
    assert!(words.is_empty(), "words where a key of crates/i18n/locales/en.json goes: {words:#?}");
}

#[tokio::test]
async fn only_administrators_see_or_change_connections() {
    let member = server(Some(MEMBER)).await;
    assert_eq!(member.send(Method::GET, "/api/v1/connections", None).await.status(), StatusCode::FORBIDDEN);
    let add = member.send(Method::POST, "/api/v1/connections", Some(json!({ "integration": "tmdb" }))).await;
    assert_eq!(add.status(), StatusCode::FORBIDDEN);
    let remove = member.send(Method::DELETE, &format!("/api/v1/connections/{}", Uuid::from_u128(9)), None).await;
    assert_eq!(remove.status(), StatusCode::FORBIDDEN);
    let change =
        member.send(Method::PATCH, &format!("/api/v1/connections/{}", Uuid::from_u128(9)), Some(json!({}))).await;
    assert_eq!(change.status(), StatusCode::FORBIDDEN);
    assert_eq!(member.send(Method::GET, "/api/v1/integrations", None).await.status(), StatusCode::FORBIDDEN);
    let nobody = server(None).await;
    assert_eq!(nobody.send(Method::GET, "/api/v1/connections", None).await.status(), StatusCode::UNAUTHORIZED);

    let owner = server(Some(OWNER)).await;
    let local = sources_local::this_computer(&owner.connections).await.unwrap();
    let kept = owner.send(Method::DELETE, &format!("/api/v1/connections/{local}"), None).await;
    assert_eq!(kept.status(), StatusCode::CONFLICT, "this computer's connection stays");
}

#[tokio::test]
async fn a_connection_that_cant_be_removed_stays_open() {
    let s = server(Some(OWNER)).await;
    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": KEY } })),
        )
        .await;
    let id: Uuid = json(added).await["connection"]["id"].as_str().unwrap().parse().unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::raw_sql("CREATE TRIGGER refuse BEFORE DELETE ON connections BEGIN SELECT RAISE(ABORT, 'refused'); END")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let refused = s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await;
    assert_eq!(refused.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(s.connections.get(id).is_some(), "still saved, so still open");
}

#[tokio::test]
async fn a_new_connection_that_cant_be_removed_stays_offline() {
    let s = server(Some(OWNER)).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::raw_sql("CREATE TRIGGER refuse BEFORE DELETE ON connections BEGIN SELECT RAISE(ABORT, 'refused'); END")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let refused = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": "ffffffffffffffffffffffffffffffff" } })),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    let kept = listed["items"].as_array().unwrap().iter().find(|c| c["integration"] == "tmdb").unwrap().clone();
    assert_eq!(kept["health"]["state"], "offline", "still saved, so offline and tried again: {kept}");
}

#[tokio::test]
async fn smtp_hides_both_credentials_and_never_forwards_them_to_a_replacement_host() {
    use integrations::Integration;
    let s = server(Some(OWNER)).await;
    let settings = json!({"host":"localhost","port":587,"encryption":"STARTTLS","from":"library@example.com","username":"private-username","password":"private-password"});
    let saved = s.connections.store().create(&smtp::Smtp, "smtp", smtp::Smtp.roles(), settings.clone()).await.unwrap();
    let uri = format!("/api/v1/connections/{}", saved.id);
    let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert!(!list.to_string().contains("private-"));
    assert_eq!(list["items"][0]["name"], "Mail server");
    assert_eq!(list["items"][0]["secret_endings"], json!({}));
    assert_eq!(list["items"][0]["secrets_set"], json!(["password", "username"]));
    let response = s.send(Method::PATCH, &uri, Some(json!({"settings":{"host":"elsewhere.example.com"}}))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(response).await["details"]["reason"], "smtp.invalid");
    assert_eq!(s.connections.store().get(saved.id).await.unwrap().unwrap().config, saved.config);
    let named = s.send(Method::PATCH, &uri, Some(json!({"name":"Mail"}))).await;
    assert_eq!(named.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let another = json!({"integration":"smtp","settings":settings});
    for _ in 0..4 {
        let exists = s.send(Method::POST, "/api/v1/connections", Some(another.clone())).await;
        assert_eq!(exists.status(), StatusCode::CONFLICT);
        assert_eq!(json(exists).await["details"]["reason"], "smtp.exists");
    }
    let limited = s.send(Method::POST, "/api/v1/connections", Some(another)).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()["retry-after"], "60");
    assert_eq!(json(limited).await["details"]["reason"], "rate_limited");
    assert_eq!(s.send(Method::DELETE, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.send(Method::DELETE, &uri, None).await.status(), StatusCode::NOT_FOUND);
    assert!(s.connections.store().get(saved.id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_tmdb_key_the_environment_sets_is_shown_used_and_tested() {
    use integrations::Configured;
    let set = |key: &str| {
        let settings = json!({ "api_key": key });
        Configured::new(&metadata_tmdb::Tmdb::default(), metadata_tmdb::CONFIGURED, settings).unwrap()
    };
    let uri = format!("/api/v1/connections/{}", metadata_tmdb::CONFIGURED);

    let s = server_with(Some(OWNER), vec![set(KEY)]).await;
    s.connections.open(metadata_tmdb::CONFIGURED).await.unwrap();
    assert!(metadata::provider(&s.connections).await.unwrap().is_some());

    let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert!(!list.to_string().contains(KEY));
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
    let shown = &list["items"][0];
    assert_eq!((&shown["set_by"], &shown["secrets_set"]), (&json!("environment"), &json!(["api_key"])));
    assert_eq!(shown["secret_endings"]["api_key"], KEY[KEY.len() - 4..]);

    // Tested, with nothing to change.
    let asked = s.fake.requests();
    let tested = s.send(Method::PATCH, &uri, Some(json!({}))).await;
    assert_eq!(tested.status(), StatusCode::OK);
    assert_eq!(json(tested).await["connection"]["health"]["state"], "online");
    assert!(s.fake.requests() > asked, "TMDB was asked again");

    let s = server_with(Some(OWNER), vec![set("ffffffffffffffffffffffffffffffff")]).await;
    s.connections.open(metadata_tmdb::CONFIGURED).await.unwrap_err();
    let refused = s.send(Method::PATCH, &uri, Some(json!({}))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = json(refused).await;
    assert_eq!(refused["details"]["reason"], "tmdb.key_refused");
    assert_eq!(refused["message"], "The connection didn't open. Check its settings.", "no change was sent");
    let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert_eq!((&list["items"][0]["name"], &list["items"][0]["health"]["state"]), (&json!("TMDB"), &json!("offline")));
}

#[tokio::test]
async fn a_mail_server_the_environment_sets_is_shown_and_tested_but_not_changed() {
    use integrations::{Configured, Integration};
    let settings = |host: &str| json!({"host":host,"port":1,"encryption":"TLS","from":"library@example.com","username":"private-username","password":"private-password"});
    let configured = Configured::new(&smtp::Smtp, smtp::CONFIGURED, settings("127.0.0.1")).unwrap();
    let s = server_with(Some(OWNER), vec![configured]).await;
    // One saved before the environment set another.
    let roles = r#"["notifier"]"#;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO connections(id,integration,name,roles,config,created,updated) VALUES(?1,'smtp','smtp',?2,'{}',1,1)")
        .bind(Uuid::from_u128(9)).bind(roles).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.connections.open(smtp::CONFIGURED).await.unwrap();

    let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert!(!list.to_string().contains("private-"));
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
    let shown = &list["items"][0];
    assert_eq!((&shown["set_by"], &shown["name"]), (&json!("environment"), &json!("Mail server")));
    assert_eq!(shown["config"]["host"], "127.0.0.1");

    let uri = format!("/api/v1/connections/{}", smtp::CONFIGURED);
    let new = json!({"integration":smtp::Smtp.id(),"settings":settings("elsewhere.example.com")});
    let change = json!({"settings":settings("elsewhere.example.com")});
    for (method, uri, body) in [
        (Method::POST, "/api/v1/connections", Some(new)),
        (Method::PATCH, &uri, Some(change)),
        (Method::PATCH, &uri, Some(json!({ "name": "Mine" }))),
        (Method::DELETE, &uri, None),
    ] {
        let refused = s.send(method.clone(), uri, body).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT, "{method}");
        assert_eq!(
            json(refused).await["message"],
            "The server's environment sets this connection, so it's changed there."
        );
    }
    for method in [Method::PATCH, Method::DELETE] {
        let body = (method == Method::PATCH).then(|| json!({}));
        let hidden = s.send(method, &format!("/api/v1/connections/{}", Uuid::from_u128(9)), body).await;
        assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    }
    let tested = s.send(Method::PATCH, &uri, Some(json!({}))).await;
    assert_eq!(tested.status(), StatusCode::UNPROCESSABLE_ENTITY, "nothing listens there");
    assert_eq!(json(tested).await["details"]["reason"], "cant_connect");
    let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert_eq!(list["items"][0]["health"]["state"], "offline");
}
