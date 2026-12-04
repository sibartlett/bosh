//! A local server standing in for Schedules Direct's JSON service, for
//! tests: outside services are never called in CI
//! ([practices.md](../../../specs/practices.md#testing)). Its answers are
//! written by hand from the service's docs (API-20141201), in `fixtures/`:
//! the countries, a postal code's headends, two lineups and four programs.
//! A station's day airs those programs every six hours, with a hash that
//! changes only when a test changes the day.
//!
//! It takes one account, gives tokens that last a day by its own clock,
//! keeps the account's lineups, and answers as the service does when the
//! account lapses, the password is wrong, the lineups are full or the day's
//! changes are used, and while it's busy. Answers are gzipped when asked.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a test server")]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::client::password_hash;

const COUNTRIES: &str = include_str!("../fixtures/countries.json");
const HEADENDS: &str = include_str!("../fixtures/headends.json");
const PROGRAMS: &str = include_str!("../fixtures/programs.json");
/// The lineups it has, by id.
const LINEUPS: [(&str, &str); 2] = [
    ("USA-OTA-60030", include_str!("../fixtures/lineup-USA-OTA-60030.json")),
    ("USA-IL57303-X", include_str!("../fixtures/lineup-USA-IL57303-X.json")),
];
/// What a day airs, from midnight UTC, six hours each.
const DAY: [&str; 4] = ["SP000456780000", "EP012599310061", "MV000123450000", "EP012599310061"];
/// What a changed day airs last instead: a new episode.
const CHANGED: &str = "EP012599310062";

struct State {
    username: String,
    hash: String,
    /// Its clock, in seconds since 1970.
    now: AtomicI64,
    expires: Mutex<String>,
    lapsed: AtomicBool,
    busy: AtomicBool,
    offline: AtomicBool,
    max_lineups: AtomicU32,
    changes_remaining: AtomicI64,
    /// Tokens given, with when each expires.
    tokens: Mutex<BTreeMap<String, i64>>,
    sign_ins: AtomicU32,
    lineups: Mutex<BTreeSet<String>>,
    /// The days changed, by station and date, with how often.
    versions: Mutex<BTreeMap<(String, String), u32>>,
    /// Each request: its method and path, and its body.
    requests: Mutex<Vec<(String, String, String)>>,
}

/// The running fake. It stops when the test's runtime does.
#[derive(Clone)]
pub struct FakeSchedulesDirect {
    addr: SocketAddr,
    state: Arc<State>,
}

