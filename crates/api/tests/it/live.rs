//! Live TV through the API: a provider added and its lineup read, the
//! editor and groups for administrators, and what profiles see within
//! their limits: a kids' profile only its groups, one without Live TV
//! nothing, and a provider's address and credentials never sent.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::get;
use context::Context;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };
const GRAN: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(6), admin: false };

struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kid") => Some(KID),
            Some("gran") => Some(GRAN),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

const PLAYLIST: &str = "#EXTM3U\n\
#EXTINF:-1 tvg-id=\"cbeebies\" tvg-logo=\"LOGO/logo.png\" group-title=\"UK| Kids\",CBeebies\nBASE/live/secret-token/1.ts\n\
#EXTINF:-1 tvg-id=\"nickjr\" group-title=\"UK| Kids\",Nick Jr\nBASE/live/secret-token/2.ts\n\
#EXTINF:-1 tvg-id=\"film4\" group-title=\"UK| Movies\",Film4 HD\nBASE/live/secret-token/3.ts\n\
#EXTINF:-1 tvg-id=\"news\" group-title=\"News\",News 24\nBASE/live/secret-token/4.ts\n";

/// A one-pixel PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8,
    6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0, 1, 0, 0, 5, 0, 1,
    0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

struct Server {
    _dir: tempfile::TempDir,
    api: Served,
    live: live::Live,
    db: db::Db,
    base: String,
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = PLAYLIST.replace("BASE", &base).replace("LOGO", &base);
    // The same, naming its guide.
    let guided = playlist.replacen("#EXTM3U", &format!("#EXTM3U url-tvg=\"{base}/guide.xml\""), 1);
    let guide = "<tv><channel id=\"film4\"><display-name>Film4</display-name></channel></tv>";
    let app = Router::new()
        .route("/list.m3u", get(move || std::future::ready(playlist.clone())))
        .route("/guided.m3u", get(move || std::future::ready(guided.clone())))
        .route("/guide.xml", get(move || std::future::ready(guide)))
        .route("/logo.png", get(|| async { PNG.to_vec() }));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::system();
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in
        [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KID, "Kid", 3, 0), (GRAN, "Gran", 3, 0)]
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let live = live::Live::with(context.clone(), db.clone(), connections.clone(), Some(blobs), Vec::new());
    let api = Api::new(context, db.clone(), accounts, catalog, connections, jobs, Arc::new(As)).with_live(live.clone());
    Server { _dir: dir, api: api.into(), live, db, base }
}

impl Server {
    async fn send(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        let response = self.api.router().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = response.status();
        (status, response.into_body().collect().await.unwrap().to_bytes().to_vec())
    }

    async fn json(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, bytes) = self.send(who, method, uri, body).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self, who: &str, uri: &str) -> (StatusCode, Value) {
        self.json(who, Method::GET, uri, None).await
    }

    /// The names of the channels `who` sees at `uri`.
    async fn names(&self, who: &str, uri: &str) -> Vec<String> {
        let (status, page) = self.get(who, uri).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect()
    }
}

