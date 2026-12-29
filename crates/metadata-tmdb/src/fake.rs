//! A local server standing in for TMDB's API, for tests: outside services
//! are never called in CI ([practices.md](../../../specs/practices.md#testing)).
//! It knows the movies, shows and people it's given, answers
//! `configuration`, `movie/{id}` (with its credits, age ratings and
//! pictures, and its `recommendations` and `similar` when asked for),
//! `tv/{id}` (the same, its other ids, and the seasons asked for as
//! `season/{n}`), `movie/{id}/images` and `tv/{id}/images` (their
//! logos), `tv/{id}/season/{n}`,
//! `person/{id}` (with its `combined_credits` when asked for),
//! `find/{id}` (IMDb's and TheTVDB's), `search/movie`, `search/tv` and
//! `search/multi`, and the lists Discover reads (`trending/all/week`,
//! `discover/movie`, `discover/tv` (in their `with_original_language`),
//! `movie/upcoming`) as TMDB does, in shape, and refuses any other key than
//! its own. The lists it relates a work to give each title's details,
//! where it knows the title.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test server")]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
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
    /// The collection it belongs to: (id, name).
    pub collection: Option<(u64, &'static str)>,
    /// The language it was made in, as TMDB tags it (`en`).
    pub original_language: &'static str,
    /// Its logos, in TMDB's order: (file name, language). Only those in
    /// the languages asked for (`include_image_language`) are answered.
    pub logos: &'static [(&'static str, Option<&'static str>)],
    /// Its audience score, as its details give it: the average rating out
    /// of 10 (`vote_average`) and how many rated it (`vote_count`); none
    /// for TMDB's 0 from no one.
    pub audience: Option<(f64, u32)>,
}

/// Logos as TMDB lists a work's: one in another language than the
/// library's or the work's, one without words, the work's own (Japanese),
/// an SVG in the library's language (English), then a PNG in it.
pub const LOGOS: &[(&str, Option<&str>)] = &[
    ("logo-fr.png", Some("fr")),
    ("logo-none.png", None),
    ("logo-ja.png", Some("ja")),
    ("logo-en-vector.svg", Some("en")),
    ("logo-en.png", Some("en")),
];

/// A show the fake knows.
#[derive(Debug, Clone)]
pub struct FakeShow {
    pub id: u64,
    pub tvdb: Option<u64>,
    pub imdb: Option<&'static str>,
    pub name: &'static str,
    /// Its first episode's air date, `YYYY-MM-DD`.
    pub date: &'static str,
    /// TMDB's word: `Returning Series`, `Ended`, `Canceled`.
    pub status: &'static str,
    pub overview: &'static str,
    pub genres: &'static [&'static str],
    pub popularity: f64,
    pub votes: u32,
    /// Its regular cast, in order: (person id, name, character).
    pub cast: &'static [(u64, &'static str, &'static str)],
    /// Who created it: (person id, name).
    pub creators: &'static [(u64, &'static str)],
    /// Its age rating in the United States.
    pub rating: &'static str,
    /// Its age ratings in other countries: (country, rating), before the
    /// United States'.
    pub ratings: &'static [(&'static str, &'static str)],
    pub seasons: Vec<FakeSeason>,
    /// The language it was made in, as TMDB tags it (`en`).
    pub original_language: &'static str,
    /// Its logos, as [`FakeMovie::logos`].
    pub logos: &'static [(&'static str, Option<&'static str>)],
}

/// A season of a [`FakeShow`].
#[derive(Debug, Clone)]
pub struct FakeSeason {
    pub number: u32,
    pub episodes: Vec<FakeEpisode>,
}

/// An episode of a [`FakeSeason`].
#[derive(Debug, Clone)]
pub struct FakeEpisode {
    pub number: u32,
    pub name: &'static str,
    /// `YYYY-MM-DD`, or empty for one not yet aired.
    pub date: &'static str,
    pub overview: &'static str,
    /// Its guest stars: (person id, name, character).
    pub guests: &'static [(u64, &'static str, &'static str)],
    /// Its name and overview in other languages, by the language (`fr`),
    /// either empty where nobody has translated it: TMDB then makes up a
    /// name of its number. A language not listed answers in English.
    pub translations: &'static [(&'static str, &'static str, &'static str)],
}

impl FakeEpisode {
    /// Its name and overview as asked for in `language`.
    fn words(&self, language: Option<&str>) -> (String, &'static str) {
        let language = language.and_then(|l| l.split('-').next()).unwrap_or("en");
        match self.translations.iter().find(|(l, _, _)| *l == language) {
            Some((_, "", overview)) => (format!("Épisode {}", self.number), overview),
            Some((_, name, overview)) => ((*name).to_owned(), overview),
            None => (self.name.to_owned(), self.overview),
        }
    }
}

