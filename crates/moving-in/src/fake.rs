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
//! [`FakePlex::watched`]; and what the household did to them: collections
//! ([`FakePlex::add_collection`]) and the rows they're on
//! ([`FakePlex::add_hub`]), each person's playlists
//! ([`FakePlex::add_playlist`]), pictures ([`FakePlex::add_picture`]), and
//! DVR rules ([`FakePlex::add_subscription`]); and the server's history,
//! plays by the server's account ids (1 for Alex, the owner; a plex.tv
//! id for anyone else, Pat's 4 among them: [`FakePlex::add_play`]), read
//! only by its owner, with the devices they name. A test may hold an
//! answer ([`FakePlex::hold_path`]), give Alex's profile a PIN, have Plex
//! refuse a library or answer an avatar otherwise ([`FakeAvatar`]), or
//! forget plays as its history is read. A title's edits, labels,
//! markers and pictures are in its [`FakeTitle::extra`], as Plex gives
//! them; a library's tags are those its titles carry, with their ids.
//!
//! As a real Plex Media Server does (1.43 measured), its listings (a
//! library's titles, its collections, a collection's or playlist's
//! titles) leave out the fields Plex locks (`Field`), however asked: only
//! `/library/metadata/{keys}` gives them, for one item or several at once
//! (`/library/metadata/1,2,3`), collections among them.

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
#[derive(Debug, Clone, Default)]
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
    /// A season's or an episode's parent (an episode's season), by its
    /// rating key.
    pub parent: Option<String>,
    /// More of Plex's fields, as Plex gives them (`Field`, `Label` with
    /// each tag's `id`, `Genre`, `Marker`, `Image`, `thumb`, `summary`…):
    /// an object, merged into the title as listed. `Marker` is only given
    /// where asked for.
    pub extra: Value,
}

/// A collection in a fake library: what it holds, by rating key, in its
/// order (a smart one's too, as Plex lists it now: the fake doesn't read
/// filters).
#[derive(Debug, Clone, Default)]
pub struct FakeCollection {
    pub section: String,
    pub rating_key: String,
    pub title: String,
    /// A smart one's filter, as Plex's `content`.
    pub content: Option<String>,
    pub items: Vec<String>,
    /// More of Plex's fields (`titleSort`, `summary`, `collectionSort`,
    /// `thumb`, `Field`, `Label`).
    pub extra: Value,
}

