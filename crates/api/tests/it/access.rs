//! Each route's declared access (`x-access` in the API document) against
//! what its handler enforces ([api.md](../../../../specs/api.md#scopes)):
//! every operation asked by no one, by a member, and by an administrator
//! who hasn't confirmed administration, about the member's account and
//! about their own. A route added is checked from the document, with
//! nothing to add here unless it needs something that's there. The server
//! has every part a route asks for, with stand-ins on this computer for
//! what's elsewhere (TMDB, Radarr, a picture's server).

#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use accounts::{Accounts, Device};
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use catalog::{Catalog, NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, OutsideClient, Role};
use serde_json::{Map, Value, json};
use servarr::fake::{FakeMovie, FakeServarr};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

/// Someone who asks: their account and its main profile.
#[derive(Clone, Copy)]
struct Who {
    account: Uuid,
    profile: Uuid,
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    context: Context,
    router: axum::Router,
    admin: Who,
    member: Who,
    away: away::Away,
    /// What plays, and its library.
    film: Uuid,
    library: Uuid,
    _tmdb: metadata_tmdb::fake::FakeTmdb,
    _radarr: FakeServarr,
}

/// What a route answered: its status, and its error's code and message.
#[derive(Debug, Clone, Default)]
struct Answer {
    status: StatusCode,
    code: String,
    message: String,
}

impl Answer {
    fn succeeded(&self) -> bool {
        self.status.is_success() || self.status.is_redirection()
    }

    /// Refused for want of a sign-in.
    fn sign_in_first(&self) -> bool {
        self.status == StatusCode::UNAUTHORIZED && self.message == SIGN_IN_FIRST
    }

    fn confirm_first(&self) -> bool {
        self.code == "confirmation_required"
    }

    /// Refused for not being an administrator.
    fn admins_only(&self) -> bool {
        self.code == "forbidden" && self.message == ADMINS_ONLY
    }
}

/// What a route says to no one, where signing in would help; other `401`s
/// are about the sign-in itself (a wrong password).
const SIGN_IN_FIRST: &str = "Sign in first.";

/// What a route only administrators may ask says to anyone else.
const ADMINS_ONLY: &str = "Only administrators can do that.";

