//! The Jellyfin-compatible API as Swiftfin and Infuse use it, in front of
//! the server's own: signing in, finding the movies, playing one, and its
//! progress shared with the server's own players both ways.

#![allow(clippy::unwrap_used)]

mod moonbase;
mod moonbase_tmdb;
mod playback_users;
mod progressive;
mod validation;

use crate::shapes;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, SESSION_COOKIE, SessionAuth};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const APP: &str = r#"MediaBrowser Client="Infuse", Device="Apple TV", DeviceId="atv-1", Version="8.1""#;
/// The movie's length.
const DURATION_MS: i64 = 6_000_000;
const TICKS_PER_MS: i64 = 10_000;

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    router: Router,
    /// The server's own session cookie.
    cookie: String,
    work: Uuid,
    bytes: Vec<u8>,
    accounts: accounts::Accounts,
    /// Profiles' limits, as the server's API sets them.
    limits: limits::ProfileLimits,
    db: db::Db,
    catalog: catalog::Catalog,
    playback: playback::Playback,
}

/// A server with one account and one movie, an MP4 of H.264 and AAC,
/// scanned and probed, and no transcoder.
async fn server() -> Server {
    server_of(&["Heat (1995).mp4"]).await
}

/// The server with the movie on the files given, each alike.
async fn server_of(names: &[&str]) -> Server {
    server_with_files(names, false).await
}

/// Distinct files need different fingerprints or the scanner groups them as copies.
async fn server_with_files(names: &[&str], distinct: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let code = accounts.setup_code().await.unwrap().unwrap();
    let signed_in = accounts.setup(&code, "sam", PASSWORD, None, &device).await.unwrap();
    let cookie = format!("{SESSION_COOKIE}={}", signed_in.token.expose());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..10_000u32).map(|n| (n % 251) as u8).collect();
    for (i, name) in names.iter().enumerate() {
        let film = media.path().join(name);
        std::fs::create_dir_all(film.parent().unwrap()).unwrap();
        std::fs::write(&film, &bytes[if distinct { i } else { 0 }..]).unwrap();
        let file = std::fs::File::options().write(true).open(&film).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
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
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(location, || false).await.unwrap();
    let info = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(DURATION_MS),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(1280),
                height: Some(720),
                ..MediaStream::default()
            },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                language: Some("eng".into()),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    };
    let files = catalog.files_to_probe(location, 1, None, 10).await.unwrap();
    assert_eq!(files.len(), names.len());
    for file in files {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    catalog.recount_copy_durations(None).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let db_kept = db.clone();
    let catalog_kept = catalog.clone();
    let named = accounts.clone();
    let api = Api::new(
        context.clone(),
        db,
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs.clone(),
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback.clone());
    // Apps' devices are among the account's (jellyfin.md#downloads).
    let downloads = playback::Downloads::new(playback.clone(), dir.path().join("conversions"));
    downloads.set_jobs(jobs);
    let api = api.with_downloads(downloads.clone());
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog,
        playback.clone(),
        None,
        limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone())),
        &[5; 32],
        api.server_language(),
    )
    .with_downloads(downloads);
    let api = api.with_front(Arc::new(move |router| jellyfin.in_front_of(router)));
    Server {
        _dir: dir,
        _media: media,
        clock,
        router: api.router(),
        cookie,
        work,
        bytes,
        accounts: named,
        limits: profile_limits,
        db: db_kept,
        catalog: catalog_kept,
        playback,
    }
}

impl Server {
    /// Makes the profile a member under `limits`.
    async fn limit(&self, user: &str, limits: limits::Limits) {
        let profile = Uuid::parse_str(user).unwrap();
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE profiles SET role = 3 WHERE id = ?1").bind(profile).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        self.limits.set(profile, limits).await.unwrap();
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// A request from the app, signed in with `token`.
    async fn app(&self, method: Method, uri: &str, body: Option<Value>, token: &str) -> Response {
        let authorization = format!(r#"{APP}, Token="{token}""#);
        self.send(method, uri, body, &[("authorization", &authorization)]).await
    }

    /// A request from the server's own web client.
    async fn web(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        self.send(method, uri, body, &[("cookie", &self.cookie), ("x-requested-with", "web")]).await
    }

    /// Signs the app in: its token, and the user's id.
    async fn sign_in(&self) -> (String, String) {
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let answer = self.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", APP)]).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json(answer).await;
        (answer["AccessToken"].as_str().unwrap().to_owned(), answer["User"]["Id"].as_str().unwrap().to_owned())
    }

    fn id(&self) -> String {
        self.work.simple().to_string()
    }

    /// Plays the movie in the web client, and stops at `at_ms`.
    async fn play_on_the_web(&self, at_ms: i64) -> Value {
        let body = json!({
            "work": self.work,
            "device": "00000000-0000-0000-0000-00000000000a",
            "profile": { "containers": ["mp4"], "video": [{ "codec": "h264" }], "audio_decode": ["aac"] },
        });
        let played = self.web(Method::POST, "/api/v1/play", Some(body)).await;
        assert_eq!(played.status(), StatusCode::OK);
        let decision = json(played).await;
        let report = format!("/api/v1/playback/{}/report", decision["session"].as_str().unwrap());
        self.clock.advance(Duration::from_secs(5));
        let stopped = self.web(Method::POST, &report, Some(json!({ "position_ms": at_ms, "state": "stopped" }))).await;
        assert_eq!(stopped.status(), StatusCode::OK);
        decision
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[tokio::test]
async fn ping_and_branding_before_sign_in() {
    let s = server().await;
    for method in [Method::GET, Method::POST] {
        for accept in [None, Some("*/*"), Some("application/json"), Some("text/plain"), Some("application/xml")] {
            let header = accept.map(|value| ("accept", value));
            let ping = s.send(method.clone(), "/System/Ping", None, header.as_slice()).await;
            assert_eq!(ping.status(), StatusCode::OK);
            assert_eq!(ping.headers()[header::CONTENT_TYPE], "application/json; charset=utf-8");
            assert_eq!(bytes(ping).await, br#""Jellyfin Server""#);
        }
    }
    let options = json(s.send(Method::GET, "/Branding/Configuration", None, &[]).await).await;
    assert_eq!(options, json!({"SplashscreenEnabled": false}));
    for uri in ["/Branding/Css", "/Branding/Css.css"] {
        let css = s.send(Method::GET, uri, None, &[]).await;
        assert_eq!(css.status(), StatusCode::OK);
        assert_eq!(css.headers()[header::CONTENT_TYPE], "text/css; charset=utf-8");
        assert!(bytes(css).await.is_empty());
    }
}

#[tokio::test]
async fn cultures_list_each_supported_language_with_its_codes_in_jellyfin_order() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let list = json(s.app(Method::GET, "/Localization/Cultures", None, &token).await).await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 183);
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let code = row["TwoLetterISOLanguageName"].as_str().unwrap();
        assert!(seen.insert(code));
        assert_eq!(row["ThreeLetterISOLanguageName"], row["ThreeLetterISOLanguageNames"][0]);
    }
    let find = |code: &str| rows.iter().find(|row| row["TwoLetterISOLanguageName"] == code).unwrap();
    assert_eq!(find("ab")["ThreeLetterISOLanguageNames"], json!(["abk"]));
    assert_eq!(find("de")["ThreeLetterISOLanguageNames"], json!(["deu", "ger"]));

    let change = json!({
        "AudioLanguagePreference": find("ab")["ThreeLetterISOLanguageName"],
        "SubtitleLanguagePreference": find("de")["ThreeLetterISOLanguageName"],
    });
    let saved = s.app(Method::POST, "/Users/Configuration", Some(change), &token).await;
    assert_eq!(saved.status(), StatusCode::NO_CONTENT);
    let me = json(s.app(Method::GET, "/Users/Me", None, &token).await).await;
    assert_eq!(me["Configuration"]["AudioLanguagePreference"], "abk");
    assert_eq!(me["Configuration"]["SubtitleLanguagePreference"], "ger");
}

#[tokio::test]
async fn an_app_finds_the_server_and_signs_in_with_a_password() {
    let s = server().await;
    let public = s.send(Method::GET, "/System/Info/Public", None, &[]).await;
    assert_eq!(public.status(), StatusCode::OK);
    let public = json(public).await;
    shapes::check("PublicSystemInfo", &public);
    assert_eq!(public["ProductName"], "Jellyfin Server");
    assert_eq!(public["ServerName"], "Bosh", "until it's named");
    s.accounts.set_server_name("Home").await.unwrap();
    let named = json(s.send(Method::GET, "/System/Info/Public", None, &[]).await).await;
    assert_eq!(named["ServerName"], "Home", "the name an administrator gave it");
    assert!(public["StartupWizardCompleted"].as_bool().unwrap());
    let server_id = public["Id"].as_str().unwrap().to_owned();
    assert_eq!(server_id.len(), 32);

    let wrong = json!({ "Username": "sam", "Pw": "not it" });
    let refused = s.send(Method::POST, "/Users/AuthenticateByName", Some(wrong), &[("authorization", APP)]).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let answer = s.send(Method::POST, "/users/authenticatebyname", Some(body), &[("authorization", APP)]).await;
    assert_eq!(answer.status(), StatusCode::OK, "paths are read in any case");
    let answer = json(answer).await;
    shapes::check("AuthenticationResult", &answer);
    shapes::check("UserDto", &answer["User"]);
    shapes::check("SessionInfoDto", &answer["SessionInfo"]);
    assert_eq!(answer["ServerId"], server_id.as_str());
    assert_eq!(answer["User"]["Name"], "sam");
    assert_eq!(answer["User"]["Policy"]["IsAdministrator"], false, "the API administers nothing");
    let token = answer["AccessToken"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 64);

    assert_eq!(s.send(Method::GET, "/Users/Me", None, &[]).await.status(), StatusCode::UNAUTHORIZED);
    let me = s.app(Method::GET, "/Users/Me", None, &token).await;
    assert_eq!(me.status(), StatusCode::OK);
    assert_eq!(json(me).await["Id"], answer["User"]["Id"]);
    let with_header = s.send(Method::GET, "/System/Info", None, &[("x-emby-token", &token)]).await;
    assert_eq!(with_header.status(), StatusCode::OK);
    shapes::check("SystemInfo", &json(with_header).await);
    let in_query = s.send(Method::GET, &format!("/System/Info?api_key={token}"), None, &[]).await;
    assert_eq!(in_query.status(), StatusCode::OK);

    let out = s.app(Method::POST, "/Sessions/Logout", None, &token).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.app(Method::GET, "/Users/Me", None, &token).await.status(), StatusCode::UNAUTHORIZED);
    let again = s.app(Method::POST, "/Sessions/Logout", None, &token).await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED, "it's gone");