impl FakeShow {
    pub fn new(id: u64, name: &'static str, date: &'static str) -> Self {
        Self {
            id,
            tvdb: None,
            imdb: None,
            name,
            date,
            status: "Ended",
            overview: "",
            genres: &[],
            popularity: 1.0,
            votes: 0,
            cast: &[],
            creators: &[],
            rating: "",
            ratings: &[],
            seasons: Vec::new(),
            original_language: "en",
            logos: &[],
        }
    }

    /// With a season `number` of `count` episodes, named "Chapter n", not
    /// yet aired.
    pub fn with_season(mut self, number: u32, count: u32) -> Self {
        let episodes = (1..=count)
            .map(|n| FakeEpisode {
                number: n,
                name: Box::leak(format!("Chapter {n}").into_boxed_str()),
                date: "",
                overview: "",
                guests: &[],
                translations: &[],
            })
            .collect();
        self.seasons.push(FakeSeason { number, episodes });
        self
    }
}

impl FakeEpisode {
    pub fn new(number: u32, name: &'static str, date: &'static str) -> Self {
        Self { number, name, date, overview: "", guests: &[], translations: &[] }
    }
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
            collection: None,
            original_language: "en",
            logos: &[],
            audience: Some((7.5, 1200)),
        }
    }
}

struct Fixture {
    path: String,
    language: Option<String>,
    status: u16,
    data: Vec<u8>,
}

struct State {
    fixtures: Mutex<Vec<Fixture>>,
    key: String,
    movies: Vec<FakeMovie>,
    shows: Mutex<Vec<FakeShow>>,
    people: Mutex<Vec<FakePerson>>,
    /// Requests read, and those of them answered.
    arrived: AtomicUsize,
    requests: AtomicUsize,
    down: AtomicBool,
    /// The paths asked for, each with its query.
    asked: Mutex<Vec<(String, String)>>,
    /// Ids whose `movie/{id}` answers can't be read.
    garbled: Mutex<Vec<String>>,
    /// Ids whose `movie/{id}` fails, as a server in trouble does.
    failing: Mutex<Vec<String>>,
    /// `movie/{id}` and `tv/{id}` whose `images` fail so (`true`), or
    /// answer in a shape that can't be read.
    failing_images: Mutex<Vec<(String, bool)>>,
    /// Films a collection lists that no fake movie is: (collection, id,
    /// title, date).
    unmade: Mutex<Vec<(u64, u64, &'static str, &'static str)>>,
    /// How long each answer waits, as TMDB's would across the internet.
    delay: Mutex<Duration>,
    /// The start of the paths whose answers are held, where any are.
    held: Mutex<Option<Hold>>,
    /// What `movie/{id}` and `tv/{id}` relate a work to.
    related: Mutex<Vec<RelatedLists>>,
    /// Each person's credits: (person, `movie` or `tv`, title id, `cast`
    /// with the character or a crew job).
    credits: Mutex<Vec<(u64, &'static str, u64, FakePart)>>,
    /// What each of Discover's lists holds, by its path
    /// (`trending/all/week`): (`movie` or `tv`, id), and the date its
    /// made-up titles come out.
    lists: Mutex<Vec<FakeList>>,
}

/// Answers held ([`FakeTmdb::hold`]), as the fake has them.
#[derive(Clone)]
struct Hold {
    path: String,
    asked: watch::Sender<bool>,
    go: watch::Receiver<bool>,
}

/// Answers held ([`FakeTmdb::hold`]), as a test has them: they go when it's
/// dropped too.
pub struct Held {
    asked: watch::Receiver<bool>,
    go: watch::Sender<bool>,
}

impl Held {
    /// Waits for the first request held.
    pub async fn asked(&mut self) {
        self.asked.wait_for(|asked| *asked).await.unwrap();
    }