/// A film every profile may play, and its library.
async fn film(
    db: &db::Db,
    context: &Context,
    catalog: &Catalog,
    connections: &Connections,
    media: &Path,
) -> (Uuid, Uuid) {
    let film = media.join("Heat (1995).mp4");
    std::fs::write(&film, vec![7u8; 4096]).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    let connection = sources_local::this_computer(connections).await.unwrap();
    let library = NewLibrary {
        name: "Movies".into(),
        kind: "movies".into(),
        language: "en".into(),
        country: "US".into(),
        locations: vec![NewLocation { connection, root: media.to_str().unwrap().to_owned() }],
    };
    let added = catalog.add_library(library).await.unwrap();
    let location = added.locations[0].id;
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(location, || false).await.unwrap();
    let video = MediaStream { kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() };
    let info = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(600_000),
        streams: vec![video],
        ..MediaInfo::default()
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probe = serde_json::to_string(&info).unwrap();
        let probed = Probed { probe, version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let film = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    (film, added.library.id)
}

/// Radarr, on this computer, which `library`'s requests go to, and a film
/// there to ask it for ([`WANTED`]).
async fn radarr(
    db: &db::Db,
    context: &Context,
    catalog: &Catalog,
    connections: &Connections,
    library: Uuid,
) -> FakeServarr {
    let ronin = FakeMovie { tmdb: 8195, imdb: "tt0122690", title: "Ronin", year: 1998 };
    let fake = FakeServarr::radarr(KEY, context.now_ms(), vec![ronin]).await;
    let settings = json!({ "address": fake.address().as_str(), "api_key": KEY });
    let roles = [Role::Fulfiller];
    let connection = connections.store().create(&radarr::Radarr, "Radarr", &roles, settings).await.unwrap();
    connections.open(connection.id).await.unwrap();
    let target = catalog::ImportTarget { connection: connection.id, root_folder: None };
    assert!(catalog.set_import_target(library, Some(&target)).await.unwrap());
    let mut tx = db.write().await.unwrap();
    for insert in [
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Ronin', 'ronin', 1998, 'provider', 0)",
        "INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', '8195', ?1)",
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies) VALUES (?2, ?1, ?1, 'movie', 0)",
    ] {
        sqlx::query(insert).bind(WANTED_ID).bind(library).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    fake
}

/// Pictures not fetched yet, of `film` and of a box set ([`PICTURE`],
/// [`BOXSET`], [`COVER`]), and what fetches them: from this computer,
/// standing in for `pictures.test`.
async fn pictures(
    db: &db::Db,
    context: &Context,
    catalog: &Catalog,
    blobs: &metadata::Blobs,
    film: Uuid,
) -> Arc<metadata::Fetcher> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(20, 30).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let served = axum::Router::new().fallback(move || std::future::ready(([(header::CONTENT_TYPE, "image/png")], png)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let mut tx = db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
         VALUES (?1, 'tmdb', '1', 'A box set', 'box set', 0, 0)",
    )
    .bind(BOXSET_ID)
    .execute(&mut *tx)
    .await
    .unwrap();
    for (id, owner, owner_id) in [(PICTURE_ID, "work_id", film), (COVER_ID, "box_set_id", BOXSET_ID)] {
        let insert =
            format!("INSERT INTO artwork (id, {owner}, kind, source, url) VALUES (?1, ?2, 'poster', 'provider', ?3)");
        sqlx::query(sqlx::AssertSqlSafe(insert))
            .bind(id)
            .bind(owner_id)
            .bind(PICTURE_URL)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let http = OutsideClient::pinned(
        context.clone(),
        integrations::Reach::Public,
        integrations::Budget::new(context.clone(), integrations::Limits::default()),
        integrations::Redactor::default(),
        &[("pictures.test", address)],
    );
    metadata::Fetcher::new(catalog.clone(), blobs.clone(), http.unwrap())
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(11)));
    let accounts = Accounts::new(context.clone(), db.clone()).with_secret_key(&[7; 32]);
    let code = accounts.setup_code().await.unwrap().unwrap();
    let device = Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let owner = accounts.setup(&code, "Sam", PASSWORD, None, &device).await.unwrap();
    let viewer = accounts.session(owner.token.expose()).await.unwrap().unwrap();
    accounts.make_account(&viewer, "Robin", PASSWORD, None).await.unwrap();
    let robin = accounts.sign_in("Robin", PASSWORD, &device).await.unwrap().me;
    // A password an administrator set is changed before anything else.
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_change_needed = 0").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(radarr::Radarr)).unwrap();
    let tmdb = metadata_tmdb::fake::FakeTmdb::start(KEY, Vec::new()).await;
    let provider = metadata_tmdb::Tmdb::at(tmdb.api());
    registry.register(Arc::new(provider.clone())).unwrap();
    let connections = Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let auth = Arc::new(SessionAuth::new(accounts.clone()));
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let (film, library) = film(&db, &context, &catalog, &connections, media.path()).await;
    let radarr = radarr(&db, &context, &catalog, &connections, library).await;
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let fetcher = pictures(&db, &context, &catalog, &blobs, film).await;
    let previews = playback::Previews::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
        dir.path().join("generated"),
    );
    let (settings, roles) = (json!({ "api_key": KEY }), [Role::MetadataProvider]);
    let connected = connections.store().create(&provider, "TMDB", &roles, settings).await.unwrap();
    connections.open(connected.id).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(previews.clone()).build();
    previews.set_jobs(jobs.clone());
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
    let signer = away::Signer::from_seed(&[9; 32]).unwrap();
    let address = away::Address { way: away::Way::Proxy, name: Some(HOST.into()) };
    let away = away::Away::with_configured(db.clone(), context.clone(), signer, Some(address)).await.unwrap().0;
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let downloads = playback::Downloads::new(playback.clone(), dir.path().join("conversions"));
    let live = live::Live::new(context.clone(), db.clone(), connections.clone());
    let tuning =
        live::tuning::Tuning::new(live.clone(), dir.path().join("cache/live"), None, live::tuning::Timings::default());
    let recordings = live::recordings::Recordings::new(
        tuning.clone(),
        catalog.clone(),
        None,
        None,
        dir.path().join("recordings"),
        live::recordings::RecordTimings::default(),
    );
    let casting = crate::cast::casting(&context, &db, &catalog, &playback);
    let (_, push) = crate::push::fake(&db, context.clone());
    let api = Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs, auth)
        .with_blobs(blobs)
        .with_fetcher(fetcher)
        .with_previews(previews)
        .with_hooks(hooks)
        .with_automation(automation)
        .with_away(Some(away.clone()))
        .with_playback(playback)
        .with_downloads(downloads)
        .with_live(live)
        .with_tuning(tuning)
        .with_recordings(recordings)
        .with_casting(casting)
        .with_push(push);
    let admin = Who { account: owner.me.account, profile: owner.me.profile };
    let member = Who { account: robin.account, profile: robin.profile };
    let router = api.router();
    Server {
        _dir: dir,
        _media: media,
        db,
        clock,
        context,
        router,
        admin,
        member,
        away,
        film,
        library,
        _tmdb: tmdb,
        _radarr: radarr,
    }
}