    // An account held for its password: its token does nothing else, but
    // signs out.
    let (token, _) = s.sign_in().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_change_needed = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.app(Method::GET, "/Users/Me", None, &token).await.status(), StatusCode::UNAUTHORIZED);
    let out = s.app(Method::POST, "/Sessions/Logout", None, &token).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(left, 0);
    let unsent = s.send(Method::POST, "/Sessions/Logout", None, &[("authorization", APP)]).await;
    assert_eq!(unsent.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_sign_in_whose_body_never_comes_is_let_go() {
    let s = server().await;
    tokio::time::pause();
    // The body's first bytes, then nothing.
    let trickle = futures_util::stream::once(async { Ok::<_, std::io::Error>(axum::body::Bytes::from("{\"User")) })
        .chain(futures_util::stream::pending());
    let request = Request::builder()
        .method(Method::POST)
        .uri("/Users/AuthenticateByName")
        .header("content-type", "application/json")
        .header("authorization", APP)
        .body(Body::from_stream(trickle))
        .unwrap();
    let answer = s.router.clone().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn infuse_gets_grouping_options_and_its_setup_probes_are_answered() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let views = json(s.app(Method::GET, "/UserViews", None, &token).await).await;
    let library = &views["Items"][0];
    let expected = json!([{ "Name": "Movies", "Id": library["Id"] }]);
    for path in ["/UserViews/GroupingOptions".to_owned(), format!("/Users/{user}/GroupingOptions")] {
        let response = s.app(Method::GET, &path, None, &token).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(json(response).await, expected);
    }
    let other = format!("/Users/{}/GroupingOptions", Uuid::nil().simple());
    assert_eq!(s.app(Method::GET, &other, None, &token).await.status(), StatusCode::NOT_FOUND);

    for path in ["/Plugins", "/Packages"] {
        let response = s.app(Method::GET, path, None, &token).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(json(response).await, json!([]));
        assert_eq!(s.send(Method::GET, path, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
    }
    let path = "/Library/VirtualFolders";
    assert_eq!(s.app(Method::GET, path, None, &token).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.send(Method::GET, path, None, &[("authorization", APP)]).await.status(), StatusCode::UNAUTHORIZED);
}

/// LatestArr offers a choice of libraries from `/Library/MediaFolders`:
/// those the profile may open, by name, as `/UserViews` gives them, and
/// none hidden.
#[tokio::test]
async fn a_tool_lists_the_libraries_the_profile_may_open() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let connection: Uuid =
        sqlx::query_scalar("SELECT connection_id FROM locations").fetch_one(s.db.read()).await.unwrap();
    let empty = |name: &str, kind: &str| {
        let root = s._dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        NewLibrary {
            name: name.into(),
            kind: kind.into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: root.to_str().unwrap().to_owned() }],
        }
    };
    let anime = s.catalog.add_library(empty("anime", "shows")).await.unwrap().library.id;
    let archive = s.catalog.add_library(empty("Archive", "movies")).await.unwrap().library.id;
    let movies: Uuid =
        sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'Movies'").fetch_one(s.db.read()).await.unwrap();
    // Sam's a member here, kept out of the archive.
    s.limit(&user, limits::Limits { libraries: Some(vec![movies, anime]), ..limits::Limits::default() }).await;

    let folders = s.app(Method::GET, "/Library/MediaFolders", None, &token).await;
    assert_eq!(folders.status(), StatusCode::OK);
    let folders = json(folders).await;
    shapes::check("BaseItemDtoQueryResult", &folders);
    let names: Vec<&str> = folders["Items"].as_array().unwrap().iter().map(|f| f["Name"].as_str().unwrap()).collect();
    assert_eq!(names, ["anime", "Movies"], "by name, in any case, and not the archive");
    assert_eq!(folders["TotalRecordCount"], 2);
    for folder in folders["Items"].as_array().unwrap() {
        shapes::check("BaseItemDto", folder);
        assert_eq!(folder["Type"], "CollectionFolder");
        assert!(folder.get("Path").is_none(), "no folders on disk");
    }
    assert_eq!(folders["Items"][0]["CollectionType"], "tvshows");
    assert_ne!(folders["Items"][0]["Id"], archive.simple().to_string());

    // The same libraries as the profile's views.
    let views = json(s.app(Method::GET, "/UserViews", None, &token).await).await;
    let mut ids: Vec<&Value> = views["Items"].as_array().unwrap().iter().map(|v| &v["Id"]).collect();
    ids.sort_by_key(|id| id.as_str());
    let mut listed: Vec<&Value> = folders["Items"].as_array().unwrap().iter().map(|v| &v["Id"]).collect();
    listed.sort_by_key(|id| id.as_str());
    assert_eq!(ids, listed);

    let shown = json(s.app(Method::GET, "/Library/MediaFolders?isHidden=false", None, &token).await).await;
    assert_eq!(shown, folders);
    let hidden = json(s.app(Method::GET, "/Library/MediaFolders?IsHidden=true", None, &token).await).await;
    assert_eq!(hidden, json!({ "Items": [], "TotalRecordCount": 0, "StartIndex": 0 }));
    let path = "/Library/MediaFolders";
    assert_eq!(s.send(Method::GET, path, None, &[("authorization", APP)]).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_servers_own_api_still_answers_behind_it() {
    let s = server().await;
    let me = s.web(Method::GET, "/api/v1/me", None).await;
    assert_eq!(me.status(), StatusCode::OK);
    let (token, _) = s.sign_in().await;
    let not_a_session = s.send(Method::GET, "/api/v1/me", None, &[("authorization", &format!("Bearer {token}"))]).await;
    assert_eq!(not_a_session.status(), StatusCode::UNAUTHORIZED, "a Jellyfin token is only Jellyfin's");
}

#[tokio::test]
async fn an_app_lists_the_movie_libraries_and_opens_a_movie() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let views = json(s.app(Method::GET, &format!("/Users/{user}/Views"), None, &token).await).await;
    shapes::check("BaseItemDtoQueryResult", &views);
    assert_eq!(views["TotalRecordCount"], 1);
    let view = &views["Items"][0];
    shapes::check("BaseItemDto", view);
    assert_eq!((view["Name"].as_str(), view["CollectionType"].as_str()), (Some("Movies"), Some("movies")));

    let parent = view["Id"].as_str().unwrap();
    let uri = format!("/Users/{user}/Items?ParentId={parent}&IncludeItemTypes=Movie&Recursive=true&Fields=Overview");
    let movies = json(s.app(Method::GET, &uri, None, &token).await).await;
    shapes::check("BaseItemDtoQueryResult", &movies);
    assert_eq!(movies["TotalRecordCount"], 1);
    let movie = &movies["Items"][0];
    shapes::check("BaseItemDto", movie);
    assert_eq!((movie["Id"].as_str(), movie["Type"].as_str()), (Some(s.id().as_str()), Some("Movie")));
    shapes::check("UserItemDataDto", &movie["UserData"]);
    for (asked, found) in [("NameStartsWith=h", 1), ("NameStartsWith=t", 0), ("SearchTerm=ea", 1), ("Limit=1", 1)] {
        let uri = format!("/Items?ParentId={parent}&{asked}");
        let listed = json(s.app(Method::GET, &uri, None, &token).await).await;
        assert_eq!(listed["Items"].as_array().unwrap().len(), found, "{asked}");
    }
    let past = json(s.app(Method::GET, &format!("/Items?ParentId={parent}&StartIndex=5"), None, &token).await).await;
    assert_eq!((past["TotalRecordCount"].as_u64(), past["Items"].as_array().unwrap().len()), (Some(1), 0));

    let opened = s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await;
    assert_eq!(opened.status(), StatusCode::OK);
    let opened = json(opened).await;
    shapes::check("BaseItemDto", &opened);
    assert_eq!(opened["RunTimeTicks"], DURATION_MS * TICKS_PER_MS);
    let source = &opened["MediaSources"][0];
    shapes::check("MediaSourceInfo", source);
    for stream in source["MediaStreams"].as_array().unwrap() {
        shapes::check("MediaStream", stream);
    }
    assert_eq!(source["Container"], "mp4");
    let elsewhere = s.app(Method::GET, &format!("/Items/{}", "0".repeat(32)), None, &token).await;
    assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_app_plays_the_file_as_it_is_with_ranges() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let uri = format!("/Items/{}/PlaybackInfo?UserId={user}", s.id());
    let info = s.app(Method::POST, &uri, Some(json!({})), &token).await;
    assert_eq!(info.status(), StatusCode::OK);
    let info = json(info).await;
    shapes::check("PlaybackInfoResponse", &info);
    let source = &info["MediaSources"][0];
    shapes::check("MediaSourceInfo", source);
    assert_eq!(
        (source["SupportsDirectPlay"].as_bool(), source["SupportsDirectStream"].as_bool()),
        (Some(true), Some(true))
    );
    let source_id = source["Id"].as_str().unwrap();
    let play_id = info["PlaySessionId"].as_str().unwrap();

    // As players open it: with the media source alone, which stands for
    // the token.
    let url = format!("/Videos/{}/stream.mp4?Static=true&MediaSourceId={source_id}&PlaySessionId={play_id}", s.id());
    let whole = s.send(Method::GET, &url, None, &[]).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(bytes(whole).await, s.bytes);
    let part = s.send(Method::GET, &url, None, &[("range", "bytes=100-199")]).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 100-199/10000");
    assert_eq!(bytes(part).await, s.bytes[100..200]);

    let without = format!("/Videos/{}/stream?Static=true", s.id());
    assert_eq!(s.send(Method::GET, &without, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
    let guessed = format!("/Videos/{}/stream?MediaSourceId={}", s.id(), "0".repeat(32));
    assert_eq!(s.send(Method::GET, &guessed, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
    let with_token = format!("/Videos/{}/stream?Static=true&api_key={token}", s.id());
    assert_eq!(bytes(s.send(Method::GET, &with_token, None, &[]).await).await, s.bytes);

    // Signed out, the media source no longer stands for anything.
    s.app(Method::POST, "/Sessions/Logout", None, &token).await;
    assert_eq!(s.send(Method::GET, &url, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_play_stopped_in_an_app_resumes_in_the_web_client() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let info =
        json(s.app(Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({})), &token).await).await;
    let play_id = info["PlaySessionId"].as_str().unwrap().to_owned();
    let report = |ms: i64| json!({ "ItemId": s.id(), "PlaySessionId": play_id, "PositionTicks": ms * TICKS_PER_MS, "IsPaused": false });
    let started = s.app(Method::POST, "/Sessions/Playing", Some(report(0)), &token).await;
    assert_eq!(started.status(), StatusCode::NO_CONTENT);
    s.clock.advance(Duration::from_secs(10));
    let progress = s.app(Method::POST, "/Sessions/Playing/Progress", Some(report(300_000)), &token).await;
    assert_eq!(progress.status(), StatusCode::NO_CONTENT);
    s.clock.advance(Duration::from_secs(10));
    let stopped = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report(330_000)), &token).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);

    let decision = s.play_on_the_web(400_000).await;
    assert_eq!(decision["start_ms"], 330_000, "the web client resumes where the app stopped");
}

#[tokio::test]
async fn a_play_stopped_in_the_web_client_resumes_in_an_app_and_back() {
    let s = server().await;
    s.play_on_the_web(120_000).await;
    let (token, user) = s.sign_in().await;
    let opened = json(s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await).await;
    assert_eq!(opened["UserData"]["PlaybackPositionTicks"], 120_000 * TICKS_PER_MS, "the app shows the resume point");
    let resume = json(s.app(Method::GET, &format!("/Users/{user}/Items/Resume"), None, &token).await).await;
    assert_eq!(resume["Items"][0]["Id"], s.id());

    // Infuse starts at the resume point it was shown, and reports 0 first.
    let ticks = 120_000 * TICKS_PER_MS;
    let body = json!({ "StartTimeTicks": ticks });
    let info = json(s.app(Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(body), &token).await).await;
    let play_id = info["PlaySessionId"].as_str().unwrap().to_owned();
    let report = |ms: i64| json!({ "ItemId": s.id(), "PlaySessionId": play_id, "PositionTicks": ms * TICKS_PER_MS });
    s.app(Method::POST, "/Sessions/Playing", Some(report(0)), &token).await;
    let opened = json(s.app(Method::GET, &format!("/Items/{}", s.id()), None, &token).await).await;
    assert_eq!(opened["UserData"]["PlaybackPositionTicks"], ticks, "a first report at 0 doesn't lose the place");
    s.clock.advance(Duration::from_secs(10));
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report(900_000)), &token).await;

    let decision = s.play_on_the_web(950_000).await;
    assert_eq!(decision["start_ms"], 900_000, "back in the web client, it resumes where the app stopped");
}

#[tokio::test]
async fn a_mark_in_an_app_shows_in_the_web_client_and_back() {
    let s = server().await;
    s.play_on_the_web(120_000).await;
    let (token, user) = s.sign_in().await;
    s.clock.advance(Duration::from_secs(60));

    // Played in the app: watched in the web client, its place reset.
    let marked = s.app(Method::POST, &format!("/UserPlayedItems/{}", s.id()), None, &token).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let marked = json(marked).await;
    assert_eq!((marked["Played"].as_bool(), marked["PlayCount"].as_i64()), (Some(true), Some(1)));
    assert_eq!(marked["PlaybackPositionTicks"], 0, "not offered to resume");
    let work = json(s.web(Method::GET, &format!("/api/v1/works/{}", s.work), None).await).await;
    assert_eq!(work["watched"], true);
    assert!(work["held"].is_null());
    let resume = json(s.app(Method::GET, &format!("/Users/{user}/Items/Resume"), None, &token).await).await;
    assert_eq!(resume["TotalRecordCount"], 0, "off Continue Watching for both");

    // Unwatched in the web client: unplayed in the app, with no place to restore.
    let body = json!({ "watched": false });
    let unmarked = s.web(Method::PUT, &format!("/api/v1/works/{}/watched", s.work), Some(body)).await;
    assert_eq!(unmarked.status(), StatusCode::OK);
    let opened = json(s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await).await;
    assert_eq!(opened["UserData"]["Played"], false);
    assert_eq!(opened["UserData"]["PlaybackPositionTicks"], 0);

    // Even the place held by a web mark is reset by an app's DELETE.
    s.play_on_the_web(120_000).await;
    let body = json!({ "watched": true });
    s.web(Method::PUT, &format!("/api/v1/works/{}/watched", s.work), Some(body)).await;
    let listed = json(s.app(Method::GET, "/Items?IsPlayed=true", None, &token).await).await;
    assert_eq!(listed["TotalRecordCount"], 1);
    let unplayed = s.app(Method::DELETE, &format!("/Users/{user}/PlayedItems/{}", s.id()), None, &token).await;
    assert_eq!(json(unplayed).await["Played"], false);
    let work = json(s.web(Method::GET, &format!("/api/v1/works/{}", s.work), None).await).await;
    assert_eq!(work["watched"], false);

    assert!(work["resume"].is_null());
    s.play_on_the_web(120_000).await;
    // Taken off Continue Watching in the web client: not resumable in the app either.
    let resumable = json(s.app(Method::GET, "/Items?Recursive=true&Filters=IsResumable", None, &token).await).await;
    assert_eq!(resumable["TotalRecordCount"], 1);
    let hide = json!({ "hidden": true });
    s.web(Method::PUT, &format!("/api/v1/works/{}/hidden", s.work), Some(hide)).await;
    let resumable = json(s.app(Method::GET, "/Items?Recursive=true&Filters=IsResumable", None, &token).await).await;
    assert_eq!(resumable["TotalRecordCount"], 0);

    // Another user's form, or a work that isn't there, isn't found.
    let other = format!("/Users/{}/PlayedItems/{}", "f".repeat(32), s.id());
    assert_eq!(s.app(Method::POST, &other, None, &token).await.status(), StatusCode::NOT_FOUND);
    let other = format!("/UserPlayedItems/{}?userId={}", s.id(), "f".repeat(32));
    assert_eq!(s.app(Method::POST, &other, None, &token).await.status(), StatusCode::NOT_FOUND);
    let missing = format!("/UserPlayedItems/{}", "f".repeat(32));
    assert_eq!(s.app(Method::POST, &missing, None, &token).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reports_without_a_live_play_still_keep_the_place() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    // An app that never asked `PlaybackInfo`, or whose session ended while
    // it was paused.
    let report = json!({ "ItemId": s.id(), "PlaySessionId": "f".repeat(32), "PositionTicks": 200_000 * TICKS_PER_MS });
    let stopped = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    let decision = s.play_on_the_web(250_000).await;
    assert_eq!(decision["start_ms"], 200_000);

    let nothing = json!({ "PositionTicks": 1 });
    let answered = s.app(Method::POST, "/Sessions/Playing/Progress", Some(nothing), &token).await;
    assert_eq!(answered.status(), StatusCode::NO_CONTENT);
    let unsigned = s.send(Method::POST, "/Sessions/Playing/Progress", Some(json!({})), &[]).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_profile_that_cant_play_the_file_needs_the_transcoder() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let profile = json!({
        "DirectPlayProfiles": [{ "Container": "mkv", "Type": "Video", "VideoCodec": "hevc", "AudioCodec": "ac3" }],
        "TranscodingProfiles": [{
            "Container": "ts", "Type": "Video", "Protocol": "hls", "VideoCodec": "h264", "AudioCodec": "aac",
        }],
    });
    let body = json!({ "DeviceProfile": profile });
    let info = s.app(Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(body), &token).await;
    // This server has no transcoder.
    assert_eq!(info.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_stop_sent_again_after_its_session_ended_isnt_another_viewing() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let info =
        json(s.app(Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({})), &token).await).await;
    let play_id = info["PlaySessionId"].as_str().unwrap().to_owned();
    let end = json!({ "ItemId": s.id(), "PlaySessionId": play_id, "PositionTicks": DURATION_MS * TICKS_PER_MS });
    s.app(Method::POST, "/Sessions/Playing", Some(json!({ "ItemId": s.id(), "PlaySessionId": play_id })), &token).await;
    s.clock.advance(Duration::from_secs(10));
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(end.clone()), &token).await;
    s.clock.advance(Duration::from_secs(120));
    let again = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(end), &token).await;
    assert_eq!(again.status(), StatusCode::NO_CONTENT);
    let opened = json(s.app(Method::GET, &format!("/Items/{}", s.id()), None, &token).await).await;
    assert_eq!(opened["UserData"]["Played"], true);
    assert_eq!(opened["UserData"]["PlayCount"], 1, "watched once");
}