impl FakeSchedulesDirect {
    /// A fake with one account, `username` and `password`, active until
    /// 2027-03-01, with no lineups yet, whose clock reads `now` (seconds
    /// since 1970).
    pub async fn start(username: &str, password: &str, now: i64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State {
            username: username.to_owned(),
            hash: password_hash(password).to_string(),
            now: AtomicI64::new(now),
            expires: Mutex::new("2027-03-01T00:00:00Z".into()),
            lapsed: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            max_lineups: AtomicU32::new(4),
            changes_remaining: AtomicI64::new(6),
            tokens: Mutex::new(BTreeMap::new()),
            sign_ins: AtomicU32::new(0),
            lineups: Mutex::new(BTreeSet::new()),
            versions: Mutex::new(BTreeMap::new()),
            requests: Mutex::new(Vec::new()),
        });
        let serving = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let state = serving.clone();
                tokio::spawn(async move {
                    let Some((head, body)) = read_request(&mut stream).await else { return };
                    let gzip = header(&head, "accept-encoding").is_some_and(|v| v.contains("gzip"));
                    let (status, answer) = answer(&state, &head, &body);
                    let mut bytes = answer.to_string().into_bytes();
                    let mut encoding = "";
                    if gzip {
                        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                        gz.write_all(&bytes).unwrap();
                        bytes = gz.finish().unwrap();
                        encoding = "content-encoding: gzip\r\n";
                    }
                    let head = format!(
                        "HTTP/1.1 {status} {}\r\ncontent-type: application/json\r\n{encoding}content-length: {}\r\nconnection: close\r\n\r\n",
                        if status == 200 { "OK" } else { "Error" },
                        bytes.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&bytes).await;
                });
            }
        });
        Self { addr, state }
    }

    /// The service's address, as [`crate::SchedulesDirect::at`] takes it.
    pub fn api(&self) -> Url {
        Url::parse(&format!("http://{}/20141201/", self.addr)).unwrap()
    }

    /// Moves its clock to `now` (seconds since 1970).
    pub fn set_now(&self, now: i64) {
        self.state.now.store(now, Ordering::SeqCst);
    }

    /// The account ends at `expires` ("2027-03-01T00:00:00Z").
    pub fn set_expires(&self, expires: &str) {
        *self.state.expires.lock().unwrap() = expires.to_owned();
    }

    /// While lapsed, it still gives tokens and the status, but answers
    /// everything else with ACCOUNT_EXPIRED.
    pub fn set_lapsed(&self, lapsed: bool) {
        self.state.lapsed.store(lapsed, Ordering::SeqCst);
    }

    /// While busy, it answers everything with SERVER_BUSY.
    pub fn set_busy(&self, busy: bool) {
        self.state.busy.store(busy, Ordering::SeqCst);
    }

    /// While offline, it answers everything with SERVICE_OFFLINE.
    pub fn set_offline(&self, offline: bool) {
        self.state.offline.store(offline, Ordering::SeqCst);
    }

    pub fn set_max_lineups(&self, max: u32) {
        self.state.max_lineups.store(max, Ordering::SeqCst);
    }

    pub fn set_changes_remaining(&self, left: i64) {
        self.state.changes_remaining.store(left, Ordering::SeqCst);
    }

    /// Every token given so far stops working, as when the service
    /// restarts.
    pub fn expire_tokens(&self) {
        self.state.tokens.lock().unwrap().clear();
    }

    /// The account has `lineup`, as if added elsewhere.
    pub fn add_lineup(&self, lineup: &str) {
        self.state.lineups.lock().unwrap().insert(lineup.to_owned());
    }

    /// The account's lineups.
    pub fn lineups(&self) -> Vec<String> {
        self.state.lineups.lock().unwrap().iter().cloned().collect()
    }

    /// `station`'s `date` ("2026-11-27") changes: its last airing is a new
    /// episode, and its hash changes.
    pub fn change_day(&self, station: &str, date: &str) {
        *self.state.versions.lock().unwrap().entry((station.to_owned(), date.to_owned())).or_default() += 1;
    }

    /// Tokens asked for so far, refused ones included.
    pub fn sign_ins(&self) -> u32 {
        self.state.sign_ins.load(Ordering::SeqCst)
    }

    /// The requests so far: method and path ("POST schedules").
    pub fn requests(&self) -> Vec<String> {
        self.state.requests.lock().unwrap().iter().map(|(m, p, _)| format!("{m} {p}")).collect()
    }

    /// How many requests were `method_and_path` ("POST programs").
    pub fn count(&self, method_and_path: &str) -> usize {
        self.requests().iter().filter(|r| *r == method_and_path).count()
    }

    /// The bodies of the requests to `method_and_path`, in order.
    pub fn bodies(&self, method_and_path: &str) -> Vec<String> {
        self.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _)| format!("{m} {p}") == method_and_path)
            .map(|(_, _, b)| b.clone())
            .collect()
    }
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = vec![0; 16 * 1024];
    let end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || buf.len() > 1024 * 1024 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let length: usize = header(&head, "content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = buf[end..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some((head, body))
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_owned())
    })
}

fn error(status: u16, code: i64, response: &str) -> (u16, Value) {
    (
        status,
        json!({ "response": response, "code": code, "serverID": "fake", "message": response, "datetime": "2026-11-27T00:00:00Z" }),
    )
}

fn date_of(secs: i64) -> String {
    jiff::Timestamp::from_second(secs).unwrap().to_zoned_datetime(jiff::tz::TimeZone::UTC).date().to_string()
}