/// A person's playlist.
#[derive(Debug, Clone, Default)]
pub struct FakePlaylist {
    /// Whose: a Home id.
    pub person: String,
    pub rating_key: String,
    pub title: String,
    /// `video`, `audio`, `photo`.
    pub kind: String,
    pub content: Option<String>,
    pub items: Vec<String>,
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

/// A play in the server's history.
#[derive(Debug, Clone, Default)]
pub struct FakePlay {
    /// Plex's history id.
    pub id: i64,
    /// The server's account id: 1 for its owner, a plex.tv id otherwise.
    pub account: i64,
    pub rating_key: String,
    pub section: String,
    /// Seconds since 1970.
    pub viewed_at: i64,
    /// One of the server's devices: 1 is the Living Room TV, 2 a phone.
    pub device: i64,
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
    collections: Vec<FakeCollection>,
    /// By library: its managed hubs, as Plex gives them.
    hubs: Vec<(String, Value)>,
    playlists: Vec<FakePlaylist>,
    /// DVR rules, as Plex gives them.
    subscriptions: Vec<Value>,
    /// Pictures by path.
    pictures: BTreeMap<String, Vec<u8>>,
    /// Home users' avatars Plex sends elsewhere, by uuid: where to.
    avatar_redirects: BTreeMap<String, String>,
    /// Home users' avatars Plex won't give, by uuid: how it answers.
    avatar_answers: BTreeMap<String, FakeAvatar>,
    /// The newest plays forgotten once the next page of history is given.
    forget_plays: usize,
    /// Libraries whose titles, and libraries whose collections (or
    /// collections and playlists whose titles), Plex won't give (a 403), by
    /// key.
    refused_sections: Vec<String>,
    refused_collections: Vec<String>,
    /// Items Plex fails to give whole, by key ([`FakePlex::break_item`]).
    broken_items: Vec<String>,
    metadata_busy: bool,
    /// Items answered as busy ([`FakePlex::busy_item`]).
    busy_items: Vec<String>,
    /// Whether several items at once are a bad gateway's 502.
    batches_refused: bool,
    plays: Vec<FakePlay>,
    /// Home users' filters for movies and TV, by id, as Plex writes them.
    filters: BTreeMap<String, (String, String)>,
    /// Each request's method and path (never its headers).
    requests: Vec<String>,
}

/// How a Home user's avatar is given instead of a picture.
#[derive(Debug, Clone)]
pub enum FakeAvatar {
    /// Answered with this status.
    Status(u16),
    /// Plex says the picture is at this address.
    At(String),
}

struct Inner {
    addr: SocketAddr,
    store: Mutex<Store>,
    /// Who allowed the PIN on plex.tv's page, by their Home id.
    allowed: Mutex<Option<&'static str>>,
    /// Whose the server is, by their Home id.
    owner: Mutex<&'static str>,
    /// While set, plex.tv doesn't list an account's servers.
    lists_down: AtomicBool,
    /// Whether Plex refuses every token.
    tokens_refused: AtomicBool,
    /// Whether the server has other tokens than it had.
    tokens_changed: AtomicBool,
    /// The path whose answers wait ([`FakePlex::hold_path`]).
    path_held: tokio::sync::watch::Sender<Option<String>>,
    /// How many have asked for it while held.
    path_waiting: AtomicU32,
    /// Whether Alex's own Plex profile has a PIN.
    owner_protected: AtomicBool,
    /// Whether the server answers.
    down: AtomicBool,
    /// Whether it refuses its history (a 403).
    history_refused: AtomicBool,
    /// Whether its history ignores `viewedAt<`, as an older Plex might.
    history_unbounded: AtomicBool,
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
                allowed: Mutex::new(None),
                owner: Mutex::new("1"),
                lists_down: AtomicBool::new(false),
                tokens_refused: AtomicBool::new(false),
                tokens_changed: AtomicBool::new(false),
                path_held: tokio::sync::watch::Sender::new(None),
                path_waiting: AtomicU32::new(0),
                owner_protected: AtomicBool::new(false),
                down: AtomicBool::new(false),
                history_refused: AtomicBool::new(false),
                history_unbounded: AtomicBool::new(false),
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
        self.allow_as("1");
    }

    /// As [`FakePlex::allow`], signed in there as `person`, a Home id. Only
    /// "1" owns the server: it's shared with the others.
    pub fn allow_as(&self, person: &'static str) {
        *self.inner.allowed.lock().unwrap() = Some(person);
    }

    /// Gives the server to `person`, a Home id: it's shared with "1" then.
    pub fn give_server_to(&self, person: &'static str) {
        *self.inner.owner.lock().unwrap() = person;
    }

    /// While `refused`, Plex refuses every sign-in's token, as one signed
    /// out on its site (a 401).
    pub fn set_tokens_refused(&self, refused: bool) {
        self.inner.tokens_refused.store(refused, Ordering::SeqCst);
    }

    /// While `down`, plex.tv doesn't say which servers an account has.
    pub fn set_lists_down(&self, down: bool) {
        self.inner.lists_down.store(down, Ordering::SeqCst);
    }

    /// Gives the server other tokens: it refuses those plex.tv gave before.
    pub fn change_server_tokens(&self) {
        self.inner.tokens_changed.store(true, Ordering::SeqCst);
    }

    /// Holds the answers to what's asked at `path` (as in `library/sections`,
    /// no slash before) until let go (`None`), so a test says when a move,
    /// or a check of a PIN, gets its answer.
    pub fn hold_path(&self, path: Option<&str>) {
        self.inner.path_waiting.store(0, Ordering::SeqCst);
        self.inner.path_held.send_replace(path.map(str::to_owned));
    }

    /// How many asked for the path held, since it was.
    pub fn path_waiting(&self) -> u32 {
        self.inner.path_waiting.load(Ordering::SeqCst)
    }