#[tokio::test]
async fn a_stream_opened_again_after_its_session_ended_plays_on_under_its_id() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let info =
        json(s.app(Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({})), &token).await).await;
    let play_id = info["PlaySessionId"].as_str().unwrap().to_owned();
    let source_id = info["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
    let report = |ms: i64| json!({ "ItemId": s.id(), "PlaySessionId": play_id, "PositionTicks": ms * TICKS_PER_MS });
    s.app(Method::POST, "/Sessions/Playing/Progress", Some(report(200_000)), &token).await;
    s.clock.advance(Duration::from_secs(10));
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report(200_000)), &token).await;

    let url = format!("/Videos/{}/stream?Static=true&MediaSourceId={source_id}&PlaySessionId={play_id}", s.id());
    assert_eq!(bytes(s.send(Method::GET, &url, None, &[]).await).await, s.bytes, "the session ended: another starts");
    s.clock.advance(Duration::from_secs(10));
    s.app(Method::POST, "/Sessions/Playing/Progress", Some(report(500_000)), &token).await;
    s.clock.advance(Duration::from_secs(10));
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report(520_000)), &token).await;
    let decision = s.play_on_the_web(600_000).await;
    assert_eq!(decision["start_ms"], 520_000);
}

#[tokio::test]
async fn a_movie_on_two_files_offers_no_one_file_to_play() {
    let s = server_of(&["Heat (1995)/Heat (1995) - cd1.mp4", "Heat (1995)/Heat (1995) - cd2.mp4"]).await;
    let (token, user) = s.sign_in().await;
    let opened = json(s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await).await;
    assert_eq!(opened["RunTimeTicks"], 2 * DURATION_MS * TICKS_PER_MS, "both parts");
    let source = &opened["MediaSources"][0];
    assert_eq!(
        (source["SupportsDirectPlay"].as_bool(), source["SupportsDirectStream"].as_bool()),
        (Some(false), Some(false))
    );
    // An app that asks for the file anyway finds none.
    let url = format!("/Videos/{}/stream?Static=true&api_key={token}", s.id());
    assert_eq!(s.send(Method::GET, &url, None, &[]).await.status(), StatusCode::NOT_FOUND);
}