fn answer(state: &State, head: &str, body: &[u8]) -> (u16, Value) {
    let mut words = head.split_whitespace();
    let method = words.next().unwrap_or("GET").to_owned();
    let target = words.next().unwrap_or("/");
    let url = Url::parse(&format!("http://fake{target}")).unwrap();
    let path = url.path().strip_prefix("/20141201/").unwrap_or(url.path()).to_owned();
    let body_text = String::from_utf8_lossy(body).into_owned();
    state.requests.lock().unwrap().push((method.clone(), path.clone(), body_text));
    let now = state.now.load(Ordering::SeqCst);

    if header(head, "user-agent").is_none() {
        return error(400, 1003, "USERAGENT_REQUIRED");
    }
    if state.offline.load(Ordering::SeqCst) {
        return error(400, 3000, "SERVICE_OFFLINE");
    }
    if state.busy.load(Ordering::SeqCst) {
        return error(400, 3001, "SERVER_BUSY");
    }
    if method == "POST" && path == "token" {
        state.sign_ins.fetch_add(1, Ordering::SeqCst);
        let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        if asked["username"] != state.username.as_str() || asked["password"] != state.hash.as_str() {
            return error(400, 4003, "INVALID_USER");
        }
        let token = format!("{:040x}", state.sign_ins.load(Ordering::SeqCst));
        let expires = now + 24 * 60 * 60;
        state.tokens.lock().unwrap().insert(token.clone(), expires);
        return (
            200,
            json!({ "code": 0, "message": "OK", "serverID": "fake", "datetime": date_of(now), "token": token, "tokenExpires": expires, "serverTime": now }),
        );
    }
    let token = header(head, "token");
    let valid =
        token.as_ref().and_then(|t| state.tokens.lock().unwrap().get(t).copied()).is_some_and(|until| until > now);
    if !valid {
        return error(403, 4006, "TOKEN_EXPIRED");
    }
    let lapsed = state.lapsed.load(Ordering::SeqCst);
    let fixture = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
    let segments: Vec<&str> = path.split('/').collect();
    match (method.as_str(), segments.as_slice()) {
        ("GET", ["status"]) => {
            let lineups: Vec<Value> = state
                .lineups
                .lock()
                .unwrap()
                .iter()
                .map(|id| {
                    let modified =
                        LINEUPS.iter().find(|(l, _)| l == id).map(|(_, t)| fixture(t)["metadata"]["modified"].clone());
                    json!({ "lineup": id, "modified": modified, "uri": format!("/20141201/lineups/{id}") })
                })
                .collect();
            (
                200,
                json!({
                    "account": { "expires": *state.expires.lock().unwrap(), "messages": [], "maxLineups": state.max_lineups.load(Ordering::SeqCst) },
                    "lineups": lineups,
                    "lastDataUpdate": "2026-11-27T00:00:00Z",
                    "notifications": [],
                    "systemStatus": [{ "date": "2026-11-01T00:00:00Z", "status": "Online", "message": "No known issues." }],
                    "serverID": "fake",
                    "datetime": date_of(now),
                    "code": 0,
                }),
            )
        }
        _ if lapsed => error(400, 4001, "ACCOUNT_EXPIRED"),
        ("GET", ["available", "countries"]) => (200, fixture(COUNTRIES)),
        ("GET", ["headends"]) => {
            let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
            match (query("country").as_deref(), query("postalcode").as_deref()) {
                (Some("USA"), Some("60030")) => (200, fixture(HEADENDS)),
                (Some("USA"), Some(_)) => (200, json!([])),
                (None, _) => error(400, 2004, "REQUIRED_PARAMETER_MISSING:COUNTRY"),
                (Some(_), _) => error(400, 2050, "INVALID_PARAMETER:COUNTRY"),
            }
        }
        ("GET", ["lineups"]) => {
            let mine = state.lineups.lock().unwrap();
            if mine.is_empty() {
                return error(400, 4102, "NO_LINEUPS");
            }
            let lineups: Vec<Value> = mine
                .iter()
                .map(|id| {
                    let (transport, name) = if id.contains("OTA") { ("Antenna", "Local Over the Air Broadcast") } else { ("Cable", "Comcast Grayslake - Digital") };
                    json!({ "lineup": id, "name": name, "transport": transport, "location": "Grayslake", "uri": format!("/20141201/lineups/{id}") })
                })
                .collect();
            (200, json!({ "code": 0, "serverID": "fake", "datetime": date_of(now), "lineups": lineups }))
        }
        ("GET", ["lineups", id]) => {
            if !state.lineups.lock().unwrap().contains(*id) {
                return error(400, 2102, "UNKNOWN_LINEUP");
            }
            match LINEUPS.iter().find(|(l, _)| l == id) {
                Some((_, text)) => (200, fixture(text)),
                None => error(400, 2101, "LINEUP_NOT_FOUND"),
            }
        }
        (method @ ("PUT" | "DELETE"), ["lineups", id]) => {
            if !LINEUPS.iter().any(|(l, _)| l == id) {
                return error(400, 2105, "INVALID_LINEUP");
            }
            let mut mine = state.lineups.lock().unwrap();
            if method == "PUT" && mine.contains(*id) {
                return error(400, 2100, "DUPLICATE_LINEUP");
            }
            if method == "DELETE" && !mine.contains(*id) {
                return error(400, 2103, "INVALID_LINEUP_DELETE");
            }
            if method == "PUT" && mine.len() >= state.max_lineups.load(Ordering::SeqCst) as usize {
                return error(400, 4101, "MAX_LINEUPS");
            }
            if state.changes_remaining.load(Ordering::SeqCst) <= 0 {
                return error(400, 4100, "MAX_LINEUP_CHANGES_REACHED");
            }
            let left = state.changes_remaining.fetch_sub(1, Ordering::SeqCst) - 1;
            if method == "PUT" {
                mine.insert((*id).to_owned());
            } else {
                mine.remove(*id);
            }
            // The service sends what's left as text on a delete.
            let left = if method == "DELETE" { json!(left.to_string()) } else { json!(left) };
            (
                200,
                json!({ "response": "OK", "code": 0, "serverID": "fake", "message": "Done.", "changesRemaining": left, "datetime": date_of(now) }),
            )
        }
        ("POST", ["schedules", "md5"]) => {
            let asked: Vec<Value> = serde_json::from_slice(body).unwrap_or_default();
            let mut answer = serde_json::Map::new();
            for station in asked {
                let id = station["stationID"].as_str().unwrap_or_default().to_owned();
                let mut days = serde_json::Map::new();
                for date in station["date"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let md5 = day_md5(state, &id, date);
                    days.insert(
                        date.to_owned(),
                        json!({ "code": 0, "message": "OK", "lastModified": "2026-11-26T12:00:00Z", "md5": md5 }),
                    );
                }
                answer.insert(id, Value::Object(days));
            }
            (200, Value::Object(answer))
        }
        ("POST", ["schedules"]) => {
            let asked: Vec<Value> = serde_json::from_slice(body).unwrap_or_default();
            let programs: Vec<Value> = serde_json::from_str(PROGRAMS).unwrap();
            let md5_of = |id: &str| programs.iter().find(|p| p["programID"] == id).map(|p| p["md5"].clone());
            let mut answer = Vec::new();
            for station in asked {
                let id = station["stationID"].as_str().unwrap_or_default().to_owned();
                for date in station["date"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let changed =
                        state.versions.lock().unwrap().get(&(id.clone(), date.to_owned())).copied().unwrap_or(0) > 0;
                    let airings: Vec<Value> = DAY
                        .iter()
                        .enumerate()
                        .map(|(n, program)| {
                            let program = if changed && n == DAY.len() - 1 { CHANGED } else { program };
                            json!({
                                "programID": program,
                                "airDateTime": format!("{date}T{:02}:00:00Z", n * 6),
                                "duration": 6 * 60 * 60,
                                "md5": md5_of(program),
                                "new": program == CHANGED,
                                "liveTapeDelay": if program.starts_with("SP") { "Live" } else { "Tape" },
                                "audioProperties": ["stereo", "cc"],
                                "ratings": [{ "body": "USA Parental Rating", "code": "TVPG" }],
                            })
                        })
                        .collect();
                    answer.push(json!({
                        "stationID": id,
                        "programs": airings,
                        "metadata": { "modified": "2026-11-26T12:00:00Z", "md5": day_md5(state, &id, date), "startDate": date },
                    }));
                }
            }
            (200, Value::Array(answer))
        }
        ("POST", ["programs"]) => {
            let asked: Vec<String> = serde_json::from_slice(body).unwrap_or_default();
            let programs: Vec<Value> = serde_json::from_str(PROGRAMS).unwrap();
            let answer: Vec<Value> = asked
                .iter()
                .map(|id| {
                    programs
                        .iter()
                        .find(|p| p["programID"] == id.as_str())
                        .cloned()
                        .unwrap_or_else(|| json!({ "programID": id, "code": 6000, "message": "INVALID_PROGRAMID" }))
                })
                .collect();
            (200, Value::Array(answer))
        }
        _ => error(404, 4000, "INVALID_ENDPOINT"),
    }
}

fn day_md5(state: &State, station: &str, date: &str) -> String {
    let version = state.versions.lock().unwrap().get(&(station.to_owned(), date.to_owned())).copied().unwrap_or(0);
    format!("{station}{}v{version}", date.replace('-', ""))
}