impl Server {
    /// A new session of `who`'s, administration not confirmed in it: one
    /// for each request, as some end the session they're asked in.
    async fn session(&self, who: Who) -> (Uuid, String) {
        let id = self.context.new_id();
        let token = format!("{0}{0}", id.simple());
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        )
        .bind(id)
        .bind(Sha256::digest(token.as_bytes()).to_vec())
        .bind(who.account)
        .bind(who.profile)
        .bind(self.context.now_ms())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        (id, token)
    }

    /// A playback session of `who`'s, going: one for each request, as some
    /// end it.
    async fn playing(&self, who: Who) -> Uuid {
        // As fast as a profile may start them.
        self.clock.advance(Duration::from_secs(1));
        let can = json!({ "containers": ["mp4"], "video": [{ "codec": "h264" }], "audio_decode": [],
                          "hls": { "segments": ["ts", "fmp4"], "variants": true }, "seamless_switch": false });
        let body = json!({ "work": self.film, "device": who.profile, "profile": can });
        let request = Request::post("/api/v1/play")
            .header("x-requested-with", "web")
            .header(header::COOKIE, format!("bosh_session={}", self.session(who).await.1))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()));
        let answer = self.router.clone().oneshot(request.unwrap()).await.unwrap();
        let status = answer.status();
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        serde_json::from_slice::<Value>(&body).unwrap()["session"].as_str().unwrap().parse().unwrap()
    }

    /// A request of `whose`'s for the film: a new one for each request, as
    /// some remove it.
    async fn requested(&self, whose: Who) -> Uuid {
        let id = self.context.new_id();
        let mut tx = self.db.write().await.unwrap();
        // Through no connection there is, so nothing's to undo elsewhere.
        sqlx::query(
            "INSERT OR REPLACE INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, made, seq)
             VALUES (?1, ?2, ?3, ?4, ?1, 'all', 0, 0)",
        )
        .bind(id)
        .bind(whose.profile)
        .bind(self.film)
        .bind(self.library)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A check from away waiting for a phone, or with one `checking`: its
    /// id. A new one for each request, as it runs once.
    async fn away_check(&self, checking: bool) -> String {
        // As often as an address may open one.
        self.clock.advance(Duration::from_secs(10));
        let check = self.away.start_away(away::Lookup::Skipped, true).await.unwrap().open.unwrap().id;
        if checking {
            self.away.phone_start(&check, PHONE.parse().unwrap(), away::PhoneAt::Away).await.unwrap();
        }
        check
    }

    /// `text`, a route's address or body, with what's there in place of
    /// what stands for it, `whose` where it's someone's.
    async fn filled(&self, text: &str, whose: Who) -> String {
        let mut text = text.to_owned();
        for (stands, id) in [
            (ACCOUNT, whose.account),
            (PROFILE, whose.profile),
            (FILM, self.film),
            (PICTURE, PICTURE_ID),
            (BOXSET, BOXSET_ID),
            (COVER, COVER_ID),
            (WANTED, WANTED_ID),
        ] {
            text = text.replace(stands, &id.to_string());
        }
        if text.contains(SESSION) {
            text = text.replace(SESSION, &self.session(whose).await.0.to_string());
        }
        if text.contains(PLAYING) {
            text = text.replace(PLAYING, &self.playing(whose).await.to_string());
        }
        if text.contains(REQUEST) {
            text = text.replace(REQUEST, &self.requested(whose).await.to_string());
        }
        for (stands, checking) in [(WAITING, false), (CHECKING, true)] {
            if text.contains(stands) {
                text = text.replace(stands, &self.away_check(checking).await);
            }
        }
        text
    }

    /// What `route` answers `who`, or no one, asked about `whose` account.
    async fn ask(&self, route: &Route, who: Option<Who>, whose: Who) -> Answer {
        let uri = self.filled(&route.uri, whose).await;
        let mut request = Request::builder()
            .method(route.method.as_str())
            .uri(uri)
            .header(header::HOST, HOST)
            .header("x-requested-with", "web")
            .extension(ConnectInfo(SocketAddr::new(PHONE.parse().unwrap(), 50000)));
        if let Some(who) = who {
            request = request.header(header::COOKIE, format!("bosh_session={}", self.session(who).await.1));
        }
        let body = match &route.body {
            Some((kind, body)) => {
                request = request.header(header::CONTENT_TYPE, *kind);
                Body::from(self.filled(body, whose).await)
            }
            None => Body::empty(),
        };
        let answer = self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = answer.status();
        if status.is_success() || status.is_redirection() {
            // Not read: an event stream never ends.
            return Answer { status, ..Answer::default() };
        }
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        Answer { status, code: text(&body["code"]), message: text(&body["message"]) }
    }
}