    /// Gives Alex's own Plex profile a PIN (Plex's `protected`).
    pub fn protect_owner(&self) {
        self.inner.owner_protected.store(true, Ordering::SeqCst);
    }

    /// Has Plex answer a Home user's avatar so rather than with a picture.
    pub fn answer_avatar(&self, uuid: &str, answer: FakeAvatar) {
        self.inner.store.lock().unwrap().avatar_answers.insert(uuid.to_owned(), answer);
    }

    /// Has Plex give a Home user's avatar as a picture again.
    pub fn give_avatar(&self, uuid: &str) {
        self.inner.store.lock().unwrap().avatar_answers.remove(uuid);
    }

    /// Forgets the `n` newest plays once the next page of history is
    /// given, as plays deleted on Plex while it's read.
    pub fn forget_plays_after_a_page(&self, n: usize) {
        self.inner.store.lock().unwrap().forget_plays = n;
    }

    /// Has Plex refuse a library's titles (a 403), as to a token it
    /// takes for the rest.
    pub fn refuse_section(&self, key: &str) {
        self.inner.store.lock().unwrap().refused_sections.push(key.to_owned());
    }

    /// Has Plex refuse a library's collections, or one collection's or
    /// playlist's titles, by key (a 403).
    pub fn refuse_collections(&self, key: &str) {
        self.inner.store.lock().unwrap().refused_collections.push(key.to_owned());
    }

    /// Has Plex fail to give an item whole (a 500), by rating key, alone
    /// or with others: as a damaged item might.
    pub fn break_item(&self, key: &str) {
        self.inner.store.lock().unwrap().broken_items.push(key.to_owned());
    }

    /// The item `key` is answered as busy (503), until
    /// [`Self::free_items`].
    pub fn busy_item(&self, key: &str) {
        self.inner.store.lock().unwrap().busy_items.push(key.to_owned());
    }

    /// No item is answered as busy any more.
    pub fn free_items(&self) {
        self.inner.store.lock().unwrap().busy_items.clear();
    }

    /// Items asked for several at once answer 502, as a proxy that gives up
    /// on a slow Plex does; one at a time, they're given.
    pub fn refuse_batches(&self) {
        self.inner.store.lock().unwrap().batches_refused = true;
    }

