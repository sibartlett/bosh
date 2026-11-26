//! A local server standing in for TMDB's API, for tests: outside services
//! are never called in CI ([practices.md](../../../specs/practices.md#testing)).
//! It knows the movies and people it's given, answers `configuration`,
//! `movie/{id}` (with its credits, age ratings and pictures), `person/{id}`,
//! `find/{imdb}` and `search/movie` as TMDB does, in shape, and refuses any
//! other key than its own.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test server")]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// A movie the fake knows.
#[derive(Debug, Clone)]
pub struct FakeMovie {
    pub id: u64,
    pub imdb: Option<&'static str>,
    pub title: &'static str,
    pub original_title: &'static str,
    /// `YYYY-MM-DD`.
    pub date: &'static str,
    pub overview: &'static str,
    pub runtime: u32,
    pub genres: &'static [&'static str],
    pub popularity: f64,
    /// How many have rated it, as search results say.
    pub votes: u32,
    /// Its cast, in order: (person id, name, character).
    pub cast: &'static [(u64, &'static str, &'static str)],
    /// Its crew: (person id, name, job).
    pub crew: &'static [(u64, &'static str, &'static str)],
    /// Its age rating in the United States, theatrical.
    pub rating: &'static str,
    /// More posters, beside its own: (file name, language).
    pub posters: &'static [(&'static str, Option<&'static str>)],
    /// Its title in other languages, as asked for by `language`:
    /// (`fr`, title).
    pub titles: &'static [(&'static str, &'static str)],
}

/// A person the fake knows.
#[derive(Debug, Clone)]
pub struct FakePerson {
    pub id: u64,
    pub name: &'static str,
    pub biography: &'static str,
    /// `YYYY-MM-DD`, or empty.
    pub birthday: &'static str,
    pub place_of_birth: &'static str,
}

impl FakeMovie {
    pub fn new(id: u64, title: &'static str, date: &'static str) -> Self {
        Self {
            id,
            imdb: None,
            title,
            original_title: title,
            date,
            overview: "",
            runtime: 100,
            genres: &[],
            popularity: 1.0,
            votes: 0,
            cast: &[],
            crew: &[],
            rating: "",
            posters: &[],
            titles: &[],
        }
    }
}

struct State {
    key: String,
    movies: Vec<FakeMovie>,
    people: Mutex<Vec<FakePerson>>,
    requests: AtomicUsize,
    down: AtomicBool,
    paths: Mutex<Vec<String>>,
    /// Ids whose `movie/{id}` answers can't be read.
    garbled: Mutex<Vec<String>>,
}

/// The running fake. It stops when the test's runtime does.
#[derive(Clone)]
pub struct FakeTmdb {
    addr: SocketAddr,
    state: Arc<State>,
}

impl FakeTmdb {
    /// Starts a fake that takes `key` and knows `movies`.
    pub async fn start(key: &str, movies: Vec<FakeMovie>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State {
            key: key.to_owned(),
            movies,
            people: Mutex::new(Vec::new()),
            requests: AtomicUsize::new(0),
            down: AtomicBool::new(false),
            paths: Mutex::new(Vec::new()),
            garbled: Mutex::new(Vec::new()),
        });
        let serving = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let state = serving.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0; 16 * 1024];
                    let mut read = 0;
                    while !buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf[read..]).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => read += n,
                        }
                        if read == buf.len() {
                            return;
                        }
                    }
                    let head = String::from_utf8_lossy(&buf[..read]).into_owned();
                    let (status, body) = answer(&state, &head);
                    let body = body.to_string();
                    let reason = match status {
                        200 => "OK",
                        401 => "Unauthorized",
                        404 => "Not Found",
                        _ => "Internal Server Error",
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        Self { addr, state }
    }

    /// The API's address, as [`crate::Tmdb::at`] takes it.
    pub fn api(&self) -> Url {
        Url::parse(&format!("http://{}/3/", self.addr)).unwrap()
    }

    /// Requests answered so far, refused ones included.
    pub fn requests(&self) -> usize {
        self.state.requests.load(Ordering::SeqCst)
    }

    /// The paths asked for, in order, without their queries.
    pub fn paths(&self) -> Vec<String> {
        self.state.paths.lock().unwrap().clone()
    }

    /// From now on, `movie/{id}` answers for `id` in a shape that can't
    /// be read.
    pub fn garble(&self, id: &str) {
        self.state.garbled.lock().unwrap().push(id.to_owned());
    }

    /// From now on, it knows `person` too.
    pub fn add_person(&self, person: FakePerson) {
        self.state.people.lock().unwrap().push(person);
    }

    /// While down, every request fails with a 500.
    pub fn set_down(&self, down: bool) {
        self.state.down.store(down, Ordering::SeqCst);
    }
}