/// Stand for what's there in a route's address, until it's asked.
const ACCOUNT: &str = "ACCOUNT";
const PROFILE: &str = "PROFILE";
const SESSION: &str = "SESSION";
/// A playback session.
const PLAYING: &str = "PLAYING";

/// The film that plays, and one of its pictures.
const FILM: &str = "FILM";
const PICTURE: &str = "PICTURE";
const PICTURE_ID: Uuid = Uuid::from_u128(0x1001);
/// A box set, and its poster.
const BOXSET: &str = "BOXSET";
const BOXSET_ID: Uuid = Uuid::from_u128(0x1002);
const COVER: &str = "COVER";
const COVER_ID: Uuid = Uuid::from_u128(0x1003);
/// A film to request.
const WANTED: &str = "WANTED";
const WANTED_ID: Uuid = Uuid::from_u128(0x1004);
/// A request for a film.
const REQUEST: &str = "REQUEST";
/// A check from away, waiting for a phone, and one with its phone.
const WAITING: &str = "WAITING";
const CHECKING: &str = "CHECKING";

/// Bosh's address, which requests are sent to, from an address elsewhere.
const HOST: &str = "bosh.example.com";
const PHONE: &str = "203.0.113.9";
const PICTURE_URL: &str = "http://pictures.test/poster.png";
/// The API key the stand-ins take.
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// The value of `path`'s parameter `name` where a made-up one would be
/// answered before who asks is looked at.
fn there(path: &str, name: &str) -> Option<&'static str> {
    Some(match name {
        "id" if path.starts_with("/api/v1/accounts/{id}") => ACCOUNT,
        "id" if path.starts_with("/api/v1/profiles/{id}") => PROFILE,
        "id" if path.starts_with("/api/v1/playback/{id}") => PLAYING,
        "session" if path.starts_with("/api/v1/playback/{session}") => PLAYING,
        "session" => SESSION,
        "id" if path == "/api/v1/works/{id}/previews" => FILM,
        "id" if path == "/api/v1/works/{id}/artwork/options/{option}" => FILM,
        "option" if path.starts_with("/api/v1/works/{id}") => PICTURE,
        "id" if path == "/api/v1/box-sets/{id}/posters/{option}" => BOXSET,
        "option" if path.starts_with("/api/v1/box-sets/{id}") => COVER,
        "id" if path.starts_with("/api/v1/requests/{id}") => REQUEST,
        "id" if path.starts_with("/api/v1/away-check/{id}") => CHECKING,
        _ => return None,
    })
}

/// The body sent to the route `name` where a made-up one would be refused
/// before what it asks for is looked at.
fn sent(name: &str) -> Option<Value> {
    Some(match name {
        "POST /api/v1/away-check/start" => json!({ "check": WAITING }),
        "POST /api/v1/requests" => json!({ "work": WANTED }),
        "POST /api/v1/artwork/pictures/link" => json!({ "url": PICTURE_URL }),
        _ => return None,
    })
}

