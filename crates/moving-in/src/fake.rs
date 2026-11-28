//! A local server standing in for plex.tv and a Plex Media Server at once,
//! for tests: outside services are never called in CI
//! ([practices.md](../../../specs/practices.md#testing)). Its answers are
//! written by hand from what Plex's clients are known to be sent.
//!
//! It has one account, Alex, the server's owner, with a Home of three: Alex,
//! Robin (a managed user, Plex's "little kid" restriction) and Sam (a Home
//! member with a username and a PIN, `1234`). Pat is a friend the server
//! shares its first library with, and can't be read. Each person's
//! plex.tv token is `tv-<id>` and their token for the server `srv-<id>`;
//! Alex's plex.tv token is [`FakePlex::OWNER_TOKEN`].
//!
//! Its libraries and titles are a test's: [`FakePlex::add_section`],
//! [`FakePlex::add_title`], and each person's watch state on them,
//! [`FakePlex::watched`].

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test server")]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use url::Url;

/// The server's machine identifier.
pub const MACHINE: &str = "fake-machine-1";
/// Sam's Plex PIN.
pub const SAM_PIN: &str = "1234";

/// A Plex title in a fake library.
#[derive(Debug, Clone)]
pub struct FakeTitle {
    pub section: String,
    pub rating_key: String,
    /// 1 a movie, 2 a show, 4 an episode, 10 a track.
    pub kind: u8,
    pub title: String,
    pub year: Option<i64>,
    /// `tmdb://…`, `tvdb://…`, `imdb://…`.
    pub guids: Vec<String>,
    /// An episode's show, by its rating key, and its numbers.
    pub show: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// Its file as Plex sees it, with its size.
    pub file: Option<(String, i64)>,
}

/// A person's watch state on a title.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeState {
    pub views: i64,
    /// Seconds since 1970.
    pub last_viewed: Option<i64>,
    /// Milliseconds.
    pub offset: Option<i64>,
    /// 1 to 10.
    pub rating: Option<f64>,
}

struct Section {
    key: String,
    kind: String,
    title: String,
    location: String,
}

#[derive(Default)]
struct Store {
    sections: Vec<Section>,
    titles: Vec<FakeTitle>,
    /// By person's id, then rating key.
    states: BTreeMap<String, BTreeMap<String, FakeState>>,
    /// Each request's method and path (never its headers).
    requests: Vec<String>,
}

struct Inner {
    addr: SocketAddr,
    store: Mutex<Store>,
    /// Whether the PIN's been allowed on plex.tv's page.
    allowed: AtomicBool,
    /// Whether the server answers.
    down: AtomicBool,
    pins: AtomicU32,
}

/// The running fake. It stops when the test's runtime does.
#[derive(Clone)]
pub struct FakePlex {
    inner: Arc<Inner>,
}

/// The Home's people: id, uuid, name, username, restricted, protected.
const HOME: [(&str, &str, &str, &str, bool, bool); 3] = [
    ("1", "uuid-alex", "Alex", "alex", false, false),
    ("2", "uuid-robin", "Robin", "", true, false),
    ("3", "uuid-sam", "Sam", "sam", false, true),
];