/// A movie in two versions, the shorter one a cut of half its length: the
/// media source's id of the one the app lists second, its length half the
/// other's, and its copy.
async fn two_versions(s: &Server, token: &str) -> (String, Uuid) {
    let opened = json(s.app(Method::GET, &format!("/Items/{}", s.id()), None, token).await).await;
    let sources = opened["MediaSources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "one movie, two versions");
    let copy = Uuid::parse_str(sources[1]["ETag"].as_str().unwrap()).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = ?1 WHERE id = ?2")
        .bind(DURATION_MS / 2)
        .bind(copy)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (sources[1]["Id"].as_str().unwrap().to_owned(), copy)
}

const VERSIONS: &[&str] = &["Heat (1995)/Heat (1995) - 1080p.mp4", "Heat (1995)/Heat (1995) - 2160p.mp4"];

/// Moonfin on Roku sends the picked version's media source's id as the
/// item's (jellyfin.md#ids).
#[tokio::test]
async fn a_media_sources_id_as_the_items_answers_as_that_version() {
    let s = server_of(VERSIONS).await;
    let (token, user) = s.sign_in().await;
    let (version, copy) = two_versions(&s, &token).await;
    let dashed = Uuid::parse_str(&version).unwrap().hyphenated().to_string().to_uppercase();

    for uri in [
        format!("/Items/{version}"),
        format!("/Users/{user}/Items/{version}"),
        format!("/Items/{dashed}"),
        format!("/Items?Ids={version}&Fields=MediaSources"),
    ] {
        let mut opened = json(s.app(Method::GET, &uri, None, &token).await).await;
        if let Some(listed) = opened.get("Items") {
            opened = listed[0].clone();
        }
        assert_eq!(opened["Id"], s.id(), "{uri}");
        let sources: Vec<&str> =
            opened["MediaSources"].as_array().unwrap().iter().map(|m| m["Id"].as_str().unwrap()).collect();
        assert_eq!((sources.len(), sources[0]), (2, version.as_str()), "{uri}: it first");
        assert_eq!(opened["RunTimeTicks"], DURATION_MS / 2 * TICKS_PER_MS, "{uri}: its length");
        assert_eq!(opened["Path"], opened["MediaSources"][0]["Path"], "{uri}: its file");
    }

    // Played: that version, though `MediaSourceId` names none of its own.
    for body in [json!({}), json!({ "MediaSourceId": s.id() })] {
        let info = s.app(Method::POST, &format!("/Items/{version}/PlaybackInfo"), Some(body), &token).await;
        assert_eq!(info.status(), StatusCode::OK);
        assert_eq!(json(info).await["MediaSources"][0]["Id"], version);
    }
    // Its file, with a token or, as players open it, with the id alone.
    for uri in [
        format!("/Videos/{version}/stream?Static=true&api_key={token}"),
        format!("/Videos/{version}/stream?Static=true&MediaSourceId={version}"),
        format!("/Videos/{version}/stream?Static=true"),
        format!("/Items/{version}/Download"),
    ] {
        let file = s.send(Method::GET, &uri, None, &[]).await;
        assert_eq!(file.status(), StatusCode::OK, "{uri}");
        assert_eq!(bytes(file).await, s.bytes, "{uri}");
    }

    // Its own markers, not the other version's.
    let file: Uuid = sqlx::query_scalar("SELECT file_id FROM copy_parts WHERE copy_id = ?1")
        .bind(copy)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    crate::swiftfin::mark(&s.db, file, "intro", 1000, 2000).await;
    let segments = json(s.app(Method::GET, &format!("/MediaSegments/{version}"), None, &token).await).await;
    assert_eq!(segments["TotalRecordCount"], 1);
    assert_eq!(segments["Items"][0]["ItemId"], s.id());

    // Marked and put in My List by it.
    let marked = s.app(Method::POST, &format!("/UserPlayedItems/{version}"), None, &token).await;
    assert_eq!(json(marked).await["Played"], true);
    let liked = s.app(Method::POST, &format!("/UserFavoriteItems/{version}"), None, &token).await;
    assert_eq!(json(liked).await["IsFavorite"], true);
}

/// Past 90 % of the version a report names is watched, though it's under
/// half of the other: with its play's id, without, and with no session
/// alive.
#[tokio::test]
async fn a_report_by_a_versions_id_counts_against_its_length() {
    let near_its_end = DURATION_MS / 2 * 19 / 20 * TICKS_PER_MS;
    for case in ["its play", "the other version playing", "no play"] {
        let s = server_of(VERSIONS).await;
        let (token, _) = s.sign_in().await;
        let (version, _) = two_versions(&s, &token).await;
        let mut report = json!({ "ItemId": version, "PositionTicks": near_its_end });
        if case == "its play" {
            let info = s.app(Method::POST, &format!("/Items/{version}/PlaybackInfo"), Some(json!({})), &token).await;
            report["PlaySessionId"] = json(info).await["PlaySessionId"].clone();
        }
        if case == "the other version playing" {
            let uri = format!("/Items/{}", s.id());
            let opened = json(s.app(Method::GET, &uri, None, &token).await).await;
            let other = json!({ "MediaSourceId": opened["MediaSources"][0]["Id"] });
            assert_ne!(other["MediaSourceId"], version);
            let info = s.app(Method::POST, &format!("{uri}/PlaybackInfo"), Some(other.clone()), &token).await;
            assert_eq!(json(info).await["MediaSources"][0]["Id"], other["MediaSourceId"]);
        }
        s.clock.advance(Duration::from_secs(10));
        let stopped = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
        assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
        let opened = json(s.app(Method::GET, &format!("/Items/{version}"), None, &token).await).await;
        assert_eq!(opened["UserData"]["Played"], true, "{case}");
    }
}

/// A start that names its play tells its version as well.
#[tokio::test]
async fn a_start_naming_its_play_says_the_app_names_versions_rightly() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let (short, long) = short_then_long(&s, &token).await;
    let uri = format!("/Items/{}/PlaybackInfo", s.id());
    let info = json(s.app(Method::POST, &uri, Some(json!({ "MediaSourceId": long })), &token).await).await;
    let play = &info["PlaySessionId"];
    assert!(play.is_string(), "{info}");
    let start = json!({ "ItemId": s.id(), "MediaSourceId": long, "PlaySessionId": play, "PositionTicks": 0 });
    s.app(Method::POST, "/Sessions/Playing", Some(start), &token).await;
    says(&s, &token, "/Stopped", &short).await;
    assert!(watched(&s, &token).await, "the short one's end");
    assert_eq!(sessions(&s).await, 1, "the long one plays on");
}

/// Two versions of the film, played one after the other as the app asks for
/// them, the short one first and never stopped: their sources' ids.
async fn short_then_long(s: &Server, token: &str) -> (String, String) {
    let (short, _) = two_versions(s, token).await;
    let uri = format!("/Items/{}", s.id());
    let opened = json(s.app(Method::GET, &uri, None, token).await).await;
    let long = opened["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
    assert_ne!(long, short);
    for version in [&short, &long] {
        let asked = json!({ "MediaSourceId": version });
        let info = s.app(Method::POST, &format!("{uri}/PlaybackInfo"), Some(asked), token).await;
        assert_eq!(json(info).await["MediaSources"][0]["Id"], version.as_str());
        s.clock.advance(Duration::from_secs(10));
    }
    (short, long)
}

/// Reports `version`, by the title's id, at 95 % of the short one: under
/// half of the long.
async fn says(s: &Server, token: &str, report: &str, version: &str) {
    let near_the_short_ones_end = DURATION_MS / 2 * 19 / 20 * TICKS_PER_MS;
    let body = json!({ "ItemId": s.id(), "MediaSourceId": version, "PositionTicks": near_the_short_ones_end });
    let said = s.app(Method::POST, &format!("/Sessions/Playing{report}"), Some(body), token).await;
    assert_eq!(said.status(), StatusCode::NO_CONTENT);
}

async fn watched(s: &Server, token: &str) -> bool {
    let opened = json(s.app(Method::GET, &format!("/Items/{}", s.id()), None, token).await).await;
    opened["UserData"]["Played"].as_bool().unwrap()
}

async fn sessions(s: &Server) -> i64 {
    json(s.web(Method::GET, "/api/v1/activity/sessions/count", None).await).await["count"].as_i64().unwrap()
}

/// So does one by the title's own id that names the version it's of, sent
/// as the app moves on to another: before that begins, or after, where the
/// app names each rightly.
#[tokio::test]
async fn a_late_report_naming_its_version_counts_against_its_length() {
    for (begins, report) in [(false, "/Progress"), (false, "/Stopped"), (true, "/Progress"), (true, "/Stopped")] {
        let s = server_of(VERSIONS).await;
        let (token, _) = s.sign_in().await;
        let (short, long) = short_then_long(&s, &token).await;
        if begins {
            says(&s, &token, "", &long).await;
            assert!(!watched(&s, &token).await, "under half of the long one");
        }
        says(&s, &token, report, &short).await;
        assert!(watched(&s, &token).await, "the short one's end: {begins} {report}");
        assert_eq!(sessions(&s).await, 1, "the long one plays on: {begins} {report}");
    }
}

/// But an app that names the first version listed, whichever it plays, is
/// taken to report the one it plays, though it left the other unstopped.
#[tokio::test]
async fn reports_naming_another_version_than_theirs_count_against_the_one_playing() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let (short, _) = short_then_long(&s, &token).await;
    for report in ["", "/Progress"] {
        says(&s, &token, report, &short).await;
        assert!(!watched(&s, &token).await, "under half of the long one: {report}");
        assert_eq!(sessions(&s).await, 1);
    }
    says(&s, &token, "/Stopped", &short).await;
    assert!(!watched(&s, &token).await);
    assert_eq!(sessions(&s).await, 0, "the long one ends");
}

/// Nor is its place written against the other's length once its session is
/// over.
#[tokio::test]
async fn a_report_after_its_session_ended_counts_against_its_plays_version() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let (short, _) = short_then_long(&s, &token).await;
    let playing = json(s.web(Method::GET, "/api/v1/activity/sessions", None).await).await;
    let session = playing["items"][0]["id"].as_str().unwrap_or_else(|| panic!("{playing}")).to_owned();
    s.web(Method::POST, &format!("/api/v1/activity/sessions/{session}/stop"), Some(json!({}))).await;
    assert_eq!(sessions(&s).await, 0);
    s.clock.advance(Duration::from_secs(60));
    says(&s, &token, "/Stopped", &short).await;
    assert!(!watched(&s, &token).await, "under half of the long one");
}

/// An app that asks by the title's id is given a version to play, and may
/// name the one it listed in its reports: they're still its play's.
#[tokio::test]
async fn a_stop_naming_the_version_listed_ends_the_one_played() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let (version, _) = two_versions(&s, &token).await;
    let uri = format!("/Items/{}", s.id());
    let opened = json(s.app(Method::GET, &uri, None, &token).await).await;
    let played = json!({ "MediaSourceId": opened["MediaSources"][0]["Id"] });
    assert_ne!(played["MediaSourceId"], version);
    s.app(Method::POST, &format!("{uri}/PlaybackInfo"), Some(played), &token).await;
    let count = async || json(s.web(Method::GET, "/api/v1/activity/sessions/count", None).await).await["count"].clone();
    assert_eq!(count().await, 1);
    s.clock.advance(Duration::from_secs(10));
    let report = json!({ "ItemId": s.id(), "MediaSourceId": version, "PositionTicks": 100_000 * TICKS_PER_MS });
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
    assert_eq!(count().await, 0);
}