#[tokio::test]
async fn live_tv_through_the_api_within_each_profiles_limits() {
    let s = server().await;
    // Added through the API, and its lineup read.
    let address = format!("{}/list.m3u", s.base);
    // A limit that can't be used is refused before anything is added.
    let body =
        json!({ "integration": "m3u", "name": "IPTV", "settings": { "address": address }, "connection_limit": 0 });
    let (status, _) = s.json("owner", Method::POST, "/api/v1/live/providers", Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(s.get("owner", "/api/v1/live/providers").await.1["items"], json!([]));
    let (status, added) = s
        .json(
            "owner",
            Method::POST,
            "/api/v1/live/providers",
            Some(json!({ "integration": "m3u", "name": "IPTV", "settings": { "address": address }, "connection_limit": 2 })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["provider"]["connection_limit"], 2, "set as it's added, in the one call");
    let id: Uuid = added["provider"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(added["facts"][0]["key"], "live.lineup");
    s.live.refresh(id).await.unwrap();

    let (status, providers) = s.get("owner", "/api/v1/live/providers").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(providers["items"][0]["channels"], 4);
    // Members can't see providers, nor change the lineup.
    assert_eq!(s.get("sam", "/api/v1/live/providers").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get("sam", "/api/v1/live/lineup").await.0, StatusCode::FORBIDDEN);

    // Everything sent, everywhere, holds neither the address nor the token.
    for (who, uri) in [
        ("owner", "/api/v1/live/providers".to_owned()),
        ("owner", "/api/v1/live/lineup".to_owned()),
        ("owner", "/api/v1/live/admin/groups".to_owned()),
        ("sam", "/api/v1/live/channels".to_owned()),
        ("sam", "/api/v1/live/guide?from=0&to=3600000".to_owned()),
        ("sam", "/api/v1/live/groups".to_owned()),
    ] {
        let (status, body) = s.send(who, Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let text = String::from_utf8(body).unwrap();
        assert!(!text.contains("secret-token") && !text.contains(&s.base), "{uri} sent the provider's address: {text}");
    }

    // The groups, cleaned of their regions, in the provider's order.
    let (_, groups) = s.get("sam", "/api/v1/live/groups").await;
    let names: Vec<&str> = groups["items"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Kids", "Movies", "News"]);
    let kids = groups["items"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(groups["items"][0]["region"], "UK");

    // The kid sees only Kids; Gran doesn't watch Live TV.
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    let kid_limits = limits::Limits { live_groups: Some(vec![kids.parse().unwrap()]), ..limits::Limits::default() };
    limits.set(KID.profile, kid_limits).await.unwrap();
    let no_tv = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..limits::Limits::default() };
    limits.set(GRAN.profile, no_tv).await.unwrap();

    assert_eq!(s.names("sam", "/api/v1/live/channels").await, ["CBeebies", "Nick Jr", "Film4 HD", "News 24"]);
    assert_eq!(s.names("kid", "/api/v1/live/channels").await, ["CBeebies", "Nick Jr"]);
    assert!(s.names("kid", "/api/v1/live/channels?q=Film").await.is_empty());
    let (_, kid_groups) = s.get("kid", "/api/v1/live/groups").await;
    assert_eq!(kid_groups["items"].as_array().unwrap().len(), 1);
    let (_, guide) = s.get("kid", "/api/v1/live/guide?from=0&to=3600000").await;
    assert_eq!(guide["total"], 2);
    assert_eq!(s.get("gran", "/api/v1/live/channels").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get("gran", "/api/v1/live/groups").await.0, StatusCode::FORBIDDEN);

    // A channel the kid doesn't see: no logo, no favorite.
    let (_, all) = s.get("sam", "/api/v1/live/channels").await;
    let film = all["items"][2]["id"].as_str().unwrap().to_owned();
    let cbeebies = all["items"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(all["items"][0]["logo"], true);
    let (status, _) = s.send("kid", Method::GET, &format!("/api/v1/live/channels/{film}/logo"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s.send("kid", Method::PUT, &format!("/api/v1/live/channels/{film}/favorite"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // One it does: its logo, fetched through the provider, and starred.
    let (status, logo) = s.send("kid", Method::GET, &format!("/api/v1/live/channels/{cbeebies}/logo"), None).await;
    assert_eq!((status, logo.as_slice()), (StatusCode::OK, PNG));
    let (status, _) = s.send("kid", Method::PUT, &format!("/api/v1/live/channels/{cbeebies}/favorite"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(s.names("kid", "/api/v1/live/channels?favorites=true").await, ["CBeebies"]);
    assert!(s.names("sam", "/api/v1/live/channels?favorites=true").await.is_empty(), "favorites are each profile's");

    // Pins: only groups it sees, at most 8.
    let movies = groups["items"][1]["id"].as_str().unwrap();
    let (status, _) = s.json("kid", Method::PUT, "/api/v1/live/pins", Some(json!({ "groups": [movies] }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s.json("kid", Method::PUT, "/api/v1/live/pins", Some(json!({ "groups": [kids] }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, start) = s.get("kid", "/api/v1/live/start").await;
    assert_eq!((start["pinned"].as_bool(), start["favorites"].as_bool()), (Some(true), Some(true)));

    // Hidden by an administrator: nobody's to watch.
    let (status, _) = s
        .json("owner", Method::PATCH, &format!("/api/v1/live/lineup/{cbeebies}"), Some(json!({ "hidden": true })))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.names("kid", "/api/v1/live/channels").await, ["Nick Jr"]);
    let (_, lineup) = s.get("owner", "/api/v1/live/lineup?state=hidden").await;
    assert_eq!((lineup["total"].as_i64(), lineup["counts"]["all"].as_i64()), (Some(1), Some(4)));

    // Everything matching, but the channels unticked after choosing it.
    let body = json!({ "all_matching": {}, "except": [film], "hidden": true });
    let (status, changed) = s.json("owner", Method::POST, "/api/v1/live/lineup/bulk", Some(body)).await;
    assert_eq!((status, changed["changed"].as_i64()), (StatusCode::OK, Some(3)), "{changed}");
    assert_eq!(s.names("sam", "/api/v1/live/channels").await, ["Film4 HD"]);
    let body = json!({ "all_matching": { "state": "hidden" }, "hidden": false });
    let (status, changed) = s.json("owner", Method::POST, "/api/v1/live/lineup/bulk", Some(body)).await;
    assert_eq!((status, changed["changed"].as_i64()), (StatusCode::OK, Some(3)), "{changed}");

    // No region: News, whose group has none.
    let (status, lineup) = s.get("owner", "/api/v1/live/lineup?no_region=true").await;
    assert_eq!((status, lineup["counts"]["all"].as_i64()), (StatusCode::OK, Some(1)), "{lineup}");
    assert_eq!(lineup["items"][0]["name"], "News 24");
    let (status, _) = s.get("owner", "/api/v1/live/lineup?no_region=true&region=UK").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a region and no region together");
    let body = json!({ "all_matching": { "no_region": true }, "hidden": true });
    let (status, changed) = s.json("owner", Method::POST, "/api/v1/live/lineup/bulk", Some(body)).await;
    assert_eq!((status, changed["changed"].as_i64()), (StatusCode::OK, Some(1)), "{changed}");
    let body = json!({ "all_matching": { "no_region": true }, "hidden": false });
    let (status, changed) = s.json("owner", Method::POST, "/api/v1/live/lineup/bulk", Some(body)).await;
    assert_eq!((status, changed["changed"].as_i64()), (StatusCode::OK, Some(1)), "{changed}");

    // Groups hidden and shown many at once, as a region's Hide all.
    let news = groups["items"][2]["id"].as_str().unwrap().to_owned();
    let body = json!({ "ids": [movies, news], "hidden": true });
    let (status, _) = s.send("owner", Method::POST, "/api/v1/live/admin/groups/bulk", Some(body.clone())).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, shown) = s.get("sam", "/api/v1/live/groups").await;
    let names: Vec<&str> = shown["items"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Kids"]);
    assert_eq!(
        s.send("sam", Method::POST, "/api/v1/live/admin/groups/bulk", Some(body)).await.0,
        StatusCode::FORBIDDEN
    );
    let body = json!({ "ids": [movies, news, Uuid::nil()], "hidden": false });
    let (status, _) = s.send("owner", Method::POST, "/api/v1/live/admin/groups/bulk", Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "one no longer there is passed over");
    let (_, shown) = s.get("sam", "/api/v1/live/groups").await;
    assert_eq!(shown["items"].as_array().unwrap().len(), 3);
    let many: Vec<Uuid> = (0..5_001).map(Uuid::from_u128).collect();
    let body = json!({ "ids": many, "seen": true });
    let (status, _) = s.send("owner", Method::POST, "/api/v1/live/admin/groups/bulk", Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, settings) = s.get("owner", "/api/v1/live/settings").await;
    assert_eq!((status, settings["days_ahead"].as_i64()), (StatusCode::OK, Some(7)));
    assert_eq!(settings["recordings_folder_set"], false, "{settings}");
}

#[tokio::test]
async fn a_provider_takes_its_playlists_guide_with_it_whichever_route_removes_it() {
    let s = server().await;
    for route in ["/api/v1/live/providers", "/api/v1/connections"] {
        let settings = json!({ "address": format!("{}/guided.m3u", s.base) });
        let body = json!({ "integration": "m3u", "name": "IPTV", "settings": settings });
        let (_, added) = s.json("owner", Method::POST, "/api/v1/live/providers", Some(body)).await;
        let id: Uuid = added["provider"]["id"].as_str().unwrap().parse().unwrap();
        s.live.refresh(id).await.unwrap();
        assert_eq!(s.live.guides().await.unwrap().len(), 1, "the playlist's");

        let uri = format!("{route}/{id}");
        assert_eq!(s.send("owner", Method::DELETE, &uri, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(s.live.guides().await.unwrap().len(), 0, "{route}");
        let (_, connections) = s.get("owner", "/api/v1/connections").await;
        assert_eq!(connections["items"], json!([]), "{route}: {connections}");
        assert_eq!(s.send("owner", Method::DELETE, &uri, None).await.0, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn a_providers_test_tells_a_setting_thats_refused_from_one_that_didnt_open() {
    let s = server().await;
    let test = async |settings: Value| {
        let body = json!({ "integration": "m3u", "settings": settings });
        let (status, refused) = s.json("owner", Method::POST, "/api/v1/live/providers/test", Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        refused
    };
    // Settings that can't be used, so nothing was asked: which, and why, as adding it says.
    let settings = json!({ "address": 5 });
    let refused = test(settings.clone()).await;
    assert_eq!(refused["message"], "The secret “address” must be text, or null to remove it.");
    assert_eq!(refused["details"], json!({ "fields": { "settings": refused["message"] } }));
    let body = json!({ "integration": "m3u", "settings": settings });
    let (_, added) = s.json("owner", Method::POST, "/api/v1/live/providers", Some(body)).await;
    assert_eq!((&added["message"], &added["details"]), (&refused["message"], &refused["details"]));
    // One that was asked, and has nothing there.
    let refused = test(json!({ "address": format!("{}/none.m3u", s.base) })).await;
    assert_eq!(refused["details"], json!({ "reason": "live.not_found" }));
}

#[tokio::test]
async fn a_provider_whose_limit_the_database_refuses_is_not_added() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_limits BEFORE UPDATE OF connection_limit ON live_providers
         WHEN NEW.connection_limit IS NOT NULL BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let address = format!("{}/list.m3u", s.base);
    let body =
        json!({ "integration": "m3u", "name": "IPTV", "settings": { "address": address }, "connection_limit": 2 });
    let (status, _) = s.json("owner", Method::POST, "/api/v1/live/providers", Some(body.clone())).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "the error is true");
    assert_eq!(s.get("owner", "/api/v1/live/providers").await.1["items"], json!([]), "nothing half added");
    assert!(s.live.connections().store().list().await.unwrap().is_empty(), "nor its connection");

    // Tried again once the database takes it, it's added once.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DROP TRIGGER refuse_limits").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, added) = s.json("owner", Method::POST, "/api/v1/live/providers", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["provider"]["connection_limit"], 2);
    assert_eq!(s.get("owner", "/api/v1/live/providers").await.1["items"].as_array().unwrap().len(), 1);
}