/// An operation of the document, as a request that reaches its handler.
struct Route {
    name: String,
    access: String,
    method: String,
    uri: String,
    body: Option<(&'static str, String)>,
}

/// A value `schema` takes: what it requires, and no more.
fn example(document: &Value, schema: &Value, depth: u8) -> Value {
    if depth > 12 {
        return Value::Null;
    }
    if let Some(name) = schema["$ref"].as_str() {
        return example(document, document.pointer(name.trim_start_matches('#')).unwrap(), depth + 1);
    }
    if let Some(first) = schema["enum"].get(0) {
        return first.clone();
    }
    for any in ["oneOf", "anyOf"] {
        if let Some(of) = schema[any].as_array() {
            let first = of.iter().find(|s| s["type"] != "null").unwrap();
            return example(document, first, depth + 1);
        }
    }
    if let Some(parts) = schema["allOf"].as_array() {
        let mut whole = Map::new();
        for part in parts {
            match example(document, part, depth + 1) {
                Value::Object(part) => whole.extend(part),
                other => return other,
            }
        }
        return Value::Object(whole);
    }
    let kind = match &schema["type"] {
        Value::Array(kinds) => kinds.iter().find(|k| *k != "null").and_then(Value::as_str),
        kind => kind.as_str(),
    };
    match kind {
        Some("object") => {
            let required = schema["required"].as_array().cloned().unwrap_or_default();
            let fields = required.iter().map(|name| {
                let name = name.as_str().unwrap();
                (name.to_owned(), example(document, &schema["properties"][name], depth + 1))
            });
            Value::Object(fields.collect())
        }
        Some("array") => json!([]),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(false),
        Some("string") if schema["format"] == "uuid" => json!(Uuid::from_u128(0xabc)),
        Some("string") => json!("x"),
        _ => json!({}),
    }
}

fn routes(document: &Value) -> Vec<Route> {
    let mut routes = Vec::new();
    for (path, operations) in document["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let mut uri = path.clone();
            let mut query = Vec::new();
            for parameter in operation["parameters"].as_array().into_iter().flatten() {
                let name = parameter["name"].as_str().unwrap();
                let value = match (there(path, name), example(document, &parameter["schema"], 0)) {
                    (Some(value), _) => value.to_owned(),
                    (None, Value::String(value)) => value,
                    (None, other) => other.to_string(),
                };
                match parameter["in"].as_str().unwrap() {
                    "path" => uri = uri.replace(&format!("{{{name}}}"), &value),
                    "query" if parameter["required"] == true => query.push(format!("{name}={value}")),
                    _ => {}
                }
            }
            assert!(!uri.contains('{'), "{method} {path} has a path parameter it doesn't describe");
            if !query.is_empty() {
                uri = format!("{uri}?{}", query.join("&"));
            }
            let name = format!("{} {path}", method.to_uppercase());
            let content = operation["requestBody"]["content"].as_object();
            let body = content.map(|content| match content.get("application/json") {
                Some(json) => {
                    let body = sent(&name).unwrap_or_else(|| example(document, &json["schema"], 0));
                    ("application/json", body.to_string())
                }
                None => ("application/octet-stream", "x".to_owned()),
            });
            routes.push(Route {
                name,
                access: operation["x-access"].as_str().unwrap().to_owned(),
                method: method.to_uppercase(),
                uri,
                body,
            });
        }
    }
    routes
}

/// Routes that do what they're asked only with a part of the server, or
/// something there, made for them here: an administrator's succeed, so what
/// each checks on the way is known to be seen.
const REACHED: [&str; 12] = [
    // Bosh's address, and a check from away.
    "GET /.well-known/away-check",
    "POST /api/v1/away-check/start",
    "GET /api/v1/away-check/{id}/download",
    "POST /api/v1/away-check/{id}/report",
    "POST /api/v1/network/address/offer",
    // The server's secret key.
    "POST /api/v1/account/two-step/app",
    // Radarr.
    "POST /api/v1/requests",
    "DELETE /api/v1/requests/{id}",
    // Background work.
    "GET /api/v1/works/{id}/previews",
    // What fetches pictures.
    "GET /api/v1/works/{id}/artwork/options/{option}",
    "GET /api/v1/box-sets/{id}/posters/{option}",
    "POST /api/v1/artwork/pictures/link",
];