/// A media source's id names a title only to the sign-in it was given to,
/// and only what its profile sees now.
#[tokio::test]
async fn a_media_sources_id_opens_nothing_the_profile_cant_see() {
    let s = server_of(VERSIONS).await;
    let (token, user) = s.sign_in().await;
    let (version, _) = two_versions(&s, &token).await;
    let asked = || {
        [
            (Method::GET, format!("/Items/{version}")),
            (Method::POST, format!("/Items/{version}/PlaybackInfo")),
            (Method::GET, format!("/Items/{version}/Images/Primary")),
            (Method::POST, format!("/UserPlayedItems/{version}")),
            (Method::POST, format!("/UserFavoriteItems/{version}")),
            (Method::GET, format!("/Videos/{version}/stream?static=true")),
            (Method::GET, format!("/Items/{version}/Download")),
        ]
    };
    // The same person's other app.
    let (other, _) = s.sign_in().await;
    assert_ne!(other, token);
    for (method, uri) in asked() {
        let answer = s.app(method.clone(), &uri, None, &other).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "another sign-in: {method} {uri}");
    }
    let listed = json(s.app(Method::GET, &format!("/Items?Ids={version}"), None, &other).await).await;
    assert_eq!(listed["Items"], json!([]), "another sign-in");

    // Hidden by an age limit since it was listed.
    s.limit(&user, limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() }).await;
    for (method, uri) in asked() {
        let answer = s.app(method.clone(), &uri, None, &token).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "hidden: {method} {uri}");
        // Nor without a token.
        let answer = s.send(method.clone(), &uri, None, &[]).await;
        assert!(answer.status().is_client_error(), "hidden, no token: {method} {uri}: {}", answer.status());
    }
    let segments = json(s.app(Method::GET, &format!("/MediaSegments/{version}"), None, &token).await).await;
    assert_eq!(segments["Items"], json!([]));
    // A report by it writes nothing.
    let report = json!({ "ItemId": version, "PositionTicks": 100_000 * TICKS_PER_MS });
    s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM progress").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(kept, 0);
}

/// A profile whose limits hide the movie (accounts.md#limits): the app
/// sees its library, empty, and the movie's id answers as one that isn't
/// there, for its item, its playing, its pictures and its watch state.
#[tokio::test]
async fn a_limited_profile_sees_in_an_app_only_what_its_limits_let_through() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    // Sam's a member here, under an age limit of 12: the movie, unrated,
    // is hidden.
    s.limit(&user, limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() }).await;

    let views = json(s.app(Method::GET, &format!("/Users/{user}/Views"), None, &token).await).await;
    assert_eq!(views["TotalRecordCount"], 1, "the library, which it sees");
    let parent = views["Items"][0]["Id"].as_str().unwrap().to_owned();
    for uri in [
        format!("/Items?ParentId={parent}"),
        "/Items?Recursive=true&IncludeItemTypes=Movie".to_owned(),
        format!("/Items?Ids={}", s.id()),
    ] {
        let listed = json(s.app(Method::GET, &uri, None, &token).await).await;
        assert_eq!(
            (listed["TotalRecordCount"].as_u64(), listed["Items"].as_array().unwrap().len()),
            (Some(0), 0),
            "{uri}"
        );
    }
    for (method, uri) in [
        (Method::GET, format!("/Users/{user}/Items/{}", s.id())),
        (Method::POST, format!("/Items/{}/PlaybackInfo?UserId={user}", s.id())),
        (Method::GET, format!("/Items/{}/Images/Primary", s.id())),
        (Method::POST, format!("/UserPlayedItems/{}", s.id())),
        (Method::GET, format!("/Videos/{}/stream?static=true", s.id())),
    ] {
        let answer = s.app(method.clone(), &uri, None, &token).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }

    // Its limits lifted, the movie is there again.
    s.limits.set(Uuid::parse_str(&user).unwrap(), limits::Limits::default()).await.unwrap();
    let opened = s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await;
    assert_eq!(opened.status(), StatusCode::OK);
    // The account's main profile downloads while the account does; off,
    // no copy of any kind.
    assert_eq!(json(opened).await["CanDownload"], true);
    let download = format!("/Items/{}/Download", s.id());
    assert_eq!(s.app(Method::GET, &download, None, &token).await.status(), StatusCode::OK);
    let no_downloads = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&user).unwrap(), no_downloads).await.unwrap();
    assert_eq!(s.app(Method::GET, &download, None, &token).await.status(), StatusCode::NOT_FOUND);
    let opened = s.app(Method::GET, &format!("/Users/{user}/Items/{}", s.id()), None, &token).await;
    assert_eq!(json(opened).await["CanDownload"], false);
}

/// Swiftfin's header: unquoted values, in any order (its SDK builds it
/// from a dictionary).
const SWIFTFIN: &str = "MediaBrowser DeviceId=ipad-7, Device=Alex's iPad, Client=Swiftfin iOS, Version=1.3.0";

#[tokio::test]
async fn an_app_signs_in_with_a_quick_connect_code_approved_in_the_web_client() {
    let s = server().await;
    let enabled = s.send(Method::GET, "/QuickConnect/Enabled", None, &[]).await;
    assert_eq!(bytes(enabled).await, b"true", "a bare boolean, as Swiftfin decodes it");

    let nameless = s.send(Method::POST, "/QuickConnect/Initiate", None, &[]).await;
    assert_eq!(nameless.status(), StatusCode::BAD_REQUEST, "the secret is tied to a device");
    let started = s.send(Method::POST, "/QuickConnect/Initiate", None, &[("authorization", SWIFTFIN)]).await;
    assert_eq!(started.status(), StatusCode::OK);
    let started = json(started).await;
    shapes::check("QuickConnectResult", &started);
    let code = started["Code"].as_str().unwrap().to_owned();
    let secret = started["Secret"].as_str().unwrap().to_owned();
    assert!(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()), "{code}");
    assert!(secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase()));
    assert_eq!(
        (started["AppName"].as_str(), started["DeviceName"].as_str()),
        (Some("Swiftfin iOS"), Some("Alex's iPad"))
    );
    assert_eq!(started["Authenticated"], false);

    // Swiftfin polls with `secret`, Moonfin with `Secret`: both answer, with
    // the secret in each (Swiftfin's SDK signs in with the one it reads).
    for name in ["secret", "Secret"] {
        let polled = s.send(Method::GET, &format!("/QuickConnect/Connect?{name}={secret}"), None, &[]).await;
        assert_eq!(polled.status(), StatusCode::OK, "{name}");
        let polled = json(polled).await;
        shapes::check("QuickConnectResult", &polled);
        assert_eq!((polled["Authenticated"].as_bool(), polled["Secret"].as_str()), (Some(false), Some(&*secret)));
    }
    let unknown = s.send(Method::GET, &format!("/QuickConnect/Connect?Secret={}", "AB".repeat(32)), None, &[]).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND, "as Jellyfin answers an unknown secret");
    let early = json!({ "Secret": secret });
    let early =
        s.send(Method::POST, "/Users/AuthenticateWithQuickConnect", Some(early), &[("authorization", SWIFTFIN)]).await;
    assert_eq!(early.status(), StatusCode::NOT_FOUND, "not approved yet");

    // Approving through Jellyfin's API is refused, whatever the token.
    let (token, user) = s.sign_in().await;
    let authorize = format!("/QuickConnect/Authorize?code={code}&userId={user}");
    assert_eq!(s.app(Method::POST, &authorize, None, &token).await.status(), StatusCode::FORBIDDEN);

    // The web client looks the code up, then approves it as Sam.
    let me = json(s.web(Method::GET, "/api/v1/me", None).await).await;
    let profile = me["profile"]["id"].as_str().unwrap().to_owned();
    let looked = s.web(Method::POST, "/api/v1/quick-connect/lookup", Some(json!({ "code": code }))).await;
    assert_eq!(looked.status(), StatusCode::OK);
    let looked = json(looked).await;
    assert_eq!((looked["app"].as_str(), looked["device"].as_str()), (Some("Swiftfin iOS"), Some("Alex's iPad")));
    assert_eq!(looked["version"], "1.3.0");
    let approval = json!({ "request": looked["id"], "code": code, "profile": profile });
    let approved = s.web(Method::POST, "/api/v1/quick-connect/approve", Some(approval)).await;
    assert_eq!(approved.status(), StatusCode::OK);
    assert_eq!(json(approved).await["profile"]["name"], "sam");
    let polled = json(s.send(Method::GET, &format!("/QuickConnect/Connect?secret={secret}"), None, &[]).await).await;
    assert_eq!(polled["Authenticated"], true);

    // Another device's sign-in with the secret is refused; the one that
    // asked gets its token, once.
    let body = json!({ "Secret": secret });
    let elsewhere = s
        .send(Method::POST, "/Users/AuthenticateWithQuickConnect", Some(body.clone()), &[("authorization", APP)])
        .await;
    assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
    let answer = s
        .send(Method::POST, "/users/authenticatewithquickconnect", Some(body.clone()), &[("authorization", SWIFTFIN)])
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    let answer = json(answer).await;
    shapes::check("AuthenticationResult", &answer);
    shapes::check("UserDto", &answer["User"]);
    assert_eq!(answer["User"]["Name"], "sam");
    assert_eq!(answer["SessionInfo"]["Client"], "Swiftfin iOS");
    let token = answer["AccessToken"].as_str().unwrap().to_owned();
    let mine = json(s.send(Method::GET, "/Users/Me", None, &[("x-emby-token", &token)]).await).await;
    assert_eq!(mine["Id"], answer["User"]["Id"]);
    let again =
        s.send(Method::POST, "/Users/AuthenticateWithQuickConnect", Some(body), &[("authorization", SWIFTFIN)]).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND, "used once");

    // A wrong code says so, in words the web client shows.
    let wrong = if code == "000000" { "000001" } else { "000000" };
    let refused = s.web(Method::POST, "/api/v1/quick-connect/lookup", Some(json!({ "code": wrong }))).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert_eq!(json(refused).await["details"]["reason"], "code_not_waiting");
}