impl FakePlex {
    pub const OWNER_TOKEN: &'static str = "tv-1";

    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let fake = Self {
            inner: Arc::new(Inner {
                addr,
                store: Mutex::new(Store::default()),
                allowed: AtomicBool::new(false),
                down: AtomicBool::new(false),
                pins: AtomicU32::new(0),
            }),
        };
        let app = Router::new().fallback(answer).with_state(fake.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.ok();
        });
        fake
    }

    /// Its address, as plex.tv's and as the server's.
    pub fn url(&self) -> Url {
        Url::parse(&format!("http://{}/", self.inner.addr)).unwrap()
    }

    /// The addresses moving in asks plex.tv at.
    pub fn urls(&self) -> crate::plex::PlexUrls {
        crate::plex::PlexUrls {
            tv: self.url(),
            app: self.url().join("auth").unwrap(),
            tv_reach: integrations::Reach::Local,
        }
    }

    /// Allows the sign-in, as the administrator does on plex.tv's page.
    pub fn allow(&self) {
        self.inner.allowed.store(true, Ordering::SeqCst);
    }

    /// Takes the server down, or brings it back.
    pub fn set_down(&self, down: bool) {
        self.inner.down.store(down, Ordering::SeqCst);
    }

    pub fn add_section(&self, key: &str, kind: &str, title: &str, location: &str) {
        self.inner.store.lock().unwrap().sections.push(Section {
            key: key.to_owned(),
            kind: kind.to_owned(),
            title: title.to_owned(),
            location: location.to_owned(),
        });
    }

    pub fn add_title(&self, title: FakeTitle) {
        self.inner.store.lock().unwrap().titles.push(title);
    }

    /// `person`'s (a Home id: 1, 2, 3) state on a title.
    pub fn watched(&self, person: &str, rating_key: &str, state: FakeState) {
        self.inner
            .store
            .lock()
            .unwrap()
            .states
            .entry(person.to_owned())
            .or_default()
            .insert(rating_key.to_owned(), state);
    }

    /// What was asked: method and path with its query.
    pub fn requests(&self) -> Vec<String> {
        self.inner.store.lock().unwrap().requests.clone()
    }
}

fn status(code: StatusCode) -> Response {
    code.into_response()
}

fn json_answer(value: Value) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

fn xml_answer(text: String) -> Response {
    ([(header::CONTENT_TYPE, "application/xml")], text).into_response()
}

/// Whose a token is: a person's id, and whether it's for the server.
fn whose(headers: &HeaderMap) -> Option<(String, bool)> {
    let token = headers.get("X-Plex-Token")?.to_str().ok()?;
    if let Some(id) = token.strip_prefix("tv-") {
        return HOME.iter().any(|h| h.0 == id).then(|| (id.to_owned(), false));
    }
    let id = token.strip_prefix("srv-")?;
    HOME.iter().any(|h| h.0 == id).then(|| (id.to_owned(), true))
}