/// Why what `route` answered isn't what it declares.
fn drift(route: &Route, nobody: &Answer, member: &[Answer; 2], admin: &[Answer; 2]) -> Vec<String> {
    let mut wrong = Vec::new();
    let reached = !REACHED.contains(&route.name.as_str()) || admin[0].succeeded();
    let mut check = |right: bool, why: &str, answer: &Answer| {
        if !right {
            wrong.push(format!("{} ({}): {why}: {answer:?}", route.name, route.access));
        }
    };
    let signed_in = || member.iter().chain(admin);
    check(reached, "isn't reached by an administrator here", &admin[0]);
    if route.uri.contains(PLAYING) {
        for [own, _] in [member, admin] {
            check(own.code != "not_found", "doesn't find what they play", own);
        }
    }
    match route.access.as_str() {
        "public" | "key" => {
            for answer in signed_in().chain([nobody]) {
                check(!answer.sign_in_first(), "asks for a sign-in", answer);
                check(!answer.admins_only() && !answer.confirm_first(), "asks for an administrator", answer);
                check(route.access == "public" || !answer.succeeded(), "opens without its key", answer);
            }
        }
        "session" => {
            // Signing out leaves no session, whoever asks.
            let signs_out = route.name == "POST /api/v1/auth/sign-out";
            check(nobody.sign_in_first() || signs_out, "doesn't ask for a sign-in", nobody);
            for answer in signed_in() {
                check(!answer.sign_in_first(), "refuses a session", answer);
            }
            // What asks a member to confirm it's them asks an administrator
            // too, which isn't administration.
            for answer in admin {
                check(!answer.confirm_first() || member[0].confirm_first(), "needs administration confirmed", answer);
            }
            check(!member.iter().all(Answer::admins_only), "opens to no member (manager_session)", &member[0]);
            // What's about any account is administration, of someone else's.
            check(!route.uri.contains(ACCOUNT), "is about an account (own_or_admin_session)", &admin[1]);
            if route.uri.contains(PROFILE) || route.uri.contains(REQUEST) {
                check(!member[1].succeeded(), "opens another's to a member", &member[1]);
            }
            if route.uri.contains(PLAYING) {
                for [_, others] in [member, admin] {
                    check(!others.succeeded(), "opens another's", others);
                }
            }
        }
        "manager_session" => {
            check(nobody.sign_in_first(), "doesn't ask for a sign-in", nobody);
            for answer in member {
                check(answer.admins_only(), "opens to a member", answer);
            }
            for answer in admin {
                check(!answer.sign_in_first() && !answer.admins_only(), "refuses an administrator", answer);
                check(!answer.confirm_first(), "needs administration confirmed", answer);
            }
        }
        "own_or_admin_session" => {
            check(nobody.sign_in_first(), "doesn't ask for a sign-in", nobody);
            for (answers, who) in [(member, "a member"), (admin, "an administrator")] {
                let own = &answers[0];
                let refused = own.sign_in_first() || own.admins_only() || own.confirm_first();
                check(!refused, &format!("refuses {who} their own"), own);
            }
            // Another's account isn't there for a member.
            check(member[1].code == "not_found", "opens another's to a member", &member[1]);
            check(admin[1].confirm_first(), "opens another's without administration confirmed", &admin[1]);
        }
        "admin_session" => {
            check(nobody.sign_in_first(), "doesn't ask for a sign-in", nobody);
            let [own, others] = admin;
            check(others.confirm_first(), "opens without administration confirmed", others);
            // Of their own account, some say no whoever asks (nobody
            // deletes their own).
            check(own.confirm_first() || own.code == "forbidden", "opens without administration confirmed", own);
            // Another's account isn't there for a member; as the
            // administrator was asked to confirm, what was asked about is.
            for answer in member {
                check(matches!(answer.code.as_str(), "forbidden" | "not_found"), "opens to a member", answer);
            }
        }
        other => check(false, &format!("this test doesn't know {other}"), nobody),
    }
    wrong
}

#[tokio::test(flavor = "multi_thread")]
async fn every_handler_enforces_the_access_its_route_declares() {
    let document: Value = serde_json::from_str(&api::openapi_json()).unwrap();
    let s = server().await;
    let routes = routes(&document);
    assert!(routes.len() > 400, "{} routes", routes.len());
    let mut wrong = Vec::new();
    let mut unavailable = Vec::new();
    // One at a time: some end every session of an account.
    for route in &routes {
        let nobody = s.ask(route, None, s.member).await;
        let member = [s.ask(route, Some(s.member), s.member).await, s.ask(route, Some(s.member), s.admin).await];
        let admin = [s.ask(route, Some(s.admin), s.admin).await, s.ask(route, Some(s.admin), s.member).await];
        if admin.iter().all(|a| a.code == "unavailable") {
            unavailable.push(route.name.as_str());
        }
        wrong.extend(drift(route, &nobody, &member, &admin));
    }
    assert!(wrong.is_empty(), "{} answers differ from the document:\n{}", wrong.len(), wrong.join("\n"));
    assert!(unavailable.is_empty(), "this server hasn't the part these need: {unavailable:?}");
    let gone: Vec<_> = REACHED.into_iter().filter(|name| !routes.iter().any(|r| r.name == *name)).collect();
    assert!(gone.is_empty(), "no longer in the document: {gone:?}");
}