#[tokio::test]
async fn answering_apps_looking_for_servers_turns_off_in_settings() {
    let s = server().await;
    let settings = json(s.web(Method::GET, "/api/v1/other-apps/settings", None).await).await;
    assert_eq!(settings["discovery"], true, "on by default");
    assert_eq!(settings["discovery_state"], Value::Null, "nothing listens here");
    let off = s.web(Method::PATCH, "/api/v1/other-apps/settings", Some(json!({ "discovery": false }))).await;
    assert_eq!(off.status(), StatusCode::OK);
    let off = json(off).await;
    assert_eq!((off["discovery"].clone(), off["quick_connect"].clone()), (json!(false), json!(true)));
    let settings = json(s.web(Method::GET, "/api/v1/other-apps/settings", None).await).await;
    assert_eq!(settings["discovery"], false);
    let on = json(s.web(Method::PATCH, "/api/v1/other-apps/settings", Some(json!({ "discovery": true }))).await).await;
    assert_eq!(on["discovery"], true);
}

#[tokio::test]
async fn quick_connect_turned_off_in_settings_answers_as_jellyfin_does() {
    let s = server().await;
    let settings = s.web(Method::GET, "/api/v1/other-apps/settings", None).await;
    assert_eq!(settings.status(), StatusCode::OK);
    assert_eq!(json(settings).await["quick_connect"], true, "on by default");
    let started = json(s.send(Method::POST, "/QuickConnect/Initiate", None, &[("authorization", APP)]).await).await;
    let secret = started["Secret"].as_str().unwrap().to_owned();

    let off = s.web(Method::PATCH, "/api/v1/other-apps/settings", Some(json!({ "quick_connect": false }))).await;
    assert_eq!(off.status(), StatusCode::OK);
    assert_eq!(json(off).await["quick_connect"], false);
    assert_eq!(bytes(s.send(Method::GET, "/QuickConnect/Enabled", None, &[]).await).await, b"false");
    // 401, which Moonfin reads as "Quick Connect is disabled".
    let initiate = s.send(Method::POST, "/QuickConnect/Initiate", None, &[("authorization", APP)]).await;
    assert_eq!(initiate.status(), StatusCode::UNAUTHORIZED);
    let polled = s.send(Method::GET, &format!("/QuickConnect/Connect?Secret={secret}"), None, &[]).await;
    assert_eq!(polled.status(), StatusCode::UNAUTHORIZED);
    let looked = s.web(Method::POST, "/api/v1/quick-connect/lookup", Some(json!({ "code": started["Code"] }))).await;
    assert_eq!(looked.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(looked).await["details"]["reason"], "quick_connect_off");
}

/// Home Assistant's `Authorization` header, as its Jellyfin integration
/// (through `jellyfin-apiclient-python`) sends it: the app's name, the
/// computer's name, the config entry's device id and Home Assistant's
/// version.
const HOME_ASSISTANT: &str =
    r#"MediaBrowser Client="Home Assistant", Device="homeassistant", DeviceId="5f0c2c1e9a7d4b6f", Version="2026.11.3""#;

impl Server {
    /// Home Assistant's sign-in, exactly as it sends it: a JSON body of
    /// `username` (lower case) and `Pw`, with its own headers.
    async fn home_assistant_signs_in(&self, password: &str) -> Response {
        let body = json!({ "username": "sam", "Pw": password }).to_string();
        let request = Request::builder()
            .method(Method::POST)
            .uri("/Users/AuthenticateByName")
            .header("content-type", "application/json")
            .header("accept-charset", "UTF-8,*")
            .header("accept-encoding", "gzip")
            .header("user-agent", "HomeAssistant/2026.11.3 aiohttp/3.12")
            .header("authorization", HOME_ASSISTANT)
            .body(Body::from(body))
            .unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }
}

#[tokio::test]
async fn home_assistant_signs_in_with_an_app_password_made_in_the_web_client() {
    let s = server().await;
    let made = s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({ "name": "Home Assistant" }))).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let made = json(made).await;
    let password = made["password"].as_str().unwrap().to_owned();
    assert_eq!(made["app_password"]["name"], "Home Assistant");
    assert_eq!(made["app_password"]["last_used"], Value::Null);
    let id = made["app_password"]["id"].as_str().unwrap().to_owned();

    let answer = s.home_assistant_signs_in(&password).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let answer = json(answer).await;
    shapes::check("AuthenticationResult", &answer);
    assert_eq!(answer["User"]["Name"], "sam");
    assert_eq!(answer["SessionInfo"]["Client"], "Home Assistant");
    let token = answer["AccessToken"].as_str().unwrap().to_owned();
    // What Home Assistant calls next: the sessions, by its header with the token.
    let authorization = format!(r#"{HOME_ASSISTANT}, Token="{token}""#);
    let sessions = s.send(Method::GET, "/Sessions", None, &[("authorization", &authorization)]).await;
    assert_eq!(sessions.status(), StatusCode::OK);
    let streamed =
        s.send(Method::GET, &format!("/Videos/{}/stream?static=true&api_key={token}", s.id()), None, &[]).await;
    assert_eq!(streamed.status(), StatusCode::OK, "its media browser hands players addresses with the token");
    // Nothing of the server's own: a Jellyfin token opens nothing there.
    let own = s.send(Method::GET, "/api/v1/account/apps", None, &[("authorization", &authorization)]).await;
    assert_eq!(own.status(), StatusCode::UNAUTHORIZED);
    let own = s.send(Method::GET, &format!("/api/v1/account/apps?api_key={token}"), None, &[]).await;
    assert_eq!(own.status(), StatusCode::UNAUTHORIZED);

    // Apps and devices lists it, and how it signed in.
    let apps = json(s.web(Method::GET, "/api/v1/account/apps", None).await).await;
    let jellyfin = apps["jellyfin"].as_array().unwrap();
    assert_eq!(jellyfin.len(), 1, "{apps}");
    assert_eq!(jellyfin[0]["app"], "Home Assistant");
    assert_eq!(jellyfin[0]["device"], "homeassistant");
    assert_eq!(jellyfin[0]["version"], "2026.11.3");
    assert_eq!(jellyfin[0]["profile"]["name"], "sam");
    assert_eq!(
        jellyfin[0]["signed_in_by"],
        json!({ "by": "app_password", "app_password": { "id": id, "name": "Home Assistant" } })
    );
    assert_eq!(apps["app_passwords"][0]["apps"], 1);
    assert!(apps["app_passwords"][0]["last_used"].is_string());
    assert!(!apps.to_string().contains(&password), "never shown again");

    // Home Assistant signs in again at its next start: still one.
    let again = s.home_assistant_signs_in(&password).await;
    assert_eq!(again.status(), StatusCode::OK);
    let apps = json(s.web(Method::GET, "/api/v1/account/apps", None).await).await;
    assert_eq!(apps["jellyfin"].as_array().unwrap().len(), 1);
    let token = json(again).await["AccessToken"].as_str().unwrap().to_owned();

    // Ending the app password signs Home Assistant out, and it can't sign in again.
    let ended = s.web(Method::DELETE, &format!("/api/v1/account/app-passwords/{id}"), None).await;
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.app(Method::GET, "/Users/Me", None, &token).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.home_assistant_signs_in(&password).await.status(), StatusCode::UNAUTHORIZED);
    let apps = json(s.web(Method::GET, "/api/v1/account/apps", None).await).await;
    assert_eq!(apps, json!({ "jellyfin": [], "app_passwords": [] }));
}