    /// Answers those held, and those to come.
    pub fn go(&self) {
        self.go.send_replace(true);
    }
}

/// A person's part in a title, as the fake's credits give it.
#[derive(Debug, Clone, Copy)]
pub enum FakePart {
    /// In the cast, as the character.
    Cast(&'static str),
    /// In the crew, in the job (`Director`).
    Crew(&'static str),
}

/// One of Discover's lists: its path, its titles (`movie` or `tv`, id),
/// and the date its made-up titles come out.
type FakeList = (String, Vec<(&'static str, u64)>, Option<&'static str>);

/// A work's related lists: (`movie` or `tv`, id, recommendations,
/// similar).
type RelatedLists = (&'static str, u64, Vec<u64>, Vec<u64>);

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
            fixtures: Mutex::default(),
            key: key.to_owned(),
            movies,
            shows: Mutex::new(Vec::new()),
            people: Mutex::new(Vec::new()),
            arrived: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
            down: AtomicBool::new(false),
            asked: Mutex::new(Vec::new()),
            garbled: Mutex::new(Vec::new()),
            failing: Mutex::new(Vec::new()),
            failing_images: Mutex::new(Vec::new()),
            unmade: Mutex::new(Vec::new()),
            delay: Mutex::new(Duration::ZERO),
            held: Mutex::new(None),
            related: Mutex::new(Vec::new()),
            credits: Mutex::new(Vec::new()),
            lists: Mutex::new(Vec::new()),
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
                    state.arrived.fetch_add(1, Ordering::SeqCst);
                    let delay = *state.delay.lock().unwrap();
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let held = state.held.lock().unwrap().clone();
                    if let Some(mut hold) = held.filter(|h| head.contains(&format!(" /3/{}", h.path))) {
                        hold.asked.send_replace(true);
                        let _ = hold.go.wait_for(|go| *go).await;
                    }
                    let (status, body) = reply(&state, &head);
                    if status == 0 {
                        return;
                    }
                    let reason = match status {
                        200 => "OK",
                        401 => "Unauthorized",
                        404 => "Not Found",
                        _ => "Internal Server Error",
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });
        Self { addr, state }
    }

    /// Override one API or picture response, optionally in one language.
    /// Status zero closes the socket before sending a response.
    pub fn reply(&self, path: &str, language: Option<&str>, status: u16, data: Vec<u8>) {
        self.state.fixtures.lock().unwrap().push(Fixture {
            path: path.into(),
            language: language.map(str::to_owned),
            status,
            data,
        });
    }

    /// Lists a film in `collection` that it knows no other way: one the
    /// server won't have.
    pub fn add_collection_part(&self, collection: u64, id: u64, title: &'static str, date: &'static str) {
        self.state.unmade.lock().unwrap().push((collection, id, title, date));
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
        self.state.asked.lock().unwrap().iter().map(|(p, _)| p.clone()).collect()
    }

    /// The queries `path` was asked for with, in order, each as it came
    /// (`language=en-US&append_to_response=…`), the key left out.
    pub fn queries(&self, path: &str) -> Vec<String> {
        self.state.asked.lock().unwrap().iter().filter(|(p, _)| p == path).map(|(_, q)| q.clone()).collect()
    }

    /// From now on, `movie/{id}` answers for `id` in a shape that can't
    /// be read.
    pub fn garble(&self, id: &str) {
        self.state.garbled.lock().unwrap().push(id.to_owned());
    }

    /// From now on, `movie/{id}` fails for `id` with a 500.
    pub fn fail(&self, id: &str) {
        self.state.failing.lock().unwrap().push(id.to_owned());
    }

    /// From now on, `{kind}/{id}/images` (`movie` or `tv`) fails with a
    /// 500.
    pub fn fail_images(&self, kind: &str, id: &str) {
        self.images_answer(kind, id, true);
    }

    /// From now on, `{kind}/{id}/images` answers in a shape that can't be
    /// read.
    pub fn garble_images(&self, kind: &str, id: &str) {
        self.images_answer(kind, id, false);
    }

    /// From now on, `{kind}/{id}/images` fails (`fails`) or can't be read,
    /// in place of what it did before.
    fn images_answer(&self, kind: &str, id: &str, fails: bool) {
        let path = format!("{kind}/{id}");
        let mut failing = self.state.failing_images.lock().unwrap();
        failing.retain(|(p, _)| *p != path);
        failing.push((path, fails));
    }

    /// From now on, it knows `show` too, in place of one with its id.
    pub fn add_show(&self, show: FakeShow) {
        let mut shows = self.state.shows.lock().unwrap();
        shows.retain(|s| s.id != show.id);
        shows.push(show);
    }

    /// From now on, the movie (`kind` `movie`) or show (`tv`) `id` has
    /// `recommendations` and `similar` titles, by their ids, in place of
    /// those it had (none at first).
    pub fn set_related(&self, kind: &'static str, id: u64, recommendations: &[u64], similar: &[u64]) {
        let mut related = self.state.related.lock().unwrap();
        related.retain(|(k, i, ..)| !(*k == kind && *i == id));
        related.push((kind, id, recommendations.to_vec(), similar.to_vec()));
    }

    /// From now on, it knows `person` too.
    pub fn add_person(&self, person: FakePerson) {
        self.state.people.lock().unwrap().push(person);
    }

    /// From now on, `person` is credited in these titles: (`movie` or
    /// `tv`, its id, the part), in place of those they had (none at
    /// first). A title the fake doesn't know is given a made-up one.
    pub fn set_credits(&self, person: u64, credits: &[(&'static str, u64, FakePart)]) {
        let mut all = self.state.credits.lock().unwrap();
        all.retain(|(p, ..)| *p != person);
        all.extend(credits.iter().map(|(kind, id, part)| (person, *kind, *id, *part)));
    }

    /// From now on, the list at `path` (`trending/all/week`,
    /// `discover/movie`, `discover/tv`, `movie/upcoming`) holds these titles:
    /// (`movie` or `tv`, its id), in order, in place of those it had (none
    /// at first). A title the fake doesn't know is given a made-up one,
    /// out on `date` (`YYYY-MM-DD`) where one's given.
    pub fn set_list(&self, path: &str, titles: &[(&'static str, u64)], date: Option<&'static str>) {
        let mut lists = self.state.lists.lock().unwrap();
        lists.retain(|(p, ..)| p != path);
        lists.push((path.to_owned(), titles.to_vec(), date));
    }

    /// How many requests have come, answered yet or not.
    pub fn arrived(&self) -> usize {
        self.state.arrived.load(Ordering::SeqCst)
    }

    /// From now on, each answer waits `delay` first.
    pub fn set_delay(&self, delay: Duration) {
        *self.state.delay.lock().unwrap() = delay;
    }

    /// From now on, answers for the paths that start with `path`
    /// (`collection/`) wait until what's returned lets them go.
    pub fn hold(&self, path: &str) -> Held {
        let (asked, was_asked) = watch::channel(false);
        let (let_go, go) = watch::channel(false);
        *self.state.held.lock().unwrap() = Some(Hold { path: path.to_owned(), asked, go });
        Held { asked: was_asked, go: let_go }
    }

    /// While down, every request fails with a 500.
    pub fn set_down(&self, down: bool) {
        self.state.down.store(down, Ordering::SeqCst);
    }
}

/// How many titles a page of the fake's lists holds, as TMDB's.
const FAKE_PAGE: usize = 20;

/// Page `page` (from 1, the first when not given) of a list's `results`,
/// as TMDB answers it.
fn paged(results: Vec<Value>, page: Option<&str>) -> (u16, Value) {
    let total = results.len();
    let pages = total.div_ceil(FAKE_PAGE).max(1);
    let page = page.and_then(|p| p.parse::<usize>().ok()).unwrap_or(1).max(1);
    let results: Vec<Value> = results.into_iter().skip((page - 1) * FAKE_PAGE).take(FAKE_PAGE).collect();
    (200, json!({"page": page, "total_results": total, "total_pages": pages, "results": results}))
}

fn reply(state: &State, head: &str) -> (u16, Vec<u8>) {
    state.requests.fetch_add(1, Ordering::SeqCst);
    let target = head.split_whitespace().nth(1).unwrap_or("/");
    let url = Url::parse(&format!("http://fake{target}")).unwrap();
    let query: Vec<String> =
        url.query_pairs().filter(|(k, _)| k != "api_key").map(|(k, v)| format!("{k}={v}")).collect();
    state.asked.lock().unwrap().push((url.path().to_owned(), query.join("&")));
    if state.down.load(Ordering::SeqCst) {
        return (500, json!({"status_code": 11, "status_message": "Internal error."}).to_string().into_bytes());
    }
    let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let bearer = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("authorization").then(|| value.trim().strip_prefix("Bearer ").map(str::to_owned))?
    });
    if url.path().starts_with("/t/p/") {
        assert!(url.query().is_none() && !head.to_lowercase().contains("authorization:"));
    } else if query("api_key").as_deref() != Some(&state.key) && bearer.as_deref() != Some(&state.key) {
        return (401, json!({"status_code": 7, "status_message": "Invalid API key."}).to_string().into_bytes());
    }
    if let Some(fixture) = state.fixtures.lock().unwrap().iter().rev().find(|f| {
        f.path == url.path() && f.language.as_ref().is_none_or(|lang| query("language").as_ref() == Some(lang))
    }) {
        return (fixture.status, fixture.data.clone());
    }
    let (status, body) = answer(state, &url, query);
    (status, body.to_string().into_bytes())
}

fn answer(state: &State, url: &Url, query: impl Fn(&str) -> Option<String>) -> (u16, Value) {
    let segments: Vec<&str> = url.path_segments().map(Iterator::collect).unwrap_or_default();
    match segments.as_slice() {
        ["3", "configuration"] => (200, json!({"images": {"secure_base_url": "https://image.tmdb.org/t/p/"}})),
        ["3", list @ ..]
            if matches!(list, ["trending", "all", "week"] | ["discover", "movie" | "tv"] | ["movie", "upcoming"]) =>
        {
            let path = list.join("/");
            let lists = state.lists.lock().unwrap();
            let (titles, date) =
                lists.iter().find(|(p, ..)| *p == path).map(|(_, t, d)| (t.clone(), *d)).unwrap_or_default();
            drop(lists);
            // Trending lists say what each is; the others are of one kind.
            let typed = path.starts_with("trending");
            // Genres left out, any of them (`|`), by TMDB's ids for shows' genres.
            let without: Vec<u64> = query("without_genres")
                .map(|ids| ids.split(['|', ',']).filter_map(|id| id.parse().ok()).collect())
                .unwrap_or_default();
            let shows = state.shows.lock().unwrap().clone();
            let left_out = |kind: &str, id: u64| {
                kind == "tv"
                    && shows.iter().find(|s| s.id == id).is_some_and(|show| {
                        show.genres.iter().filter_map(|name| tv_genre_id(name)).any(|g| without.contains(&g))
                    })
            };
            let results: Vec<Value> = titles
                .iter()
                .filter(|(kind, id)| !left_out(kind, *id))
                .map(|(kind, id)| {
                    let mut entry = listed_or_made_up(state, kind, *id, date);
                    if !typed && let Some(entry) = entry.as_object_mut() {
                        entry.remove("media_type");
                    }
                    entry
                })
                .filter(|entry| {
                    query("with_original_language")
                        .is_none_or(|language| entry["original_language"].as_str() == Some(language.as_str()))
                })
                .collect();
            paged(results, query("page").as_deref())
        }
        ["3", "movie", id] if state.failing.lock().unwrap().iter().any(|f| f == id) => {
            (500, json!({"status_code": 11, "status_message": "Internal error."}))
        }
        ["3", "movie", id] if state.garbled.lock().unwrap().iter().any(|g| g == id) => {
            (200, json!({"id": "not a number", "title": 7}))
        }
        ["3", "movie", id] => match state.movies.iter().find(|m| m.id.to_string() == *id) {
            Some(movie) => {
                let mut details =
                    details(movie, query("language").as_deref(), query("include_image_language").as_deref());
                appended_related(state, "movie", movie.id, query("append_to_response").as_deref(), &mut details);
                (200, details)
            }
            None => not_found(),
        },
        ["3", kind @ ("movie" | "tv"), id, "images"]
            if let Some(fails) = state
                .failing_images
                .lock()
                .unwrap()
                .iter()
                .find(|(f, _)| *f == format!("{kind}/{id}"))
                .map(|(_, fails)| *fails) =>
        {
            if fails {
                (500, json!({"status_code": 11, "status_message": "Internal error."}))
            } else {
                (200, json!({"logos": 7}))
            }
        }
        ["3", "movie", id, "images"] => match state.movies.iter().find(|m| m.id.to_string() == *id) {
            Some(movie) => (200, images(movie.id, movie.logos, query("include_image_language").as_deref())),
            None => not_found(),
        },
        ["3", "tv", id, "images"] => match state.shows.lock().unwrap().iter().find(|s| s.id.to_string() == *id) {
            Some(show) => (200, images(show.id, show.logos, query("include_image_language").as_deref())),
            None => not_found(),
        },
        ["3", "collection", id] => {
            let id: u64 = id.parse().unwrap_or(0);
            let mut parts: Vec<Value> = state
                .movies
                .iter()
                .filter(|m| m.collection.is_some_and(|(c, _)| c == id))
                .map(|m| json!({"id": m.id, "title": m.title, "release_date": m.date, "poster_path": format!("/poster{}.jpg", m.id)}))
                .collect();
            let Some(name) = state.movies.iter().find_map(|m| m.collection.filter(|(c, _)| *c == id).map(|(_, n)| n))
            else {
                return not_found();
            };
            for (_, part, title, date) in state.unmade.lock().unwrap().iter().filter(|(c, ..)| *c == id) {
                parts.push(json!({"id": part, "title": title, "release_date": date, "poster_path": null}));
            }
            (
                200,
                json!({
                    "id": id, "name": name, "overview": format!("All of {name}."),
                    "poster_path": format!("/collection{id}.jpg"), "backdrop_path": format!("/collection-backdrop{id}.jpg"),
                    "parts": parts,
                }),
            )
        }
        ["3", "person", id] => {
            let people = state.people.lock().unwrap();
            match people.iter().find(|p| p.id.to_string() == *id) {
                Some(person) => {
                    let mut answer = json!({
                        "id": person.id,
                        "name": person.name,
                        "biography": person.biography,
                        "birthday": if person.birthday.is_empty() { Value::Null } else { person.birthday.into() },
                        "deathday": null,
                        "place_of_birth": person.place_of_birth,
                        "profile_path": format!("/person{}.jpg", person.id),
                        "imdb_id": format!("nm{:07}", person.id),
                    });
                    let appended = query("append_to_response").unwrap_or_default();
                    if appended.split(',').any(|a| a == "combined_credits") {
                        answer["combined_credits"] = combined_credits(state, person.id);
                    }
                    (200, answer)
                }
                None => not_found(),
            }
        }
        ["3", "find", id] if query("external_source").as_deref() == Some("imdb_id") => {
            let found: Vec<Value> = state.movies.iter().filter(|m| m.imdb == Some(*id)).map(result).collect();
            let shows: Vec<Value> =
                state.shows.lock().unwrap().iter().filter(|s| s.imdb == Some(*id)).map(show_result).collect();
            (200, json!({"movie_results": found, "tv_results": shows}))
        }
        ["3", "find", id] if query("external_source").as_deref() == Some("tvdb_id") => {
            let shows: Vec<Value> = state
                .shows
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.tvdb.is_some_and(|t| t.to_string() == *id))
                .map(show_result)
                .collect();
            (200, json!({"movie_results": [], "tv_results": shows}))
        }
        ["3", "tv", id] => {
            // A copy, the lock let go, so listing its related shows can
            // look the others up.
            let show = state.shows.lock().unwrap().iter().find(|s| s.id.to_string() == *id).cloned();
            match show {
                Some(show) => {
                    let mut details = show_details(&show, query("include_image_language").as_deref());
                    appended_related(state, "tv", show.id, query("append_to_response").as_deref(), &mut details);
                    // Seasons appended as `season/{n}`, each as its own call
                    // answers; one the show hasn't is left out, as TMDB does.
                    for asked in query("append_to_response").unwrap_or_default().split(',') {
                        let Some(number) = asked.strip_prefix("season/") else { continue };
                        if let Some(season) = show.seasons.iter().find(|s| s.number.to_string() == number) {
                            details[asked] = season_details(&show, season, query("language").as_deref());
                        }
                    }
                    (200, details)
                }
                None => not_found(),
            }
        }
        ["3", "tv", id, "season", number] => {
            let shows = state.shows.lock().unwrap();
            let season = shows
                .iter()
                .find(|s| s.id.to_string() == *id)
                .and_then(|show| show.seasons.iter().find(|s| s.number.to_string() == *number).map(|s| (show, s)));
            match season {
                Some((show, season)) => (200, season_details(show, season, query("language").as_deref())),
                None => not_found(),
            }
        }
        ["3", "search", "tv"] => {
            let wanted = words(&query("query").unwrap_or_default());
            let year = query("first_air_date_year");
            let shows = state.shows.lock().unwrap();
            let mut found: Vec<&FakeShow> = shows
                .iter()
                .filter(|s| !wanted.is_empty() && wanted.iter().all(|w| words(s.name).contains(w)))
                .filter(|s| year.as_deref().is_none_or(|y| s.date.starts_with(y)))
                .collect();
            found.sort_by(|a, b| b.popularity.total_cmp(&a.popularity));
            let results: Vec<Value> = found.into_iter().map(show_result).collect();
            (200, json!({"page": 1, "total_results": results.len(), "total_pages": 1, "results": results}))
        }
        ["3", "search", "multi"] => {
            let wanted = words(&query("query").unwrap_or_default());
            let matches = |title: &str| !wanted.is_empty() && wanted.iter().all(|w| words(title).contains(w));
            let mut found: Vec<(f64, Value)> = state
                .movies
                .iter()
                .filter(|m| matches(m.title) || matches(m.original_title))
                .map(|m| (m.popularity, listed(state, "movie", m.id)))
                .collect();
            found.extend(state.shows.lock().unwrap().iter().filter(|s| matches(s.name)).map(|s| {
                let mut entry = show_result(s);
                entry["media_type"] = "tv".into();
                (s.popularity, entry)
            }));
            // People are found too, as TMDB's search of everything finds them.
            found.extend(
                state
                    .people
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|p| matches(p.name))
                    .map(|p| (0.5, json!({"id": p.id, "media_type": "person", "name": p.name}))),
            );
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            let results: Vec<Value> = found.into_iter().map(|(_, v)| v).collect();
            (200, json!({"page": 1, "total_results": results.len(), "total_pages": 1, "results": results}))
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

/// The work's `recommendations` and `similar` titles, each a page as
/// TMDB's, added to its `details` where they're asked for (`appended`).
fn appended_related(state: &State, kind: &str, id: u64, appended: Option<&str>, details: &mut Value) {
    let related = state.related.lock().unwrap();
    let lists = related.iter().find(|(k, i, ..)| *k == kind && *i == id);
    let page = |ids: &[u64]| {
        let results: Vec<Value> = ids.iter().map(|id| listed(state, kind, *id)).collect();
        json!({"page": 1, "results": results, "total_pages": 1, "total_results": ids.len()})
    };
    for asked in appended.unwrap_or_default().split(',') {
        match asked {
            "recommendations" => details[asked] = page(lists.map(|l| l.2.as_slice()).unwrap_or_default()),
            "similar" => details[asked] = page(lists.map(|l| l.3.as_slice()).unwrap_or_default()),
            _ => {}
        }
    }
}

/// The movie (`kind` `movie`) or show (`tv`) `id` as TMDB's lists give
/// it, with its `media_type`: as a search finds it, where the fake knows
/// it, and its id alone where it doesn't.
fn listed(state: &State, kind: &str, id: u64) -> Value {
    let mut entry = match kind {
        "movie" => state.movies.iter().find(|m| m.id == id).map(result),
        _ => state.shows.lock().unwrap().iter().find(|s| s.id == id).map(show_result),
    }
    .unwrap_or_else(|| json!({"id": id}));
    entry["media_type"] = kind.into();
    entry
}

/// [`listed`], with a made-up title, date (`date`, else one in 2020) and
/// poster where the fake doesn't know it.
fn listed_or_made_up(state: &State, kind: &str, id: u64, date: Option<&str>) -> Value {
    let mut entry = listed(state, kind, id);
    if entry.get("title").is_none() && entry.get("name").is_none() {
        let (title, field) = if kind == "movie" { ("title", "release_date") } else { ("name", "first_air_date") };
        entry[title] = format!("Title {id}").into();
        entry[field] = date.unwrap_or("2020-05-01").into();
        entry["poster_path"] = format!("/poster{id}.jpg").into();
        entry["original_language"] = "en".into();
    }
    entry
}

/// A person's `combined_credits`, as TMDB appends them: each title as its
/// lists give it, and a made-up one where the fake doesn't know it.
fn combined_credits(state: &State, person: u64) -> Value {
    let credits = state.credits.lock().unwrap();
    let (mut cast, mut crew) = (Vec::new(), Vec::new());
    for (_, kind, id, part) in credits.iter().filter(|(p, ..)| *p == person) {
        let mut entry = listed_or_made_up(state, kind, *id, None);
        match part {
            FakePart::Cast(character) => {
                entry["character"] = (*character).into();
                cast.push(entry);
            }
            FakePart::Crew(job) => {
                entry["job"] = (*job).into();
                crew.push(entry);
            }
        }
    }
    json!({"cast": cast, "crew": crew})
}

/// The `logos` in the languages asked for, `null` for those without one,
/// as TMDB lists them; every one when none are asked for.
fn logos(logos: &[(&str, Option<&str>)], asked: Option<&str>) -> Value {
    let wanted = |language: Option<&str>| {
        asked.is_none_or(|asked| asked.split(',').any(|a| Some(a) == language || (a == "null" && language.is_none())))
    };
    let file_type = |name: &str| if name.ends_with(".svg") { ".svg" } else { ".png" };
    logos
        .iter()
        .filter(|(_, language)| wanted(*language))
        .map(|(name, language)| json!({"file_path": format!("/{name}"), "iso_639_1": language, "file_type": file_type(name)}))
        .collect()
}

/// A work's `images`: its logos in the languages asked for.
fn images(id: u64, list: &[(&str, Option<&str>)], asked: Option<&str>) -> Value {
    json!({"id": id, "posters": [], "backdrops": [], "logos": logos(list, asked)})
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
        "original_language": movie.original_language,
        "release_date": movie.date,
        "popularity": movie.popularity,
        "vote_count": movie.votes,
        "overview": movie.overview,
        "poster_path": format!("/poster{}.jpg", movie.id),
        "adult": false,
    })
}

fn details(movie: &FakeMovie, language: Option<&str>, pictures: Option<&str>) -> Value {
    let primary = language.and_then(|l| l.split('-').next()).unwrap_or("en");
    let title = movie.titles.iter().find(|(l, _)| *l == primary).map_or(movie.title, |(_, t)| t);
    let genres: Vec<Value> =
        movie.genres.iter().enumerate().map(|(n, name)| json!({"id": n + 1, "name": name})).collect();
    json!({
        "id": movie.id,
        "imdb_id": movie.imdb,
        "title": title,
        "original_title": movie.original_title,
        "original_language": movie.original_language,
        "overview": movie.overview,
        "tagline": "",
        "release_date": movie.date,
        "runtime": movie.runtime,
        "genres": genres,
        "production_companies": [{"id": 1, "name": "A Studio"}],
        "production_countries": [{"iso_3166_1": "US", "name": "United States of America"}],
        "vote_average": movie.audience.map_or(0.0, |(average, _)| average),
        "vote_count": movie.audience.map_or(0, |(_, count)| count),
        "poster_path": format!("/poster{}.jpg", movie.id),
        "backdrop_path": format!("/backdrop{}.jpg", movie.id),
        "popularity": movie.popularity,
        "belongs_to_collection": movie.collection.map(|(id, name)| json!({
            "id": id, "name": name, "poster_path": format!("/collection{id}.jpg"), "backdrop_path": null,
        })),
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
            "logos": logos(movie.logos, pictures),
        },
    })
}

fn show_result(show: &FakeShow) -> Value {
    json!({
        "id": show.id,
        "name": show.name,
        "original_name": show.name,
        "original_language": show.original_language,
        "first_air_date": show.date,
        "popularity": show.popularity,
        "vote_count": show.votes,
        "overview": show.overview,
        "poster_path": format!("/tvposter{}.jpg", show.id),
    })
}

fn show_details(show: &FakeShow, pictures: Option<&str>) -> Value {
    let genres: Vec<Value> =
        show.genres.iter().enumerate().map(|(n, name)| json!({"id": n + 1, "name": name})).collect();
    json!({
        "id": show.id,
        "name": show.name,
        "original_name": show.name,
        "original_language": show.original_language,
        "overview": show.overview,
        "tagline": "",
        "first_air_date": show.date,
        "last_air_date": show.date,
        "status": show.status,
        "episode_run_time": [45],
        "genres": genres,
        "networks": [{"id": 1, "name": "A Network"}],
        "origin_country": ["US"],
        "vote_average": 8.5,
        "vote_count": 900,
        "poster_path": format!("/tvposter{}.jpg", show.id),
        "backdrop_path": format!("/tvbackdrop{}.jpg", show.id),
        "created_by": show.creators.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<Value>>(),
        "seasons": show.seasons.iter().map(|s| json!({
            "season_number": s.number, "episode_count": s.episodes.len(), "name": format!("Season {}", s.number),
        })).collect::<Vec<Value>>(),
        "credits": {
            "cast": show.cast.iter().enumerate().map(|(n, (id, name, character))| json!({
                "id": id, "name": name, "character": character, "order": n, "profile_path": format!("/person{id}.jpg"),
            })).collect::<Vec<Value>>(),
            "crew": [],
        },
        "content_ratings": {"results": show.ratings.iter().map(|(country, rating)| json!({"iso_3166_1": country, "rating": rating}))
            .chain((!show.rating.is_empty()).then(|| json!({"iso_3166_1": "US", "rating": show.rating})))
            .collect::<Vec<Value>>()},
        "external_ids": {"imdb_id": show.imdb, "tvdb_id": show.tvdb},
        "images": {
            "posters": [{"file_path": format!("/tvposter{}.jpg", show.id), "iso_639_1": "en"}],
            "backdrops": [{"file_path": format!("/tvbackdrop{}.jpg", show.id), "iso_639_1": null}],
            "logos": logos(show.logos, pictures),
        },
    })
}

fn season_details(show: &FakeShow, season: &FakeSeason, language: Option<&str>) -> Value {
    json!({
        "season_number": season.number,
        "name": if season.number == 0 { "Specials".to_owned() } else { format!("Season {}", season.number) },
        "overview": "",
        "air_date": season.episodes.first().map(|e| e.date).filter(|d| !d.is_empty()),
        "poster_path": format!("/season{}-{}.jpg", show.id, season.number),
        "episodes": season.episodes.iter().map(|e| json!({
            "id": show.id * 10_000 + u64::from(season.number) * 100 + u64::from(e.number),
            "episode_number": e.number,
            "season_number": season.number,
            "name": e.words(language).0,
            "overview": e.words(language).1,
            "air_date": if e.date.is_empty() { Value::Null } else { e.date.into() },
            "runtime": 44,
            "vote_average": 8.0,
            "vote_count": 50,
            "still_path": format!("/still{}-{}-{}.jpg", show.id, season.number, e.number),
            "guest_stars": e.guests.iter().enumerate().map(|(n, (id, name, character))| json!({
                "id": id, "name": name, "character": character, "order": n,
            })).collect::<Vec<Value>>(),
            "crew": [],
        })).collect::<Vec<Value>>(),
    })
}

/// TMDB's id for a show's genre the fake knows by name: those Popular
/// leaves out.
fn tv_genre_id(name: &str) -> Option<u64> {
    match name {
        "News" => Some(10763),
        "Reality" => Some(10764),
        "Soap" => Some(10766),
        "Talk" => Some(10767),
        _ => None,
    }
}
