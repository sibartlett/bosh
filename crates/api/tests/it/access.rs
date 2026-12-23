//! Each route's declared access (`x-access` in the API document) against
//! what its handler enforces ([api.md](../../../../specs/api.md#scopes)):
//! every operation asked by no one, by a member, and by an administrator
//! who hasn't confirmed administration, about the member's account and
//! about their own. A route added is checked from the document, with
//! nothing to add here unless it needs something that's there.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use accounts::{Accounts, Device};
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalog::{Catalog, NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::Connections;
use serde_json::{Map, Value, json};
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
    /// What plays.
    film: Uuid,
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

/// A film every profile may play.
async fn film(db: &db::Db, context: &Context, catalog: &Catalog, connections: &Connections, media: &Path) -> Uuid {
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
    let location = catalog.add_library(library).await.unwrap().locations[0].id;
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
    sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap()
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(11)));
    let accounts = Accounts::new(context.clone(), db.clone());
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
    let connections = Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let auth = Arc::new(SessionAuth::new(accounts.clone()));
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let film = film(&db, &context, &catalog, &connections, media.path()).await;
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
    let casting = cast::Casting::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        playback.clone(),
        &[3; 32],
        cast::Options {
            listening: cast::Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: false },
            setup_port: 9,
            look: Box::new(cast::Mdns),
            docker_bridge: true,
            cast_within: cast::CAST_WITHIN,
            sees: None,
            seer: None,
            live_rules: None,
        },
    );
    let (_, push) = crate::push::fake(&db, context.clone());
    let api = Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs, auth)
        .with_playback(playback)
        .with_downloads(downloads)
        .with_live(live)
        .with_tuning(tuning)
        .with_recordings(recordings)
        .with_casting(casting)
        .with_push(push);
    let admin = Who { account: owner.me.account, profile: owner.me.profile };
    let member = Who { account: robin.account, profile: robin.profile };
    Server { _dir: dir, _media: media, db, clock, context, router: api.router(), admin, member, film }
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

    /// What `route` answers `who`, or no one, asked about `whose` account.
    async fn ask(&self, route: &Route, who: Option<Who>, whose: Who) -> Answer {
        let mut uri = route.uri.replace(ACCOUNT, &whose.account.to_string());
        uri = uri.replace(PROFILE, &whose.profile.to_string());
        if uri.contains(SESSION) {
            uri = uri.replace(SESSION, &self.session(whose).await.0.to_string());
        }
        if uri.contains(PLAYING) {
            uri = uri.replace(PLAYING, &self.playing(whose).await.to_string());
        }
        let mut request = Request::builder().method(route.method.as_str()).uri(uri).header("x-requested-with", "web");
        if let Some(who) = who {
            request = request.header(header::COOKIE, format!("bosh_session={}", self.session(who).await.1));
        }
        let body = match &route.body {
            Some((kind, body)) => {
                request = request.header(header::CONTENT_TYPE, *kind);
                Body::from(body.clone())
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

/// The value of `path`'s parameter `name` where a made-up one would be
/// answered before who asks is looked at.
fn there(path: &str, name: &str) -> Option<&'static str> {
    Some(match name {
        "id" if path.starts_with("/api/v1/accounts/{id}") => ACCOUNT,
        "id" if path.starts_with("/api/v1/profiles/{id}") => PROFILE,
        "id" | "session" if path.starts_with(&format!("/api/v1/playback/{{{name}}}")) => PLAYING,
        "session" => SESSION,
        _ => return None,
    })
}

/// An operation of the document, as a request that reaches its handler.
struct Route {
    name: String,
    access: String,
    method: String,
    uri: String,
    body: Option<(&'static str, Vec<u8>)>,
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
            let content = operation["requestBody"]["content"].as_object();
            let body = content.map(|content| match content.get("application/json") {
                Some(json) => ("application/json", example(document, &json["schema"], 0).to_string().into_bytes()),
                None => ("application/octet-stream", b"x".to_vec()),
            });
            routes.push(Route {
                name: format!("{} {path}", method.to_uppercase()),
                access: operation["x-access"].as_str().unwrap().to_owned(),
                method: method.to_uppercase(),
                uri,
                body,
            });
        }
    }
    routes
}

/// Routes whose handlers answer `unavailable` here, for want of a part of
/// the server this one hasn't: only what they check before it is checked.
const UNREACHED: [&str; 9] = [
    // The server's address, but for one: its secret key.
    "GET /.well-known/away-check",
    "POST /api/v1/account/two-step/app",
    "POST /api/v1/away-check/start",
    "GET /api/v1/away-check/{id}/download",
    "POST /api/v1/away-check/{id}/report",
    "POST /api/v1/network/address/offer",
    // Automation.
    "POST /api/v1/requests",
    "DELETE /api/v1/requests/{id}",
    // Background work.
    "GET /api/v1/works/{id}/previews",
];

/// Why what `route` answered isn't what it declares.
fn drift(route: &Route, nobody: &Answer, member: &[Answer; 2], admin: &[Answer; 2]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut check = |right: bool, why: &str, answer: &Answer| {
        if !right {
            wrong.push(format!("{} ({}): {why}: {answer:?}", route.name, route.access));
        }
    };
    let signed_in = || member.iter().chain(admin);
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
            if route.uri.contains(PROFILE) {
                check(!member[1].succeeded(), "opens another's to a member", &member[1]);
            }
            if route.uri.contains(PLAYING) {
                for [own, others] in [member, admin] {
                    check(own.code != "not_found", "doesn't find their own", own);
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
                let found = own.code != "not_found" || !route.uri.contains(PLAYING);
                check(found, &format!("doesn't find {who}'s own"), own);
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
    let mut unreached = Vec::new();
    // One at a time: some end every session of an account.
    for route in &routes {
        let nobody = s.ask(route, None, s.member).await;
        let member = [s.ask(route, Some(s.member), s.member).await, s.ask(route, Some(s.member), s.admin).await];
        let admin = [s.ask(route, Some(s.admin), s.admin).await, s.ask(route, Some(s.admin), s.member).await];
        if admin.iter().all(|a| a.code == "unavailable") {
            unreached.push(route.name.as_str());
        }
        wrong.extend(drift(route, &nobody, &member, &admin));
    }
    assert!(wrong.is_empty(), "{} answers differ from the document:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(unreached, UNREACHED, "routes that answer before doing anything here");
}