#[tokio::test]
async fn apps_and_devices_lists_jellyfin_apps_and_ends_one_or_all() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let made =
        json(s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({ "name": "Home Assistant" }))).await)
            .await;
    let password = made["password"].as_str().unwrap().to_owned();
    let ha = json(s.home_assistant_signs_in(&password).await).await["AccessToken"].as_str().unwrap().to_owned();

    let apps = json(s.web(Method::GET, "/api/v1/account/apps", None).await).await;
    let infuse = apps["jellyfin"].as_array().unwrap().iter().find(|a| a["app"] == "Infuse").unwrap().clone();
    assert_eq!(infuse["signed_in_by"], json!({ "by": "password" }));
    assert_eq!(infuse["device"], "Apple TV");
    let ended =
        s.web(Method::DELETE, &format!("/api/v1/account/jellyfin-apps/{}", infuse["id"].as_str().unwrap()), None).await;
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.app(Method::GET, "/Users/Me", None, &token).await.status(), StatusCode::UNAUTHORIZED);
    let again =
        s.web(Method::DELETE, &format!("/api/v1/account/jellyfin-apps/{}", infuse["id"].as_str().unwrap()), None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);

    let named = s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({ "name": " " }))).await;
    assert_eq!(named.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Signing out everywhere ends the app password and what it signed in.
    let out = s.web(Method::POST, "/api/v1/account/sign-out-everywhere", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    let authorization = format!(r#"{HOME_ASSISTANT}, Token="{ha}""#);
    assert_eq!(
        s.send(Method::GET, "/Users/Me", None, &[("authorization", &authorization)]).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(s.home_assistant_signs_in(&password).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        json(s.web(Method::GET, "/api/v1/account/apps", None).await).await,
        json!({ "jellyfin": [], "app_passwords": [] })
    );
}

/// A user's `Name` is the name it signs in with, as Jellyfin's is: tools
/// that import users (LatestArr) take it as the username. The main
/// profile's is its account's, whatever the profile is called; another
/// profile's is its own.
#[tokio::test]
async fn a_users_name_is_the_name_it_signs_in_with() {
    let s = server().await;
    let me = json(s.web(Method::GET, "/api/v1/me", None).await).await;
    let main = Uuid::parse_str(me["profile"]["id"].as_str().unwrap()).unwrap();
    let account = Uuid::parse_str(me["account"]["id"].as_str().unwrap()).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET name = 'Sam Smith' WHERE id = ?1").bind(main).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let answer =
        json(s.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", APP)]).await).await;
    assert_eq!(
        (answer["User"]["Name"].as_str(), answer["SessionInfo"]["UserName"].as_str()),
        (Some("sam"), Some("sam"))
    );
    let token = answer["AccessToken"].as_str().unwrap().to_owned();
    let user = answer["User"]["Id"].as_str().unwrap().to_owned();
    for path in ["/Users/Me".to_owned(), format!("/Users/{user}")] {
        assert_eq!(json(s.app(Method::GET, &path, None, &token).await).await["Name"], "sam", "{path}");
    }
    assert_eq!(json(s.app(Method::GET, "/Users", None, &token).await).await[0]["Name"], "sam");
    let sessions = json(s.app(Method::GET, "/Sessions", None, &token).await).await;
    assert_eq!(sessions[0]["UserName"], "sam");

    // Another profile of the account, added to an app by Quick Connect.
    let kids = s.accounts.add_moved_profile(Uuid::from_u128(7), account, "Kids").await.unwrap().id;
    let started =
        json(s.send(Method::POST, "/QuickConnect/Initiate", None, &[("authorization", SWIFTFIN)]).await).await;
    let (code, secret) = (started["Code"].as_str().unwrap(), started["Secret"].as_str().unwrap());
    let looked = json(s.web(Method::POST, "/api/v1/quick-connect/lookup", Some(json!({ "code": code }))).await).await;
    let approval = json!({ "request": looked["id"], "code": code, "profile": kids });
    let approved = s.web(Method::POST, "/api/v1/quick-connect/approve", Some(approval)).await;
    assert_eq!(approved.status(), StatusCode::OK);
    let body = json!({ "Secret": secret });
    let answer =
        s.send(Method::POST, "/Users/AuthenticateWithQuickConnect", Some(body), &[("authorization", SWIFTFIN)]);
    let answer = json(answer.await).await;
    assert_eq!(
        (answer["User"]["Name"].as_str(), answer["SessionInfo"]["UserName"].as_str()),
        (Some("Kids"), Some("Kids"))
    );
    let token = answer["AccessToken"].as_str().unwrap().to_owned();
    let authorization = format!(r#"{SWIFTFIN}, Token="{token}""#);
    let mine = json(s.send(Method::GET, "/Users/Me", None, &[("authorization", &authorization)]).await).await;
    assert_eq!(mine["Name"], "Kids");
}

async fn sign_apps_in_as_robin(s: &Server) -> Uuid {
    // Robin, another profile of the account, signed in on the app.
    let account: Uuid =
        sqlx::query_scalar("SELECT account_id FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();
    let robin = Uuid::from_u128(0x5);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Robin', 3, 0, 0)")
        .bind(robin)
        .bind(account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE jellyfin_tokens SET profile_id = ?1").bind(robin).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    robin
}

#[tokio::test]
async fn an_apps_device_is_among_the_accounts_and_a_profile_downloads_there_as_its_devices_say() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    assert_eq!(s.app(Method::GET, "/System/Info", None, &token).await.status(), StatusCode::OK);
    // The app's device, named for the app and the device, marked an app's.
    let devices = json(s.web(Method::GET, "/api/v1/devices", None).await).await;
    let listed = devices["devices"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{devices}");
    assert_eq!(
        (&listed[0]["kind"], &listed[0]["app"], &listed[0]["name"]),
        (&json!("app"), &json!("Infuse"), &json!("Infuse · Apple TV"))
    );
    let tv: Uuid = listed[0]["id"].as_str().unwrap().parse().unwrap();

    let robin = sign_apps_in_as_robin(&s).await;
    let download = format!("/Items/{}/Download", s.id());
    let downloads = |limits: limits::Limits| {
        let s = &s;
        let (download, token) = (&download, &token);
        async move {
            s.limits.set(robin, limits).await.unwrap();
            s.app(Method::GET, download, None, token).await.status()
        }
    };
    let chosen = |devices: Vec<Uuid>| limits::Limits { download_devices: Some(devices), ..limits::Limits::default() };
    assert_eq!(downloads(limits::Limits::default()).await, StatusCode::OK, "on any device");
    assert_eq!(downloads(chosen(vec![tv])).await, StatusCode::OK, "the app's device chosen");
    assert_eq!(downloads(chosen(vec![Uuid::from_u128(9)])).await, StatusCode::NOT_FOUND, "another chosen");
    let off = limits::Limits { downloads: false, ..chosen(vec![tv]) };
    assert_eq!(downloads(off).await, StatusCode::NOT_FOUND, "off: no copy of any kind");

    // A manager renames and removes it as any device; removed, it's none of
    // Robin's chosen, and the app is signed out there.
    s.limits.set(robin, chosen(vec![tv])).await.unwrap();
    let uri = format!("/api/v1/devices/{tv}");
    let renamed = s.web(Method::PATCH, &uri, Some(json!({ "name": "Living room" }))).await;
    assert_eq!(renamed.status(), StatusCode::OK);
    assert_eq!(json(renamed).await["name"], "Living room");
    assert_eq!(s.web(Method::DELETE, &uri, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.limits.of(robin).await.unwrap().download_devices, Some(Vec::new()));
    assert_eq!(s.app(Method::GET, "/System/Info", None, &token).await.status(), StatusCode::UNAUTHORIZED);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(left, 0, "signed out on that device");

    // Signed in there again at once, it's recorded again, as new.
    let (token, _) = s.sign_in().await;
    assert_eq!(s.app(Method::GET, "/System/Info", None, &token).await.status(), StatusCode::OK);
    let devices = json(s.web(Method::GET, "/api/v1/devices", None).await).await;
    let listed = devices["devices"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{devices}");
    assert_eq!((&listed[0]["id"], &listed[0]["name"]), (&json!(tv), &json!("Infuse · Apple TV")));
}

/// Device ids are compared exactly, as Jellyfin compares them signing in
/// and removing: two that differ only in case are two devices, each with
/// its own name, downloads and sign-in.
#[tokio::test]
async fn two_apps_whose_device_ids_differ_only_in_case_are_two_devices() {
    let s = server().await;
    let sign_in = async |device_id: &str| {
        let app = format!(r#"MediaBrowser Client="Infuse", Device="{device_id}", DeviceId="{device_id}", Version="8""#);
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let answer = s.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", &app)]).await;
        json(answer).await["AccessToken"].as_str().unwrap().to_owned()
    };
    let (upper, lower) = (sign_in("ATV-A").await, sign_in("atv-a").await);
    // One writing its own id in another case, signed in, is still itself.
    let shouting = format!(r#"MediaBrowser Client="Infuse", DeviceId="ATV-A", Token="{lower}""#);
    let asked = s.send(Method::GET, "/System/Info", None, &[("authorization", &shouting)]).await;
    assert_eq!(asked.status(), StatusCode::OK);
    assert_eq!(s.app(Method::GET, "/System/Info", None, &upper).await.status(), StatusCode::OK);
    let named = async || {
        let devices = json(s.web(Method::GET, "/api/v1/devices", None).await).await;
        let devices = devices["devices"].as_array().unwrap().iter();
        let mut named: Vec<(String, Uuid)> = devices
            .map(|d| (d["name"].as_str().unwrap().to_owned(), d["id"].as_str().unwrap().parse().unwrap()))
            .collect();
        named.sort();
        named
    };
    let listed = named().await;
    let [(first, removed), (second, stays)] = listed.as_slice() else { panic!("{listed:?}") };
    assert_eq!((first.as_str(), second.as_str()), ("Infuse · ATV-A", "Infuse · atv-a"));

    // The other's name and its place among a profile's chosen devices stay.
    let rename = Some(json!({ "name": "Bedroom" }));
    assert_eq!(s.web(Method::PATCH, &format!("/api/v1/devices/{stays}"), rename).await.status(), StatusCode::OK);
    let profile: Uuid = sqlx::query_scalar("SELECT id FROM profiles").fetch_one(s.db.read()).await.unwrap();
    let chosen = limits::Limits { download_devices: Some(vec![*removed, *stays]), ..limits::Limits::default() };
    s.limits.set(profile, chosen).await.unwrap();
    let gone = s.web(Method::DELETE, &format!("/api/v1/devices/{removed}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.app(Method::GET, "/System/Info", None, &upper).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.app(Method::GET, "/System/Info", None, &lower).await.status(), StatusCode::OK, "still signed in");
    assert_eq!(named().await, [("Bedroom".to_owned(), *stays)]);
    assert_eq!(s.limits.of(profile).await.unwrap().download_devices, Some(vec![*stays]));
}

#[tokio::test]
async fn an_account_with_two_step_sign_in_is_sent_to_quick_connect() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO two_step (account_id, created) SELECT id, 0 FROM accounts")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let wrong = json!({ "Username": "sam", "Pw": "not it" });
    let refused = s.send(Method::POST, "/Users/AuthenticateByName", Some(wrong), &[("authorization", APP)]).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(bytes(refused).await.is_empty(), "a wrong password says nothing more");
    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let refused = s.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", APP)]).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "the password alone signs no app in");
    let said = String::from_utf8(bytes(refused).await).unwrap();
    assert!(said.contains("Quick Connect"), "{said}");
    let tokens: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(tokens, 0);
}

#[tokio::test]
async fn only_dated_marks_count_again_across_both_routes() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let path = format!("/UserPlayedItems/{}?userId={user}", s.id());
    let old = format!("/Users/{user}/PlayedItems/{}", s.id());
    let read = format!("/UserItems/{}/UserData", s.id());
    for (index, (date, expected)) in [
        ("2024-05-01T14:00:00%2B02:00", "2024-05-01T12:00:00.0000000Z"),
        ("2024-05-02T08:30:00.1234567", "2024-05-02T08:30:00.1234567Z"),
        ("2024-05-03T09:45Z", "2024-05-03T09:45:00.0000000Z"),
        ("2024-05-03%2010:00:00", "2024-05-03T10:00:00.0000000Z"),
        ("20240504093015", "2024-05-04T09:30:15.0000000Z"),
        ("2024-05-05", "2024-05-05T00:00:00.0000000Z"),
    ]
    .into_iter()
    .enumerate()
    {
        let uri = format!("{path}&DatePlayed={date}");
        let data = json(s.app(Method::POST, &uri, None, &token).await).await;
        assert_eq!(data["LastPlayedDate"], expected, "{date}");
        assert_eq!(data["PlayCount"], index + 1);
        assert_eq!(json(s.app(Method::POST, &old, None, &token).await).await, data);
        assert_eq!(json(s.app(Method::GET, &read, None, &token).await).await, data);
    }
    let future = format!("{old}?datePlayed=2999-01-01T00:00:00Z");
    let data = json(s.app(Method::POST, &future, None, &token).await).await;
    assert_eq!(data["LastPlayedDate"], "2999-01-01T00:00:00.0000000Z");
    let data = json(s.app(Method::POST, &future, None, &token).await).await;
    assert_eq!(data["PlayCount"], 8, "the same date counts again");
    for bad in ["yesterday", "2024-02-30", "20241301000000", "2024050409301", "2024-05-03T24:31Z"] {
        let uri = format!("{path}&datePlayed={bad}");
        assert_eq!(s.app(Method::POST, &uri, None, &token).await.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(json(s.app(Method::GET, &read, None, &token).await).await, data);
}

#[tokio::test]
async fn item_data_writes_only_the_fields_supplied() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let path = format!("/UserItems/{}/UserData?userId={user}", s.id());
    let old = format!("/Users/{user}/Items/{}/UserData", s.id());
    let mark = format!("/UserPlayedItems/{}", s.id());
    let future = format!("{mark}?datePlayed=2999-01-01T00:00:00Z");
    let offset = format!("{mark}?datePlayed=2024-01-01T01:00:00%2B01:00");
    let date = "1969-12-31T23:59:59.9999999Z";
    let later = "2999-01-01T00:00:00.0000000Z";
    let utc = "2024-01-01T00:00:00.0000000Z";
    // Run in order. Expected values from Jellyfin 12.4's SaveUserData,
    // MarkPlayed and MarkUnplayed with one shared UserItemData.
    let fields = json!({"played":true,"PlayCount":"12","playbackpositionticks":"1234567","Likes":false,"Rating":6.5});
    let nulls = json!({"Played":null,"PlayCount":null,"PlaybackPositionTicks":null,"LastPlayedDate":null});
    let negative = json!({"Played":true,"PlaybackPositionTicks":90000000,"PlayCount":-4});
    let maximum = json!({"PlaybackPositionTicks":-1,"PlayCount":i32::MAX,"Rating":0});
    for (method, uri, body, expected) in [
        (Method::POST, &old, Some(json!({"LastPlayedDate":date})), json!([false, 0, 0, date, false, null, null])),
        (Method::POST, &path, Some(fields), json!([true, 12, 1234567, date, false, 6.5, true])),
        (Method::POST, &old, Some(nulls), json!([true, 12, 1234567, date, false, 6.5, true])),
        (Method::POST, &old, Some(json!({"Played":false})), json!([false, 12, 1234567, date, false, 6.5, true])),
        (Method::POST, &mark, None, json!([true, 12, 0, date, false, 6.5, true])),
        (Method::DELETE, &mark, None, json!([false, 0, 0, null, false, 6.5, true])),
        (Method::POST, &path, Some(negative), json!([true, -4, 90000000, null, false, 6.5, true])),
        (Method::POST, &future, None, json!([true, 1, 0, later, false, 6.5, true])),
        (Method::POST, &future, None, json!([true, 2, 0, later, false, 6.5, true])),
        (Method::POST, &old, Some(maximum), json!([true, i32::MAX, -1, later, false, 0.0, false])),
        (Method::POST, &offset, None, json!([true, 1, 0, utc, false, 0.0, false])),
        (Method::DELETE, &mark, None, json!([false, 0, 0, null, false, 0.0, false])),
    ] {
        let data = json(s.app(method, uri, body, &token).await).await;
        let got = json!([
            data["Played"],
            data["PlayCount"],
            data["PlaybackPositionTicks"],
            data["LastPlayedDate"],
            data["IsFavorite"],
            data["Rating"],
            data["Likes"]
        ]);
        assert_eq!(got, expected, "{uri}");
        let item = json(s.app(Method::GET, &format!("/Items/{}", s.id()), None, &token).await).await;
        assert_eq!(item["UserData"], data);
    }
}

#[tokio::test]
async fn an_administrator_cannot_save_settings_for_another_profile_of_the_same_account() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let admin = s.accounts.profile_by_id(Uuid::parse_str(&user).unwrap()).await.unwrap().unwrap();
    let guest = s.accounts.add_moved_profile(Uuid::from_u128(42), admin.account, "Guest").await.unwrap();
    let other = guest.id.simple();
    let changes = json!({ "EnableNextEpisodeAutoPlay": false, "AudioLanguagePreference": "fre" });
    for path in [
        format!("/Users/{other}/Configuration"),
        format!("/Users/Configuration?userId={other}"),
        format!("/Users/{user}/Configuration?userId={other}"),
    ] {
        let answer = s.app(Method::POST, &path, Some(changes.clone()), &token).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{path}");
    }
    for profile in [admin, guest] {
        assert_eq!(s.accounts.profile_by_id(profile.id).await.unwrap().unwrap(), profile);
    }
}

async fn guest_sign_in(s: &Server, user: &str) -> (Uuid, String) {
    let admin = s.accounts.profile_by_id(Uuid::parse_str(user).unwrap()).await.unwrap().unwrap();
    let guest = s.accounts.add_moved_profile(Uuid::from_u128(42), admin.account, "Guest").await.unwrap();
    let switched = s.web(Method::POST, "/api/v1/auth/switch", Some(json!({"profile": guest.id}))).await;
    assert_eq!(switched.status(), StatusCode::OK);
    let made = s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name": "Player"}))).await;
    let password = json(made).await;
    let login = json(s.home_assistant_signs_in(password["password"].as_str().unwrap()).await).await;
    assert_eq!(login["User"]["Id"], guest.id.simple().to_string());
    (guest.id, login["AccessToken"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn display_preferences_belong_to_one_profile_even_on_the_same_account() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    let admin = Uuid::parse_str(&user).unwrap();
    let path = "/DisplayPreferences/usersettings?client=emby";
    let cases = [(token.as_str(), guest, "main"), (theirs.as_str(), admin, "guest")];
    for (actor, other, value) in cases {
        let body = json!({"CustomPrefs": {"name": value}});
        let wrong = format!("{path}&userId={other}");
        assert_eq!(s.app(Method::GET, &wrong, None, actor).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(s.app(Method::POST, &wrong, Some(body.clone()), actor).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(json(s.app(Method::GET, path, None, actor).await).await["CustomPrefs"], json!({}));
        assert_eq!(s.app(Method::POST, path, Some(body), actor).await.status(), StatusCode::NO_CONTENT);
    }
    for (actor, _, value) in cases {
        assert_eq!(json(s.app(Method::GET, path, None, actor).await).await["CustomPrefs"]["name"], value);
    }

    s.db.close().await;
    let db = db::Db::open(&s._dir.path().join("bosh.db")).await.unwrap();
    let accounts = accounts::Accounts::new(Context::new(s.clock.clone(), Arc::new(SeededRandom::new(9))), db);
    for (actor, _, value) in cases {
        let viewer = accounts.jellyfin_token(actor).await.unwrap().unwrap();
        let saved = accounts.jellyfin_preferences(&viewer, "emby", "usersettings").await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&saved).unwrap()["CustomPrefs"]["name"], value);
    }
}

#[tokio::test]
async fn item_data_is_scoped_to_the_target_and_only_admins_can_choose_another() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let admin = s.accounts.profile_by_id(Uuid::parse_str(&user).unwrap()).await.unwrap().unwrap();
    let guest = Uuid::from_u128(42);
    s.accounts.add_moved_profile(guest, admin.account, "Guest").await.unwrap();
    let write = format!("/UserItems/{}/UserData?userId={guest}", s.id());
    let read = format!("/Users/{guest}/Items/{}/UserData", s.id());
    let mark = format!("/Users/{guest}/PlayedItems/{}", s.id());
    let body = json!({"PlayCount":7});
    assert_eq!(s.app(Method::POST, &write, Some(body), &token).await.status(), StatusCode::OK);
    assert_eq!(s.app(Method::POST, &mark, None, &token).await.status(), StatusCode::OK);
    let data = json(s.app(Method::GET, &read, None, &token).await).await;
    assert_eq!(data["PlayCount"], 7);
    assert_eq!(data["Played"], true);
    let own = format!("/UserItems/{}/UserData?userId={}", s.id(), Uuid::nil());
    assert_eq!(json(s.app(Method::GET, &own, None, &token).await).await["PlayCount"], 0);
    s.limit(&guest.to_string(), limits::Limits { libraries: Some(vec![]), ..Default::default() }).await;
    assert_eq!(s.app(Method::DELETE, &mark, None, &token).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.app(Method::GET, &read, None, &token).await.status(), StatusCode::NOT_FOUND);
    s.limit(&user, limits::Limits::default()).await;
    assert_eq!(s.app(Method::GET, &read, None, &token).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.app(Method::POST, &write, Some(json!({"PlayCount":1})), &token).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.app(Method::DELETE, &mark, None, &token).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.catalog.people_data(guest, &[s.work]).await.unwrap()[&s.work].times_watched, 7);
}

#[tokio::test]
async fn invalid_sync_fields_and_another_profile_are_refused_before_any_changes() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let uri = format!("/UserItems/{}/UserData", s.id());
    let before = json(s.app(Method::GET, &uri, None, &token).await).await;
    for body in [
        json!({"IsFavorite": true, "LastPlayedDate": "never"}),
        json!({"Played": true, "LastPlayedDate": 1}),
        json!({"Rating": 8, "PlayCount": 2_147_483_648_i64}),
        json!({"Played": "sometimes", "IsFavorite": true}),
        json!({"Played": true, "PlaybackPositionTicks": "1.5"}),
        json!({"Played": true, "PlaybackPositionTicks": "9223372036854775808"}),
    ] {
        assert_eq!(s.app(Method::POST, &uri, Some(body), &token).await.status(), StatusCode::BAD_REQUEST);
    }
    let rating = format!("/UserItems/{}/Rating?likes=maybe", s.id());
    assert_eq!(s.app(Method::POST, &rating, None, &token).await.status(), StatusCode::BAD_REQUEST);
    let other = format!("{uri}?userId={}", "1".repeat(32));
    let body = json!({"PlaybackPositionTicks": 120_000 * TICKS_PER_MS, "LastPlayedDate": "2024-05-01"});
    assert_eq!(s.app(Method::POST, &other, Some(body), &token).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(json(s.app(Method::GET, &uri, None, &token).await).await, before);
}

#[tokio::test]
async fn direct_positions_skip_playback_thresholds_until_the_next_play() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let (short, _) = two_versions(&s, &token).await;
    let uri = format!("/UserItems/{short}/UserData");
    for ticks in [1, DURATION_MS / 2 * TICKS_PER_MS, -1, 0, 120_000 * TICKS_PER_MS + 9] {
        let data = json(s.app(Method::POST, &uri, Some(json!({"PlaybackPositionTicks":ticks})), &token).await).await;
        assert_eq!(data["Played"], false);
        assert_eq!(data["PlaybackPositionTicks"], ticks);
        assert!(data["LastPlayedDate"].is_null());
        assert_eq!(data["PlayCount"], 0);
        if ticks == DURATION_MS / 2 * TICKS_PER_MS {
            assert_eq!(data["PlayedPercentage"], 100.0);
        }
    }
    let resume = json(s.app(Method::GET, "/UserItems/Resume", None, &token).await).await;
    assert_eq!(resume["Items"][0]["UserData"]["PlaybackPositionTicks"], 120_000 * TICKS_PER_MS + 9);
    s.play_on_the_web(180_000).await;
    let data = json(s.app(Method::GET, &uri, None, &token).await).await;
    assert_eq!(data["PlaybackPositionTicks"], 180_000 * TICKS_PER_MS);
    assert!(data["LastPlayedDate"].is_string());
}
