//! A local server standing in for Radarr or Sonarr, for tests: outside
//! services are never called in CI
//! ([practices.md](../../../specs/practices.md#testing)). It answers the
//! parts of the v3 API the integrations use, in their shape, under any URL
//! base, and refuses any other key than its own:
//!
//! - both: `system/status`, `config/naming`, `rootfolder`, `qualityprofile`, `health`,
//!   `queue`, `history` (by page, newest first), `command`
//!   (listing, by id and queuing);
//! - Radarr: `movie` (listing, by `tmdbId`, by id, adding, taking out),
//!   `movie/lookup/tmdb`, `movie/editor`;
//! - Sonarr: `series` (listing, by `tvdbId`, by id, adding, changing,
//!   taking out), `series/lookup` (`tvdb:` and `tmdb:` terms), `episode`
//!   by series, `episode/monitor`, and, as Sonarr 3, `languageprofile`.
//!
//! Adding and changing a series monitors its episodes as Sonarr does: by
//! `addOptions.monitor` (`all`, `future`, `none`, or, with none, the
//! seasons' own flags) when added, and a
//! season's episodes with the season when its monitoring changes.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test server")]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use url::Url;

use crate::App;

/// A movie Radarr can look up.
#[derive(Debug, Clone)]
pub struct FakeMovie {
    pub tmdb: u64,
    pub imdb: &'static str,
    pub title: &'static str,
    pub year: i32,
}

/// A series Sonarr can look up: its seasons, each its episodes' air times
/// (milliseconds since 1970; `None` for one with no date yet).
#[derive(Debug, Clone)]
pub struct FakeSeries {
    pub tvdb: u64,
    pub tmdb: u64,
    pub title: &'static str,
    pub year: i32,
    pub seasons: Vec<(u32, Vec<Option<i64>>)>,
}