    /// Only metadata is busy. The server still answers its identity.
    pub fn set_metadata_busy(&self, busy: bool) {
        self.inner.store.lock().unwrap().metadata_busy = busy;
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

    pub fn add_collection(&self, collection: FakeCollection) {
        self.inner.store.lock().unwrap().collections.push(collection);
    }

    /// Changes the collection `key`, as an edit on Plex does.
    pub fn change_collection(&self, key: &str, change: impl FnOnce(&mut FakeCollection)) {
        change(self.inner.store.lock().unwrap().collections.iter_mut().find(|c| c.rating_key == key).unwrap());
    }

    /// A library's managed hub (`identifier`, `promotedToRecommended`…).
    pub fn add_hub(&self, section: &str, hub: Value) {
        self.inner.store.lock().unwrap().hubs.push((section.to_owned(), hub));
    }

    pub fn add_playlist(&self, playlist: FakePlaylist) {
        self.inner.store.lock().unwrap().playlists.push(playlist);
    }

    /// Changes a playlist, as its person does on Plex.
    pub fn change_playlist(&self, key: &str, change: impl FnOnce(&mut FakePlaylist)) {
        change(self.inner.store.lock().unwrap().playlists.iter_mut().find(|p| p.rating_key == key).unwrap());
    }

    /// A DVR rule, as Plex's `MediaSubscription`.
    pub fn add_subscription(&self, rule: Value) {
        self.inner.store.lock().unwrap().subscriptions.push(rule);
    }

    /// A picture at `path` (`/library/metadata/1/thumb/2`).
    pub fn add_picture(&self, path: &str, bytes: Vec<u8>) {
        self.inner.store.lock().unwrap().pictures.insert(path.to_owned(), bytes);
    }

    /// Sends a Home user's avatar (`/users/<uuid>/avatar`) on to `path`,
    /// as plex.tv does to its initial-only picture (`/avatars/…`), until
    /// they have a picture of their own.
    pub fn redirect_avatar(&self, uuid: &str, path: &str) {
        self.inner.store.lock().unwrap().avatar_redirects.insert(uuid.to_owned(), path.to_owned());
    }

    /// Sets a Home user's filters for movies and TV, as Plex writes them
    /// (`contentRating=G%2CPG`).
    pub fn set_filters(&self, person: &str, movies: &str, television: &str) {
        let mut store = self.inner.store.lock().unwrap();
        store.filters.insert(person.to_owned(), (movies.to_owned(), television.to_owned()));
    }

    /// Has the server refuse its history, as a 403.
    pub fn refuse_history(&self) {
        self.inner.history_refused.store(true, Ordering::SeqCst);
    }

    /// Has the server's history ignore `viewedAt<`.
    pub fn ignore_viewed_before(&self) {
        self.inner.history_unbounded.store(true, Ordering::SeqCst);
    }

    /// A play in the server's history.
    pub fn add_play(&self, play: FakePlay) {
        self.inner.store.lock().unwrap().plays.push(play);
    }

    /// Changes a title's `extra`, as an edit on Plex does.
    pub fn set_extra(&self, rating_key: &str, extra: Value) {
        let mut store = self.inner.store.lock().unwrap();
        if let Some(t) = store.titles.iter_mut().find(|t| t.rating_key == rating_key) {
            t.extra = extra;
        }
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
fn whose(headers: &HeaderMap, changed: bool) -> Option<(String, bool)> {
    let token = headers.get("X-Plex-Token")?.to_str().ok()?;
    if let Some(id) = token.strip_prefix("tv-") {
        return HOME.iter().any(|h| h.0 == id).then(|| (id.to_owned(), false));
    }
    let id = token.strip_prefix(if changed { "new-" } else { "srv-" })?;
    HOME.iter().any(|h| h.0 == id).then(|| (id.to_owned(), true))
}

async fn answer(Shared(fake): Shared<FakePlex>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let path = uri.path().trim_start_matches('/').to_owned();
    let query: BTreeMap<String, String> =
        uri.query().map(|q| url::form_urlencoded::parse(q.as_bytes()).into_owned().collect()).unwrap_or_default();
    let raw_query = uri.query().unwrap_or("").to_owned();
    fake.inner.store.lock().unwrap().requests.push(format!("{method} /{path}?{raw_query}"));
    let mut held = fake.inner.path_held.subscribe();
    if held.borrow().as_deref() == Some(path.as_str()) {
        fake.inner.path_waiting.fetch_add(1, Ordering::SeqCst);
        let _ = held.wait_for(|held| held.as_deref() != Some(path.as_str())).await;
    }
    let changed = fake.inner.tokens_changed.load(Ordering::SeqCst);
    let who = whose(&headers, changed).filter(|_| !fake.inner.tokens_refused.load(Ordering::SeqCst));
    let parts: Vec<&str> = path.split('/').collect();
    match (method.clone(), parts.as_slice()) {
        // plex.tv ----------------------------------------------------------------
        (Method::POST, ["api", "v2", "pins"]) => {
            let id = fake.inner.pins.fetch_add(1, Ordering::SeqCst) + 1;
            json_answer(json!({ "id": id, "code": format!("code{id}"), "authToken": null }))
        }
        (Method::GET, ["api", "v2", "pins", id]) => {
            let token = fake.inner.allowed.lock().unwrap().map(|by| format!("tv-{by}"));
            json_answer(json!({ "id": id.parse::<u32>().unwrap_or(0), "code": "code", "authToken": token }))
        }
        (Method::GET, ["api", "v2", "user"]) => match who {
            Some((id, false)) => {
                let h = HOME.iter().find(|h| h.0 == id).unwrap();
                let thumb = format!("/users/{}/avatar", h.1);
                let store = fake.inner.store.lock().unwrap();
                let thumb = match store.avatar_answers.get(h.1) {
                    Some(FakeAvatar::At(address)) => Some(address.clone()),
                    answer => (answer.is_some()
                        || store.pictures.contains_key(&thumb)
                        || store.avatar_redirects.contains_key(h.1))
                    .then(|| format!("{}{}", fake.url(), &thumb[1..])),
                };
                json_answer(
                    json!({ "id": id.parse::<i64>().unwrap(), "uuid": h.1, "username": h.3, "title": h.2, "thumb": thumb }),
                )
            }
            _ => status(StatusCode::UNAUTHORIZED),
        },
        (Method::GET, ["api", "v2", "resources"]) if fake.inner.lists_down.load(Ordering::SeqCst) => {
            status(StatusCode::SERVICE_UNAVAILABLE)
        }
        (Method::GET, ["api", "v2", "resources"]) => match who {
            Some((id, false)) => json_answer(json!([
                {
                    "name": "Living room", "productVersion": "1.41.0", "clientIdentifier": MACHINE,
                    "provides": "server", "owned": id == *fake.inner.owner.lock().unwrap(), "accessToken": format!("{}-{id}", if changed { "new" } else { "srv" }),
                    "connections": [{ "uri": fake.url().as_str().trim_end_matches('/'), "local": true, "relay": false }],
                },
                { "name": "Phone", "clientIdentifier": "a-phone", "provides": "player", "owned": true, "connections": [] },
            ])),
            _ => status(StatusCode::UNAUTHORIZED),
        },
        (Method::GET, ["api", "v2", "home", "users"]) => match who {
            Some((id, false)) if id == "1" => {
                let store = fake.inner.store.lock().unwrap();
                let users: Vec<Value> = HOME
                    .iter()
                    .map(|h| {
                        let path = format!("/users/{}/avatar", h.1);
                        let thumb = match store.avatar_answers.get(h.1) {
                            Some(FakeAvatar::At(address)) => Some(address.clone()),
                            answer => (answer.is_some()
                                || store.pictures.contains_key(&path)
                                || store.avatar_redirects.contains_key(h.1))
                            .then_some(path),
                        };
                        let thumb = thumb.filter(|_| h.0 != "1");
                        let protected = if h.0 == "1" { fake.inner.owner_protected.load(Ordering::SeqCst) } else { h.5 };
                        json!({
                            "id": h.0.parse::<i64>().unwrap(), "uuid": h.1, "title": h.2, "username": h.3,
                            "admin": h.0 == "1", "guest": false, "restricted": h.4,
                            "restrictionProfile": if h.4 { "little_kid" } else { "" }, "protected": protected, "thumb": thumb,
                        })
                    })
                    .collect();
                json_answer(json!({ "users": users }))
            }
            // Only the Home's own administrator may list it.
            Some((_, false)) => status(StatusCode::FORBIDDEN),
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
        (Method::GET, ["users", uuid, "avatar"]) => {
            if !matches!(&who, Some((id, false)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            let (picture, redirect, answer) = {
                let store = fake.inner.store.lock().unwrap();
                (
                    store.pictures.get(&format!("/users/{uuid}/avatar")).cloned(),
                    store.avatar_redirects.get(*uuid).cloned(),
                    store.avatar_answers.get(*uuid).cloned(),
                )
            };
            if let Some(FakeAvatar::Status(code)) = answer {
                return status(StatusCode::from_u16(code).unwrap());
            }
            if let (None, Some(to)) = (&picture, redirect) {
                return (StatusCode::FOUND, [(header::LOCATION, format!("{}{}", fake.url(), &to[1..]))])
                    .into_response();
            }
            match picture {
                Some(bytes) => ([(header::CONTENT_TYPE, "image/png")], bytes).into_response(),
                None => status(StatusCode::NOT_FOUND),
            }
        }
        (Method::GET, ["api", "users"]) => {
            if !matches!(&who, Some((id, false)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            let filters = |person: &str, movies: &str| {
                let store = fake.inner.store.lock().unwrap();
                let (movies, television) =
                    store.filters.get(person).cloned().unwrap_or_else(|| (movies.to_owned(), String::new()));
                let escaped = |f: &str| f.replace('&', "&amp;").replace('"', "&quot;");
                format!(r#"filterMovies="{}" filterTelevision="{}""#, escaped(&movies), escaped(&television))
            };
            let (robin, sam) = (filters("2", "label!=Horror"), filters("3", ""));
            xml_answer(format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<MediaContainer friendlyName="myPlex" identifier="com.plexapp.plugins.myplex" size="3">
  <User id="2" title="Robin" username="" home="1" restricted="1" {robin} filterMusic="">
    <Server id="9" serverId="9" machineIdentifier="{MACHINE}" name="Living room" allLibraries="1" owned="1"/>
  </User>
  <User id="3" title="Sam" username="sam" home="1" restricted="0" {sam} filterMusic="">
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
            if fake.inner.store.lock().unwrap().refused_sections.iter().any(|k| k == key) {
                return status(StatusCode::FORBIDDEN);
            }
            let markers = query.get("includeMarkers").is_some_and(|v| v == "1");
            let label = query.get("label").cloned();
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
                        && (!query.contains_key("userRating>>") || state.rating.is_some_and(|r| r > 0.0))
                        && label.as_ref().is_none_or(|l| has_tag(t, "Label", l));
                    keep.then(|| item(&store, t, state, markers, false))
                })
                .collect();
            let total = all.len();
            let page: Vec<Value> = all.into_iter().skip(start).take(size).collect();
            json_answer(json!({ "MediaContainer": { "size": page.len(), "totalSize": total, "Metadata": page } }))
        }
        (Method::GET, ["library", "sections", key, "collections"]) => {
            let Some((_, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let store = fake.inner.store.lock().unwrap();
            if store.refused_collections.iter().any(|k| k == key) {
                return status(StatusCode::FORBIDDEN);
            }
            let all: Vec<Value> = store
                .collections
                .iter()
                .filter(|c| c.section == *key)
                .map(|c| {
                    let mut value = json!({
                        "ratingKey": c.rating_key, "type": "collection", "title": c.title,
                        "smart": if c.content.is_some() { "1" } else { "0" }, "childCount": c.items.len(),
                    });
                    if let Some(content) = &c.content {
                        value["content"] = json!(content);
                    }
                    merge(&mut value, &c.extra, true);
                    locks_left_out(&mut value);
                    value
                })
                .collect();
            paged(&headers, all)
        }
        (Method::GET, ["library", "sections", key, field]) => {
            let Some((_, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let kind: u8 = query.get("type").and_then(|t| t.parse().ok()).unwrap_or(1);
            let name = match *field {
                "actor" => "Role".to_owned(),
                f => f[..1].to_uppercase() + &f[1..],
            };
            let store = fake.inner.store.lock().unwrap();
            let mut tags: BTreeMap<String, String> = BTreeMap::new();
            for t in store.titles.iter().filter(|t| t.section == *key && t.kind == kind) {
                for tag in t.extra.get(&name).and_then(Value::as_array).into_iter().flatten() {
                    if let (Some(id), Some(title)) = (tag.get("id"), tag.get("tag").and_then(Value::as_str)) {
                        tags.insert(id.to_string().trim_matches('"').to_owned(), title.to_owned());
                    }
                }
            }
            let directory: Vec<Value> =
                tags.into_iter().map(|(key, title)| json!({ "key": key, "title": title })).collect();
            json_answer(json!({ "MediaContainer": { "size": directory.len(), "Directory": directory } }))
        }
        (Method::GET, ["library", "collections", key, "children"]) => {
            let Some((person, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let store = fake.inner.store.lock().unwrap();
            if store.refused_collections.iter().any(|k| k == key) {
                return status(StatusCode::FORBIDDEN);
            }
            let Some(collection) = store.collections.iter().find(|c| c.rating_key == *key) else {
                return status(StatusCode::NOT_FOUND);
            };
            let all = listed(&store, &collection.items, &person, false);
            paged(&headers, all)
        }
        // One item whole, or several (`1,2,3`): titles and collections,
        // with the fields Plex locks; those gone are left out.
        (Method::GET, ["library", "metadata", keys]) => {
            let Some((person, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let store = fake.inner.store.lock().unwrap();
            if store.metadata_busy {
                return status(StatusCode::SERVICE_UNAVAILABLE);
            }
            let keys: Vec<String> = keys.split(',').map(str::to_owned).collect();
            if keys.iter().any(|k| store.busy_items.contains(k)) {
                return status(StatusCode::SERVICE_UNAVAILABLE);
            }
            if keys.len() > 1 && store.batches_refused {
                return status(StatusCode::BAD_GATEWAY);
            }
            if keys.iter().any(|k| store.broken_items.contains(k)) {
                return status(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let mut all = listed(&store, &keys, &person, true);
            for key in &keys {
                if let Some(c) = store.collections.iter().find(|c| c.rating_key == *key) {
                    let mut value = json!({ "ratingKey": c.rating_key, "type": "collection", "title": c.title });
                    merge(&mut value, &c.extra, true);
                    all.push(value);
                }
            }
            if all.is_empty() {
                return status(StatusCode::NOT_FOUND);
            }
            json_answer(json!({ "MediaContainer": { "size": all.len(), "Metadata": all } }))
        }
        (Method::GET, ["hubs", "sections", key, "manage"]) => {
            let Some((_, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let store = fake.inner.store.lock().unwrap();
            let hubs: Vec<Value> = store.hubs.iter().filter(|(s, _)| s == key).map(|(_, h)| h.clone()).collect();
            json_answer(json!({ "MediaContainer": { "size": hubs.len(), "Hub": hubs } }))
        }
        (Method::GET, ["playlists"]) => {
            let Some((person, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let kind = query.get("playlistType").cloned();
            let store = fake.inner.store.lock().unwrap();
            let all: Vec<Value> = store
                .playlists
                .iter()
                .filter(|p| p.person == person && kind.as_ref().is_none_or(|k| *k == p.kind))
                .map(|p| {
                    let mut value = json!({
                        "ratingKey": p.rating_key, "type": "playlist", "title": p.title, "playlistType": p.kind,
                        "smart": p.content.is_some(), "leafCount": p.items.len(),
                    });
                    if let Some(content) = &p.content {
                        value["content"] = json!(content);
                    }
                    value
                })
                .collect();
            paged(&headers, all)
        }
        (Method::GET, ["playlists", key, "items"]) => {
            let Some((person, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let store = fake.inner.store.lock().unwrap();
            if store.refused_collections.iter().any(|k| k == key) {
                return status(StatusCode::FORBIDDEN);
            }
            let Some(playlist) = store.playlists.iter().find(|p| p.rating_key == *key && p.person == person) else {
                return status(StatusCode::NOT_FOUND);
            };
            let all = listed(&store, &playlist.items, &person, false);
            paged(&headers, all)
        }
        (Method::GET, ["status", "sessions", "history", "all"]) => {
            if !matches!(&who, Some((id, true)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            if fake.inner.history_refused.load(Ordering::SeqCst) {
                return status(StatusCode::FORBIDDEN);
            }
            let account: Option<i64> = query.get("accountID").and_then(|a| a.parse().ok());
            let after: Option<i64> = query.get("viewedAt>").and_then(|a| a.parse().ok());
            let before: Option<i64> = query
                .get("viewedAt<")
                .and_then(|a| a.parse().ok())
                .filter(|_| !fake.inner.history_unbounded.load(Ordering::SeqCst));
            let mut plays = {
                let mut store = fake.inner.store.lock().unwrap();
                let plays = store.plays.clone();
                // Deleted on Plex just after this page is given.
                let forget = std::mem::take(&mut store.forget_plays);
                if forget > 0 {
                    store.plays.sort_by_key(|p| std::cmp::Reverse(p.viewed_at));
                    let forget = forget.min(store.plays.len());
                    store.plays.drain(..forget);
                }
                plays
            };
            plays.retain(|p| {
                account.is_none_or(|a| p.account == a)
                    && after.is_none_or(|a| p.viewed_at > a)
                    && before.is_none_or(|b| p.viewed_at <= b)
            });
            plays.sort_by_key(|p| (std::cmp::Reverse(p.viewed_at), p.id));
            let all: Vec<Value> = plays
                .iter()
                .map(|p| {
                    json!({
                        "historyKey": format!("/status/sessions/history/{}", p.id), "ratingKey": p.rating_key,
                        "key": format!("/library/metadata/{}", p.rating_key), "librarySectionID": p.section,
                        "viewedAt": p.viewed_at, "accountID": p.account, "deviceID": p.device,
                    })
                })
                .collect();
            paged(&headers, all)
        }
        (Method::GET, ["devices"]) => {
            if !matches!(&who, Some((id, true)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            json_answer(json!({ "MediaContainer": { "size": 2, "Device": [
                { "id": 1, "name": "Living Room TV", "platform": "Roku", "clientIdentifier": "roku-1" },
                { "id": 2, "name": "", "platform": "iOS", "clientIdentifier": "phone-1" },
            ] } }))
        }
        (Method::GET, ["media", "subscriptions"]) => {
            if !matches!(&who, Some((id, true)) if id == "1") {
                return status(StatusCode::UNAUTHORIZED);
            }
            let rules = fake.inner.store.lock().unwrap().subscriptions.clone();
            json_answer(json!({ "MediaContainer": { "size": rules.len(), "MediaSubscription": rules } }))
        }
        (Method::GET, _) => {
            let Some((_, true)) = who else { return status(StatusCode::UNAUTHORIZED) };
            let picture = fake.inner.store.lock().unwrap().pictures.get(&format!("/{path}")).cloned();
            match picture {
                Some(bytes) => ([(header::CONTENT_TYPE, "image/png")], bytes).into_response(),
                None => status(StatusCode::NOT_FOUND),
            }
        }
        _ => status(StatusCode::NOT_FOUND),
    }
}

/// A listing's page, as the request's container headers ask.
fn paged(headers: &HeaderMap, all: Vec<Value>) -> Response {
    let start: usize = headers.get("X-Plex-Container-Start").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
    let size: usize =
        headers.get("X-Plex-Container-Size").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(usize::MAX);
    let total = all.len();
    let page: Vec<Value> = all.into_iter().skip(start).take(size).collect();
    json_answer(json!({ "MediaContainer": { "size": page.len(), "totalSize": total, "Metadata": page } }))
}

/// Titles by rating key, in that order, as `person` sees them: `whole`
/// with the fields Plex locks, as `/library/metadata` gives them.
fn listed(store: &Store, keys: &[String], person: &str, whole: bool) -> Vec<Value> {
    let none = BTreeMap::new();
    let states = store.states.get(person).unwrap_or(&none);
    keys.iter()
        .filter_map(|k| store.titles.iter().find(|t| t.rating_key == *k))
        .map(|t| item(store, t, states.get(&t.rating_key).copied().unwrap_or_default(), true, whole))
        .collect()
}

/// A listing's item, as Plex lists it: without the fields Plex locks.
fn locks_left_out(value: &mut Value) {
    if let Some(map) = value.as_object_mut() {
        map.remove("Field");
    }
}

/// Whether a title carries the tag of `field` with Plex's id `id`.
fn has_tag(t: &FakeTitle, field: &str, id: &str) -> bool {
    t.extra
        .get(field)
        .and_then(Value::as_array)
        .is_some_and(|tags| tags.iter().any(|tag| tag.get("id").is_some_and(|v| v.to_string().trim_matches('"') == id)))
}

/// Merges `extra`'s fields into `value`, `Marker` only where asked for.
fn merge(value: &mut Value, extra: &Value, markers: bool) {
    let (Some(map), Some(extra)) = (value.as_object_mut(), extra.as_object()) else { return };
    for (k, v) in extra {
        if k != "Marker" || markers {
            map.insert(k.clone(), v.clone());
        }
    }
}

fn item(store: &Store, t: &FakeTitle, state: FakeState, markers: bool, whole: bool) -> Value {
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
        "type": match t.kind { 1 => "movie", 2 => "show", 3 => "season", 4 => "episode", _ => "track" },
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
    if let Some(parent) = &t.parent {
        map.insert("parentRatingKey".to_owned(), json!(parent));
    }
    merge(&mut value, &t.extra, markers);
    if !whole {
        locks_left_out(&mut value);
    }
    value
}