async fn answer(Shared(fake): Shared<FakePlex>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let path = uri.path().trim_start_matches('/').to_owned();
    let query: BTreeMap<String, String> =
        uri.query().map(|q| url::form_urlencoded::parse(q.as_bytes()).into_owned().collect()).unwrap_or_default();
    let raw_query = uri.query().unwrap_or("").to_owned();
    fake.inner.store.lock().unwrap().requests.push(format!("{method} /{path}?{raw_query}"));
    let who = whose(&headers);
    let parts: Vec<&str> = path.split('/').collect();
    match (method.clone(), parts.as_slice()) {
        // plex.tv ----------------------------------------------------------------
        (Method::POST, ["api", "v2", "pins"]) => {
            let id = fake.inner.pins.fetch_add(1, Ordering::SeqCst) + 1;
            json_answer(json!({ "id": id, "code": format!("code{id}"), "authToken": null }))
        }
        (Method::GET, ["api", "v2", "pins", id]) => {
            let token = fake.inner.allowed.load(Ordering::SeqCst).then_some(FakePlex::OWNER_TOKEN);
            json_answer(json!({ "id": id.parse::<u32>().unwrap_or(0), "code": "code", "authToken": token }))
        }
        (Method::GET, ["api", "v2", "user"]) => match who {
            Some((id, false)) => {
                let h = HOME.iter().find(|h| h.0 == id).unwrap();
                json_answer(json!({ "id": id.parse::<i64>().unwrap(), "uuid": h.1, "username": h.3, "title": h.2 }))
            }
            _ => status(StatusCode::UNAUTHORIZED),
        },
        (Method::GET, ["api", "v2", "resources"]) => match who {
            Some((id, false)) => json_answer(json!([
                {
                    "name": "Living room", "productVersion": "1.41.0", "clientIdentifier": MACHINE,
                    "provides": "server", "owned": id == "1", "accessToken": format!("srv-{id}"),
                    "connections": [{ "uri": fake.url().as_str().trim_end_matches('/'), "local": true, "relay": false }],
                },
                { "name": "Phone", "clientIdentifier": "a-phone", "provides": "player", "owned": true, "connections": [] },
            ])),
            _ => status(StatusCode::UNAUTHORIZED),
        },
        (Method::GET, ["api", "v2", "home", "users"]) => match who {
            Some((id, false)) if id == "1" => {
                let users: Vec<Value> = HOME
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.0.parse::<i64>().unwrap(), "uuid": h.1, "title": h.2, "username": h.3,
                            "admin": h.0 == "1", "guest": false, "restricted": h.4,
                            "restrictionProfile": if h.4 { "little_kid" } else { "" }, "protected": h.5,
                        })
                    })
                    .collect();
                json_answer(json!({ "users": users }))
            }
            _ => status(StatusCode::UNAUTHORIZED),
        },
        (Method::POST, ["api", "v2", "home", "users", uuid, "switch"]) => {
            if !matches!(&who, Some((id, false)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            let Some(h) = HOME.iter().find(|h| h.1 == *uuid || h.0 == *uuid) else {
                return status(StatusCode::NOT_FOUND);
            };
            let form: BTreeMap<String, String> = url::form_urlencoded::parse(&body).into_owned().collect();
            if h.5 && form.get("pin").map(String::as_str) != Some(SAM_PIN) {
                return status(StatusCode::FORBIDDEN);
            }
            json_answer(json!({ "authToken": format!("tv-{}", h.0) }))
        }
        (Method::GET, ["api", "users"]) => {
            if !matches!(&who, Some((id, false)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            xml_answer(format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<MediaContainer friendlyName="myPlex" identifier="com.plexapp.plugins.myplex" size="3">
  <User id="2" title="Robin" username="" home="1" restricted="1" filterMovies="label!=Horror" filterTelevision="" filterMusic="">
    <Server id="9" serverId="9" machineIdentifier="{MACHINE}" name="Living room" allLibraries="1" owned="1"/>
  </User>
  <User id="3" title="Sam" username="sam" home="1" restricted="0" filterMovies="" filterTelevision="" filterMusic="">
    <Server id="9" serverId="9" machineIdentifier="{MACHINE}" name="Living room" allLibraries="1" owned="1"/>
  </User>
  <User id="4" title="Pat" username="pat" home="0" restricted="0" filterMovies="" filterTelevision="" filterMusic="">
    <Server id="9" serverId="9" machineIdentifier="{MACHINE}" name="Living room" allLibraries="0" owned="1"/>
  </User>
</MediaContainer>"#
            ))
        }
        (Method::GET, ["api", "servers", machine, "shared_servers"]) => {
            if !matches!(&who, Some((id, false)) if id == "1") || *machine != MACHINE {
                return status(StatusCode::UNAUTHORIZED);
            }
            let first = fake.inner.store.lock().unwrap().sections.first().map(|s| s.key.clone()).unwrap_or_default();
            xml_answer(format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<MediaContainer friendlyName="myPlex" identifier="com.plexapp.plugins.myplex" machineIdentifier="{MACHINE}" size="1">
  <SharedServer id="77" username="pat" userID="4" accessToken="not-for-you" name="Living room" owned="0">
    <Section id="1" key="{first}" title="First" type="movie" shared="1"/>
    <Section id="2" key="999" title="Other" type="show" shared="0"/>
  </SharedServer>
</MediaContainer>"#
            ))
        }
        // the server -------------------------------------------------------------
        (_, _) if fake.inner.down.load(Ordering::SeqCst) => status(StatusCode::SERVICE_UNAVAILABLE),
        (Method::GET, ["identity"]) => json_answer(json!({ "MediaContainer": { "machineIdentifier": MACHINE } })),
        (Method::GET, ["library", "sections"]) => {
            if !matches!(&who, Some((_, true))) {
                return status(StatusCode::UNAUTHORIZED);
            }
            let store = fake.inner.store.lock().unwrap();
            let directory: Vec<Value> = store
                .sections
                .iter()
                .map(|s| {
                    json!({ "key": s.key, "type": s.kind, "title": s.title, "uuid": format!("uuid-{}", s.key),
                        "Location": [{ "id": 1, "path": s.location }] })
                })
                .collect();
            json_answer(json!({ "MediaContainer": { "size": directory.len(), "Directory": directory } }))
        }
        (Method::GET, ["library", "sections", key, "all"]) => {
            let Some((person, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let kind: u8 = query.get("type").and_then(|t| t.parse().ok()).unwrap_or(1);
            let start: usize =
                headers.get("X-Plex-Container-Start").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
            let size: usize =
                headers.get("X-Plex-Container-Size").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(usize::MAX);
            let store = fake.inner.store.lock().unwrap();
            let none = BTreeMap::new();
            let states = store.states.get(&person).unwrap_or(&none);
            let all: Vec<Value> = store
                .titles
                .iter()
                .filter(|t| t.section == *key && t.kind == kind)
                .filter_map(|t| {
                    let state = states.get(&t.rating_key).copied().unwrap_or_default();
                    let keep = (!query.contains_key("unwatched") || state.views > 0)
                        && (!query.contains_key("inProgress") || state.offset.is_some_and(|o| o > 0))
                        && (!query.contains_key("userRating>>") || state.rating.is_some_and(|r| r > 0.0));
                    keep.then(|| item(&store, t, state))
                })
                .collect();
            let total = all.len();
            let page: Vec<Value> = all.into_iter().skip(start).take(size).collect();
            json_answer(json!({ "MediaContainer": { "size": page.len(), "totalSize": total, "Metadata": page } }))
        }
        _ => status(StatusCode::NOT_FOUND),
    }
}

fn item(store: &Store, t: &FakeTitle, state: FakeState) -> Value {
    let show = t.show.as_ref().and_then(|k| store.titles.iter().find(|s| s.rating_key == *k));
    let guids: Vec<Value> = t.guids.iter().map(|g| json!({ "id": g })).collect();
    let media: Vec<Value> = t
        .file
        .iter()
        .map(|(file, size)| json!({ "id": 1, "Part": [{ "id": 1, "file": file, "size": size }] }))
        .collect();
    let mut value = json!({
        // As Plex gives it: a number in text.
        "ratingKey": t.rating_key,
        "type": match t.kind { 1 => "movie", 2 => "show", 4 => "episode", _ => "track" },
        "title": t.title,
        "guid": format!("plex://{}/{}", t.kind, t.rating_key),
        "Guid": guids,
        "Media": media,
    });
    let map = value.as_object_mut().unwrap();
    if let Some(year) = t.year {
        map.insert("year".to_owned(), json!(year));
    }
    if let Some(show) = show {
        map.insert("grandparentRatingKey".to_owned(), json!(show.rating_key));
        map.insert("grandparentTitle".to_owned(), json!(show.title));
    }
    if let Some(season) = t.season {
        map.insert("parentIndex".to_owned(), json!(season));
    }
    if let Some(episode) = t.episode {
        map.insert("index".to_owned(), json!(episode));
    }
    if state.views > 0 {
        map.insert("viewCount".to_owned(), json!(state.views));
    }
    if let Some(at) = state.last_viewed {
        map.insert("lastViewedAt".to_owned(), json!(at));
    }
    if let Some(offset) = state.offset {
        map.insert("viewOffset".to_owned(), json!(offset));
    }
    if let Some(rating) = state.rating {
        map.insert("userRating".to_owned(), json!(rating));
    }
    value
}