struct State {
    app: App,
    version: String,
    key: String,
    now: i64,
    down: Option<StatusCode>,
    garbled: bool,
    nameless: bool,
    /// The name its status gives in place of its own.
    named: Option<String>,
    unread: bool,
    /// How many changes it answers with a status yet.
    refusing: (usize, StatusCode),
    /// A call it answers with a status alone: which, how many of it go
    /// through first, and what the next gets.
    refused: Option<(&'static str, usize, StatusCode)>,
    /// Files deleted outside it, that it hasn't noticed: a movie's, or a
    /// series's episode.
    deleted: Vec<(i64, Option<(u32, u32)>)>,
    /// It stops monitoring what it finds deleted.
    unmonitors: bool,
    root_folders: Vec<String>,
    unreachable: Vec<String>,
    profiles: Vec<(i64, String)>,
    health: Vec<&'static str>,
    known_movies: Vec<FakeMovie>,
    known_series: Vec<FakeSeries>,
    movies: Vec<Value>,
    series: Vec<Value>,
    episodes: Vec<Value>,
    queue: Vec<Value>,
    history: Vec<Value>,
    commands: Vec<Value>,
    next_id: i64,
    requests: Vec<String>,
    /// The next call it doesn't answer yet.
    held: Option<(&'static str, Arc<Gate>)>,
}

#[derive(Default)]
struct Gate {
    reached: Notify,
    released: Notify,
}

/// A call held ([`FakeServarr::hold`]); released when dropped.
pub struct Held(Arc<Gate>);

impl Held {
    /// Waits until the call has come.
    pub async fn reached(&self) {
        self.0.reached.notified().await;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.released.notify_one();
    }
}

/// The fake service; it stops when dropped (with the test's runtime).
pub struct FakeServarr {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
}

impl FakeServarr {
    /// Radarr 5, at `now` (milliseconds since 1970), knowing `movies`.
    pub async fn radarr(key: &str, now: i64, movies: Vec<FakeMovie>) -> Self {
        let fake = Self::start(App::Radarr, "5.14.0.9383", key, now).await;
        fake.state.lock().unwrap().known_movies = movies;
        fake
    }

    /// Sonarr 4, at `now`, knowing `series`.
    pub async fn sonarr(key: &str, now: i64, series: Vec<FakeSeries>) -> Self {
        let fake = Self::start(App::Sonarr, "4.0.11.2680", key, now).await;
        fake.state.lock().unwrap().known_series = series;
        fake
    }

    async fn start(app: App, version: &str, key: &str, now: i64) -> Self {
        let state = Arc::new(Mutex::new(State {
            app,
            version: version.to_owned(),
            key: key.to_owned(),
            now,
            down: None,
            garbled: false,
            nameless: false,
            named: None,
            unread: false,
            refusing: (0, StatusCode::OK),
            refused: None,
            deleted: Vec::new(),
            unmonitors: false,
            unreachable: Vec::new(),
            root_folders: vec!["/media/one".into(), "/media/two".into()],
            profiles: vec![(1, "Any".into()), (4, "HD-1080p".into())],
            health: Vec::new(),
            known_movies: Vec::new(),
            known_series: Vec::new(),
            movies: Vec::new(),
            series: Vec::new(),
            episodes: Vec::new(),
            queue: Vec::new(),
            history: Vec::new(),
            commands: Vec::new(),
            next_id: 1,
            requests: Vec::new(),
            held: None,
        }));
        let serving = state.clone();
        let router = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let state = serving.clone();
            async move {
                let gate = {
                    let mut state = state.lock().unwrap();
                    let path = uri.path().split_once("/api/v3/").map_or("", |(_, path)| path);
                    let call = format!("{method} /{path}");
                    state.held.take_if(|(held, _)| *held == call).map(|(_, gate)| gate)
                };
                if let Some(gate) = gate {
                    gate.reached.notify_one();
                    gate.released.notified().await;
                }
                answer(&state, &method, &uri, &headers, &body)
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        Self { addr, state }
    }

    /// Its address, under a URL base, as an owner would give it.
    pub fn address(&self) -> Url {
        Url::parse(&format!("http://{}/{}", self.addr, self.state.lock().unwrap().app.id())).unwrap()
    }

    /// From now on it answers as this version: `3.0.10.1567` is Sonarr 3,
    /// whose series take a language profile.
    pub fn set_version(&self, version: &str) {
        self.state.lock().unwrap().version = version.to_owned();
    }

    /// From now on its status leaves its name out, as early builds of v3
    /// did.
    pub fn set_nameless(&self, nameless: bool) {
        self.state.lock().unwrap().nameless = nameless;
    }

    /// From now on its status gives `name` as its name.
    pub fn set_name(&self, name: &str) {
        self.state.lock().unwrap().named = Some(name.to_owned());
    }

    /// While set, it lists no episodes, as Sonarr before it has read a
    /// show it just added.
    pub fn set_unread(&self, unread: bool) {
        self.state.lock().unwrap().unread = unread;
    }

    /// From now on every call fails, as a service that's down.
    pub fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down.then_some(StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// From now on every call answers `status`: a service that's busy (429,
    /// 503) or failing.
    pub fn set_failing(&self, status: u16) {
        self.state.lock().unwrap().down = Some(StatusCode::from_u16(status).unwrap());
    }

    /// While set, every call answers something that can't be read.
    pub fn set_garbled(&self, garbled: bool) {
        self.state.lock().unwrap().garbled = garbled;
    }

    /// From now on its health lists issues of these types (`error`,
    /// `warning`).
    pub fn set_health(&self, issues: Vec<&'static str>) {
        self.state.lock().unwrap().health = issues;
    }

    /// From now on it lists these root folders.
    pub fn set_root_folders(&self, folders: &[&str]) {
        self.state.lock().unwrap().root_folders = folders.iter().map(|f| (*f).to_owned()).collect();
    }

    /// From now on it says it can't reach these of its root folders.
    pub fn set_unreachable(&self, folders: &[&str]) {
        self.state.lock().unwrap().unreachable = folders.iter().map(|f| (*f).to_owned()).collect();
    }

    /// A download in its queue, as the service lists it.
    pub fn add_queued(&self, record: Value) {
        self.state.lock().unwrap().queue.push(record);
    }

    /// An event in its history, as the service lists it.
    pub fn add_history(&self, record: Value) {
        self.state.lock().unwrap().history.push(record);
    }

    /// The commands queued, as sent.
    pub fn commands(&self) -> Vec<Value> {
        self.state.lock().unwrap().commands.clone()
    }

    /// The movies it has.
    pub fn movies(&self) -> Vec<Value> {
        self.state.lock().unwrap().movies.clone()
    }

    /// The series it has.
    pub fn series(&self) -> Vec<Value> {
        self.state.lock().unwrap().series.clone()
    }

    /// A movie's file arrives.
    pub fn give_movie_file(&self, movie: i64) {
        let mut state = self.state.lock().unwrap();
        if let Some(found) = state.movies.iter_mut().find(|m| m["id"] == movie) {
            found["hasFile"] = json!(true);
        }
    }

    /// Takes everything out of its queue.
    pub fn clear_queue(&self) {
        self.state.lock().unwrap().queue.clear();
    }

    /// A movie's file is deleted outside it: it says it has the file until
    /// it has rescanned the movie.
    pub fn delete_movie_file(&self, movie: i64) {
        self.state.lock().unwrap().deleted.push((movie, None));
    }

    /// An episode's file is deleted outside it, as [`Self::delete_movie_file`].
    pub fn delete_episode_file(&self, series: i64, season: u32, number: u32) {
        self.state.lock().unwrap().deleted.push((series, Some((season, number))));
    }

    /// From now on it stops monitoring what it finds deleted, as it can be
    /// set to.
    pub fn stop_monitoring_deleted(&self) {
        self.state.lock().unwrap().unmonitors = true;
    }

    /// Marks every command it has done, its rescans having found what was
    /// deleted.
    pub fn finish_commands(&self) {
        let mut state = self.state.lock().unwrap();
        for at in 0..state.commands.len() {
            if state.commands[at]["status"] == "queued" {
                let body = state.commands[at]["body"].clone();
                state.rescanned(&body);
            }
            state.commands[at]["status"] = json!("completed");
        }
    }

    /// Every command it has fails, having done nothing.
    pub fn fail_commands(&self) {
        for command in &mut self.state.lock().unwrap().commands {
            command["status"] = json!("failed");
        }
    }

    /// Answers one `call` (`POST /command`) with `status` alone, once
    /// `after` more have been let through.
    pub fn refuse(&self, call: &'static str, after: usize, status: u16) {
        self.state.lock().unwrap().refused = Some((call, after, StatusCode::from_u16(status).unwrap()));
    }

    /// An episode is monitored no more, as when its file is deleted and it's
    /// set to stop then.
    pub fn stop_monitoring(&self, series: i64, season: u32, number: u32) {
        for episode in &mut self.state.lock().unwrap().episodes {
            if episode["seriesId"] == series && episode["seasonNumber"] == season && episode["episodeNumber"] == number
            {
                episode["monitored"] = json!(false);
            }
        }
    }

    /// It lists an episode no more, having read its show again.
    pub fn forget_episode(&self, series: i64, season: u32, number: u32) {
        self.state
            .lock()
            .unwrap()
            .episodes
            .retain(|e| e["seriesId"] != series || e["seasonNumber"] != season || e["episodeNumber"] != number);
    }

    /// Whether an episode is monitored.
    pub fn is_monitored(&self, series: i64, season: u32, number: u32) -> bool {
        self.state.lock().unwrap().episodes.iter().any(|e| {
            e["seriesId"] == series
                && e["seasonNumber"] == season
                && e["episodeNumber"] == number
                && e["monitored"] == true
        })
    }

    /// It has no file of an episode any more, and knows.
    pub fn stop_having(&self, series: i64, season: u32, number: u32) {
        for episode in &mut self.state.lock().unwrap().episodes {
            if episode["seriesId"] == series && episode["seasonNumber"] == season && episode["episodeNumber"] == number
            {
                episode["hasFile"] = json!(false);
            }
        }
    }

    /// An episode's file arrives.
    pub fn give_episode_file(&self, series: i64, season: u32, number: u32) {
        let mut state = self.state.lock().unwrap();
        if let Some(episode) = state
            .episodes
            .iter_mut()
            .find(|e| e["seriesId"] == series && e["seasonNumber"] == season && e["episodeNumber"] == number)
        {
            episode["hasFile"] = json!(true);
        }
    }

    /// Answers the next `changes` made to what it has with `status`: 400
    /// for one it refuses, 500 for one it fails at.
    pub fn refuse_changes(&self, changes: usize, status: u16) {
        self.state.lock().unwrap().refusing = (changes, StatusCode::from_u16(status).unwrap());
    }

    /// The next `call` (`POST /command`) isn't answered until what this
    /// returns is dropped: what a test does meanwhile happens at that very
    /// moment.
    pub fn hold(&self, call: &'static str) -> Held {
        let gate = Arc::new(Gate::default());
        self.state.lock().unwrap().held = Some((call, gate.clone()));
        Held(gate)
    }

    /// The calls it was sent, as `METHOD /path?query`, without the URL
    /// base.
    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().requests.clone()
    }
}

fn answer(state: &Mutex<State>, method: &Method, uri: &Uri, headers: &HeaderMap, body: &[u8]) -> Response {
    let mut state = state.lock().unwrap();
    let Some((_, path)) = uri.path().split_once("/api/v3/") else {
        return (StatusCode::NOT_FOUND, "").into_response();
    };
    let query: Vec<(String, String)> =
        url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()).into_owned().collect();
    let param = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let line = match uri.query() {
        Some(q) => format!("{method} /{path}?{q}"),
        None => format!("{method} /{path}"),
    };
    state.requests.push(line);
    if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(state.key.as_str()) {
        return (StatusCode::UNAUTHORIZED, "").into_response();
    }
    if let Some(status) = state.down {
        return (status, "").into_response();
    }
    if state.garbled {
        return (StatusCode::OK, [("content-type", "application/json")], "{not json").into_response();
    }
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let ok = |value: Value| (StatusCode::OK, axum::Json(value)).into_response();
    let missing = || (StatusCode::NOT_FOUND, axum::Json(json!({"message": "NotFound"}))).into_response();
    let refused = |what: &str| {
        (StatusCode::BAD_REQUEST, axum::Json(json!([{"propertyName": what, "errorMessage": "Invalid"}])))
            .into_response()
    };
    if *method == Method::PUT && state.refusing.0 > 0 {
        state.refusing.0 -= 1;
        return (state.refusing.1, axum::Json(json!([]))).into_response();
    }
    let call = format!("{method} /{path}");
    match &mut state.refused {
        Some((refused, after, _)) if *refused == call && *after > 0 => *after -= 1,
        Some((refused, _, status)) if *refused == call => {
            let status = *status;
            state.refused = None;
            return (status, "").into_response();
        }
        _ => {}
    }
    let app = state.app;
    match (method.as_str(), segments.as_slice()) {
        ("GET", ["system", "status"]) if state.nameless => ok(json!({"version": state.version})),
        ("GET", ["system", "status"]) => {
            ok(json!({"appName": state.named.as_deref().unwrap_or(app.name()), "version": state.version}))
        }
        ("GET", ["config", "naming"]) => ok(match app {
            App::Radarr => json!({"renameMovies": false, "standardMovieFormat": "{Movie Title} ({Release Year})"}),
            App::Sonarr => json!({"renameEpisodes": false, "standardEpisodeFormat": "{Series Title} - {episode}"}),
        }),
        ("GET", ["rootfolder"]) => ok(Value::Array(
            state
                .root_folders
                .iter()
                .enumerate()
                .map(|(i, path)| {
                    let accessible = !state.unreachable.contains(path);
                    json!({"id": i + 1, "path": path, "accessible": accessible, "freeSpace": 1_000_000_000})
                })
                .collect(),
        )),
        ("GET", ["qualityprofile"]) => {
            ok(Value::Array(state.profiles.iter().map(|(id, name)| json!({"id": id, "name": name})).collect()))
        }
        ("GET", ["languageprofile"]) if app == App::Sonarr && state.version.starts_with("3.") => {
            ok(json!([{"id": 1, "name": "English"}]))
        }
        ("GET", ["health"]) => ok(Value::Array(
            state.health.iter().map(|kind| json!({"source": "IndexerCheck", "type": kind, "message": "…"})).collect(),
        )),
        ("GET", ["queue"]) => {
            let records = state.queue.clone();
            ok(json!({"page": 1, "pageSize": records.len(), "totalRecords": records.len(), "records": records}))
        }
        ("GET", ["history"]) => {
            let page = param("page").and_then(|p| p.parse::<usize>().ok()).unwrap_or(1).max(1);
            let size = param("pageSize").and_then(|p| p.parse::<usize>().ok()).unwrap_or(10).max(1);
            let mut events = state.history.clone();
            events.sort_by_key(|e| std::cmp::Reverse(crate::millis(e["date"].as_str()).unwrap_or(0)));
            let total = events.len();
            let records: Vec<Value> = events.into_iter().skip((page - 1) * size).take(size).collect();
            ok(json!({"page": page, "pageSize": size, "totalRecords": total, "records": records}))
        }
        ("GET", ["command"]) => ok(Value::Array(state.commands.clone())),
        ("GET", ["command", id]) => match state.commands.iter().find(|c| c["id"].as_i64() == id.parse::<i64>().ok()) {
            Some(command) => ok(command.clone()),
            None => missing(),
        },
        ("POST", ["command"]) => {
            let id = state.take_id();
            let name = body["name"].clone();
            let command = json!({"id": id, "name": name, "status": "queued", "body": body});
            state.commands.push(command.clone());
            (StatusCode::CREATED, axum::Json(command)).into_response()
        }
        // Radarr.
        ("GET", ["movie"]) if app == App::Radarr => {
            let tmdb = param("tmdbId").and_then(|t| t.parse::<u64>().ok());
            ok(Value::Array(state.movies.iter().filter(|m| tmdb.is_none_or(|t| m["tmdbId"] == t)).cloned().collect()))
        }
        ("GET", ["movie", "lookup", "tmdb"]) if app == App::Radarr => {
            let tmdb = param("tmdbId").and_then(|t| t.parse::<u64>().ok());
            match state.known_movies.iter().find(|m| Some(m.tmdb) == tmdb) {
                Some(m) => ok(json!({"title": m.title, "year": m.year, "tmdbId": m.tmdb, "imdbId": m.imdb,
                    "images": [], "monitored": false, "hasFile": false})),
                None => missing(),
            }
        }
        ("GET", ["movie", id]) if app == App::Radarr => {
            match state.movies.iter().find(|m| m["id"].as_i64() == id.parse::<i64>().ok()) {
                Some(movie) => ok(movie.clone()),
                None => missing(),
            }
        }
        ("POST", ["movie"]) if app == App::Radarr => {
            if !state.profiles.iter().any(|(id, _)| body["qualityProfileId"] == *id) {
                return refused("QualityProfileId");
            }
            if !state.root_folders.iter().any(|f| body["rootFolderPath"] == f.as_str()) {
                return refused("RootFolderPath");
            }
            if state.movies.iter().any(|m| m["tmdbId"] == body["tmdbId"]) {
                return refused("TmdbId");
            }
            let id = state.take_id();
            let folder = body["rootFolderPath"].as_str().unwrap_or_default().to_owned();
            let mut movie = body.clone();
            movie["id"] = json!(id);
            movie["hasFile"] = json!(false);
            movie["path"] = json!(format!("{folder}/{} ({})", body["title"].as_str().unwrap_or(""), body["year"]));
            movie["added"] = json!("2026-12-17T10:00:00Z");
            if let Some(options) = movie.as_object_mut().and_then(|m| m.remove("addOptions"))
                && options["searchForMovie"] == true
            {
                let command_id = state.take_id();
                state.commands.push(json!({"id": command_id, "name": "MoviesSearch", "status": "queued",
                    "body": {"name": "MoviesSearch", "movieIds": [id]}}));
            }
            state.movies.push(movie.clone());
            (StatusCode::CREATED, axum::Json(movie)).into_response()
        }
        ("PUT", ["movie", "editor"]) if app == App::Radarr => {
            let ids: Vec<Value> = body["movieIds"].as_array().cloned().unwrap_or_default();
            for movie in state.movies.iter_mut().filter(|m| ids.contains(&m["id"])) {
                movie["monitored"] = body["monitored"].clone();
            }
            (StatusCode::ACCEPTED, axum::Json(json!([]))).into_response()
        }
        ("DELETE", ["movie", id]) if app == App::Radarr => {
            let before = state.movies.len();
            state.movies.retain(|m| m["id"].as_i64() != id.parse::<i64>().ok());
            if state.movies.len() == before { missing() } else { ok(json!({})) }
        }
        // Sonarr.
        ("GET", ["series"]) if app == App::Sonarr => {
            let tvdb = param("tvdbId").and_then(|t| t.parse::<u64>().ok());
            let found: Vec<Value> = state
                .series
                .iter()
                .filter(|s| tvdb.is_none_or(|t| s["tvdbId"] == t))
                .map(|s| state.with_statistics(s))
                .collect();
            ok(Value::Array(found))
        }
        ("GET", ["series", "lookup"]) if app == App::Sonarr => {
            let term = param("term").unwrap_or_default();
            let found = term.split_once(':').and_then(|(kind, id)| {
                let id = id.parse::<u64>().ok()?;
                state.known_series.iter().find(|s| match kind {
                    "tvdb" => s.tvdb == id,
                    "tmdb" => s.tmdb == id,
                    _ => false,
                })
            });
            ok(Value::Array(found.map(lookup_series).into_iter().collect()))
        }
        ("GET", ["series", id]) if app == App::Sonarr => {
            match state.series.iter().find(|s| s["id"].as_i64() == id.parse::<i64>().ok()) {
                Some(series) => ok(state.with_statistics(series)),
                None => missing(),
            }
        }
        ("POST", ["series"]) if app == App::Sonarr => {
            if !state.profiles.iter().any(|(id, _)| body["qualityProfileId"] == *id) {
                return refused("QualityProfileId");
            }
            if state.version.starts_with("3.") && body["languageProfileId"] != 1 {
                return refused("LanguageProfileId");
            }
            if !state.root_folders.iter().any(|f| body["rootFolderPath"] == f.as_str()) {
                return refused("RootFolderPath");
            }
            if state.series.iter().any(|s| s["tvdbId"] == body["tvdbId"]) {
                return refused("TvdbId");
            }
            let Some(known) = state.known_series.iter().find(|s| body["tvdbId"] == s.tvdb).cloned() else {
                return refused("TvdbId");
            };
            let id = state.take_id();
            let mut series = body.clone();
            let options = series.as_object_mut().and_then(|s| s.remove("addOptions")).unwrap_or(Value::Null);
            series["id"] = json!(id);
            series["path"] = json!(format!("{}/{}", body["rootFolderPath"].as_str().unwrap_or(""), known.title));
            series["added"] = json!("2026-12-17T10:00:00Z");
            let monitor = options["monitor"].as_str().unwrap_or_default().to_owned();
            let now = state.now;
            for (season, airs) in &known.seasons {
                for (n, airs) in airs.iter().enumerate() {
                    let episode_id = state.take_id();
                    let monitored = match monitor.as_str() {
                        "all" => *season > 0,
                        "future" => *season > 0 && airs.is_none_or(|a| a > now),
                        "none" => false,
                        _ => series["seasons"]
                            .as_array()
                            .and_then(|s| s.iter().find(|s| s["seasonNumber"] == *season))
                            .is_some_and(|s| s["monitored"] == true),
                    };
                    state.episodes.push(json!({
                        "id": episode_id, "seriesId": id, "seasonNumber": season, "episodeNumber": n + 1,
                        "airDateUtc": airs.map(|a| jiff::Timestamp::from_millisecond(a).unwrap().to_string()),
                        "hasFile": false, "monitored": monitored,
                    }));
                }
            }
            // Seasons follow their episodes, as Sonarr leaves them.
            let seasons: Vec<Value> = known
                .seasons
                .iter()
                .map(|(season, _)| {
                    let monitored = state
                        .episodes
                        .iter()
                        .any(|e| e["seriesId"] == id && e["seasonNumber"] == *season && e["monitored"] == true);
                    json!({"seasonNumber": season, "monitored": monitored})
                })
                .collect();
            series["seasons"] = Value::Array(seasons);
            if options["searchForMissingEpisodes"] == true {
                let command_id = state.take_id();
                state.commands.push(json!({"id": command_id, "name": "SeriesSearch", "status": "queued",
                    "body": {"name": "SeriesSearch", "seriesId": id}}));
            }
            state.series.push(series.clone());
            (StatusCode::CREATED, axum::Json(state.with_statistics(&series))).into_response()
        }
        ("PUT", ["series", id]) if app == App::Sonarr => {
            let Some(at) = state.series.iter().position(|s| s["id"].as_i64() == id.parse::<i64>().ok()) else {
                return missing();
            };
            let series_id = state.series[at]["id"].clone();
            let before = state.series[at]["seasons"].clone();
            for season in body["seasons"].as_array().cloned().unwrap_or_default() {
                let was = before
                    .as_array()
                    .and_then(|s| s.iter().find(|b| b["seasonNumber"] == season["seasonNumber"]))
                    .map(|b| b["monitored"].clone());
                if was.as_ref() != Some(&season["monitored"]) {
                    for episode in state
                        .episodes
                        .iter_mut()
                        .filter(|e| e["seriesId"] == series_id && e["seasonNumber"] == season["seasonNumber"])
                    {
                        episode["monitored"] = season["monitored"].clone();
                    }
                }
            }
            let mut series = body.clone();
            if let Some(map) = series.as_object_mut() {
                map.remove("statistics");
                for season in map.get_mut("seasons").and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(season) = season.as_object_mut() {
                        season.remove("statistics");
                    }
                }
            }
            state.series[at] = series.clone();
            (StatusCode::ACCEPTED, axum::Json(state.with_statistics(&series))).into_response()
        }
        ("GET", ["episode"]) if app == App::Sonarr && state.unread => ok(json!([])),
        ("GET", ["episode"]) if app == App::Sonarr => {
            let series = param("seriesId").and_then(|t| t.parse::<i64>().ok());
            ok(Value::Array(
                state.episodes.iter().filter(|e| series.is_some_and(|s| e["seriesId"] == s)).cloned().collect(),
            ))
        }
        ("PUT", ["episode", "monitor"]) if app == App::Sonarr => {
            let ids: Vec<Value> = body["episodeIds"].as_array().cloned().unwrap_or_default();
            for episode in state.episodes.iter_mut().filter(|e| ids.contains(&e["id"])) {
                episode["monitored"] = body["monitored"].clone();
            }
            (StatusCode::ACCEPTED, axum::Json(json!([]))).into_response()
        }
        ("DELETE", ["series", id]) if app == App::Sonarr => {
            let before = state.series.len();
            state.series.retain(|s| s["id"].as_i64() != id.parse::<i64>().ok());
            if state.series.len() == before {
                return missing();
            }
            state.episodes.retain(|e| e["seriesId"].as_i64() != id.parse::<i64>().ok());
            ok(json!({}))
        }
        _ => missing(),
    }
}

/// A series as Sonarr's look-up answers it: not added, so without an id.
fn lookup_series(series: &FakeSeries) -> Value {
    json!({
        "title": series.title, "year": series.year, "tvdbId": series.tvdb, "tmdbId": series.tmdb,
        "imdbId": "tt0000001", "images": [], "monitored": false,
        "seasons": series.seasons.iter().map(|(n, _)| json!({"seasonNumber": n, "monitored": false})).collect::<Vec<_>>(),
    })
}

impl State {
    fn take_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Notices what was deleted of the title a rescan is `body`'s.
    fn rescanned(&mut self, body: &Value) {
        let title = match body["name"].as_str() {
            Some("RescanMovie") => body["movieId"].as_i64(),
            Some("RescanSeries") => body["seriesId"].as_i64(),
            _ => None,
        };
        let Some(title) = title else { return };
        for (_, episode) in self.deleted.extract_if(.., |(of, _)| *of == title) {
            let had = match episode {
                None => self.movies.iter_mut().find(|m| m["id"] == title),
                Some((season, number)) => self
                    .episodes
                    .iter_mut()
                    .find(|e| e["seriesId"] == title && e["seasonNumber"] == season && e["episodeNumber"] == number),
            };
            if let Some(had) = had {
                had["hasFile"] = json!(false);
                if self.unmonitors {
                    had["monitored"] = json!(false);
                }
            }
        }
    }

    /// A series with its seasons' statistics, as Sonarr counts them: an
    /// episode counts when it's monitored and has aired, or has a file.
    fn with_statistics(&self, series: &Value) -> Value {
        let mut series = series.clone();
        let id = series["id"].clone();
        let mut total = (0, 0);
        for season in series["seasons"].as_array_mut().into_iter().flatten() {
            let episodes: Vec<&Value> = self
                .episodes
                .iter()
                .filter(|e| e["seriesId"] == id && e["seasonNumber"] == season["seasonNumber"])
                .collect();
            let aired = |e: &&&Value| crate::millis(e["airDateUtc"].as_str()).is_some_and(|a| a <= self.now);
            let counted = episodes.iter().filter(|e| (e["monitored"] == true && aired(e)) || e["hasFile"] == true);
            let count = counted.count();
            let files = episodes.iter().filter(|e| e["hasFile"] == true).count();
            total = (total.0 + count, total.1 + files);
            season["statistics"] =
                json!({"episodeCount": count, "episodeFileCount": files, "totalEpisodeCount": episodes.len()});
        }
        series["statistics"] = json!({"episodeCount": total.0, "episodeFileCount": total.1});
        series
    }
}