fn answer(state: &State, head: &str) -> (u16, Value) {
    state.requests.fetch_add(1, Ordering::SeqCst);
    let target = head.split_whitespace().nth(1).unwrap_or("/");
    let url = Url::parse(&format!("http://fake{target}")).unwrap();
    state.paths.lock().unwrap().push(url.path().to_owned());
    if state.down.load(Ordering::SeqCst) {
        return (500, json!({"status_code": 11, "status_message": "Internal error."}));
    }
    let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let bearer = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("authorization").then(|| value.trim().strip_prefix("Bearer ").map(str::to_owned))?
    });
    if query("api_key").as_deref() != Some(&state.key) && bearer.as_deref() != Some(&state.key) {
        return (401, json!({"status_code": 7, "status_message": "Invalid API key."}));
    }
    let segments: Vec<&str> = url.path_segments().map(Iterator::collect).unwrap_or_default();
    match segments.as_slice() {
        ["3", "configuration"] => (200, json!({"images": {"secure_base_url": "https://image.tmdb.org/t/p/"}})),
        ["3", "movie", id] if state.garbled.lock().unwrap().iter().any(|g| g == id) => {
            (200, json!({"id": "not a number", "title": 7}))
        }
        ["3", "movie", id] => match state.movies.iter().find(|m| m.id.to_string() == *id) {
            Some(movie) => (200, details(movie, query("language").as_deref())),
            None => not_found(),
        },
        ["3", "person", id] => {
            let people = state.people.lock().unwrap();
            match people.iter().find(|p| p.id.to_string() == *id) {
                Some(person) => (
                    200,
                    json!({
                        "id": person.id,
                        "name": person.name,
                        "biography": person.biography,
                        "birthday": if person.birthday.is_empty() { Value::Null } else { person.birthday.into() },
                        "deathday": null,
                        "place_of_birth": person.place_of_birth,
                        "profile_path": format!("/person{}.jpg", person.id),
                        "imdb_id": format!("nm{:07}", person.id),
                    }),
                ),
                None => not_found(),
            }
        }
        ["3", "find", id] if query("external_source").as_deref() == Some("imdb_id") => {
            let found: Vec<Value> = state.movies.iter().filter(|m| m.imdb == Some(*id)).map(result).collect();
            (200, json!({"movie_results": found, "tv_results": []}))
        }
        ["3", "search", "movie"] => {
            let wanted = words(&query("query").unwrap_or_default());
            let year = query("year");
            let mut found: Vec<&FakeMovie> = state
                .movies
                .iter()
                .filter(|m| {
                    let titles = [words(m.title), words(m.original_title)];
                    !wanted.is_empty() && titles.iter().any(|t| wanted.iter().all(|w| t.contains(w)))
                })
                .filter(|m| year.as_deref().is_none_or(|y| m.date.starts_with(y)))
                .collect();
            found.sort_by(|a, b| b.popularity.total_cmp(&a.popularity));
            let results: Vec<Value> = found.into_iter().map(result).collect();
            (200, json!({"page": 1, "total_results": results.len(), "total_pages": 1, "results": results}))
        }
        _ => not_found(),
    }
}

fn not_found() -> (u16, Value) {
    (404, json!({"status_code": 34, "status_message": "The resource you requested could not be found."}))
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

fn result(movie: &FakeMovie) -> Value {
    json!({
        "id": movie.id,
        "title": movie.title,
        "original_title": movie.original_title,
        "release_date": movie.date,
        "popularity": movie.popularity,
        "vote_count": movie.votes,
        "overview": movie.overview,
        "poster_path": format!("/poster{}.jpg", movie.id),
        "adult": false,
    })
}

fn details(movie: &FakeMovie, language: Option<&str>) -> Value {
    let primary = language.and_then(|l| l.split('-').next()).unwrap_or("en");
    let title = movie.titles.iter().find(|(l, _)| *l == primary).map_or(movie.title, |(_, t)| t);
    let genres: Vec<Value> =
        movie.genres.iter().enumerate().map(|(n, name)| json!({"id": n + 1, "name": name})).collect();
    json!({
        "id": movie.id,
        "imdb_id": movie.imdb,
        "title": title,
        "original_title": movie.original_title,
        "overview": movie.overview,
        "tagline": "",
        "release_date": movie.date,
        "runtime": movie.runtime,
        "genres": genres,
        "production_companies": [{"id": 1, "name": "A Studio"}],
        "production_countries": [{"iso_3166_1": "US", "name": "United States of America"}],
        "vote_average": 7.5,
        "vote_count": 1200,
        "poster_path": format!("/poster{}.jpg", movie.id),
        "backdrop_path": format!("/backdrop{}.jpg", movie.id),
        "popularity": movie.popularity,
        "credits": {
            "cast": movie.cast.iter().enumerate().map(|(n, (id, name, character))| json!({
                "id": id, "name": name, "character": character, "order": n, "profile_path": format!("/person{id}.jpg"),
            })).collect::<Vec<Value>>(),
            "crew": movie.crew.iter().map(|(id, name, job)| json!({
                "id": id, "name": name, "job": job, "department": "Crew", "profile_path": null,
            })).collect::<Vec<Value>>(),
        },
        "release_dates": {"results": if movie.rating.is_empty() { Vec::new() } else {
            vec![json!({"iso_3166_1": "US", "release_dates": [{"certification": movie.rating, "type": 3}]})]
        }},
        "images": {
            "posters": std::iter::once(json!({"file_path": format!("/poster{}.jpg", movie.id), "iso_639_1": "en"}))
                .chain(movie.posters.iter().map(|(name, language)| json!({"file_path": format!("/{name}"), "iso_639_1": language})))
                .collect::<Vec<Value>>(),
            "backdrops": [{"file_path": format!("/backdrop{}.jpg", movie.id), "iso_639_1": null}],
        },
    })
}
