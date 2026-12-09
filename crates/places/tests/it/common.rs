//! A server standing in for db-ip.com, a clock to move, and Places on a
//! fresh database.

use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Budget, Limits, OutsideClient, Reach, Redactor};
use places::testing::TestList;
use places::{Home, Options, Places, Subnet};
use tempfile::TempDir;
use url::Url;

/// 2026-12-03, noon UTC.
pub const DEC_3: u64 = 1_796_299_200;
pub const DAY: Duration = Duration::from_secs(86_400);
pub const HOUR: Duration = Duration::from_secs(3_600);

/// What the stand-in answers, by file name.
#[derive(Clone, Default)]
pub struct Served(pub Arc<Mutex<HashMap<String, Answer>>>);

#[derive(Clone)]
pub enum Answer {
    File(Vec<u8>),
    Status(u16),
}

impl Served {
    pub fn list(&self, month: &str, list: &TestList) {
        self.set(month, Answer::File(gzip(&list.bytes())));
    }

    pub fn set(&self, month: &str, answer: Answer) {
        self.0.lock().unwrap().insert(format!("dbip-country-lite-{month}.mmdb.gz"), answer);
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(bytes).unwrap();
    gz.finish().unwrap()
}

async fn answer(State(served): State<Served>, Path(name): Path<String>) -> Response {
    match served.0.lock().unwrap().get(&name).cloned() {
        Some(Answer::File(bytes)) => bytes.into_response(),
        Some(Answer::Status(code)) => StatusCode::from_u16(code).unwrap().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub struct Setup {
    pub places: Places,
    pub clock: Arc<ManualClock>,
    pub served: Served,
    pub dir: TempDir,
    pub db: db::Db,
    pub context: Context,
    pub addr: SocketAddr,
}

/// The server's home network in the tests: 192.168.1.0/24.
pub fn home() -> Home {
    Home {
        subnets: vec![Subnet { address: "192.168.1.10".parse().unwrap(), prefix: 24 }],
        bridged: false,
        ..Home::default()
    }
}

pub async fn setup() -> Setup {
    setup_with(None).await
}

pub async fn setup_with(config_file: Option<std::path::PathBuf>) -> Setup {
    let served = Served::default();
    let router = axum::Router::new().route("/free/{name}", axum::routing::get(answer)).with_state(served.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    let clock = Arc::new(ManualClock::new(UNIX_EPOCH + Duration::from_secs(DEC_3)));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let places = places_on(&context, &db, &dir, addr, config_file).await;
    Setup { places, clock, served, dir, db, context, addr }
}

/// Places as the server makes them at start, on `db` and `dir`.
pub async fn places_on(
    context: &Context,
    db: &db::Db,
    dir: &TempDir,
    addr: SocketAddr,
    config_file: Option<std::path::PathBuf>,
) -> Places {
    let budget = Budget::new(context.clone(), Limits::default());
    let http =
        OutsideClient::pinned(context.clone(), Reach::Public, budget, Redactor::default(), &[("download.test", addr)])
            .unwrap();
    let options = Options {
        folder: dir.path().join("places"),
        config_file,
        base: Url::parse(&format!("http://download.test:{}/free/", addr.port())).unwrap(),
        home: Some(home()),
    };
    let places = Places::new(context.clone(), db.clone(), http, options);
    places.load().await.unwrap();
    places
}

pub fn ip(s: &str) -> std::net::IpAddr {
    s.parse().unwrap()
}

/// A list made in `month` ("2026-12"), on its 2nd, as DB-IP's are.
pub fn made(month: &str) -> u64 {
    let (y, m) = month.split_once('-').unwrap();
    let date = context::jiff::civil::date(y.parse().unwrap(), m.parse().unwrap(), 2);
    u64::try_from(date.duration_since(context::jiff::civil::date(1970, 1, 1)).as_secs()).unwrap()
}
