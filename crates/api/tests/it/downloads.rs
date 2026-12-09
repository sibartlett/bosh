//! Converted downloads through the API (playback.md#converted-downloads),
//! against a server with one film and a fake transcoder that converts at
//! once: two profiles asking for the same at the same size share one file
//! and one conversion, each device collects it in checked chunks at a
//! keyed address, and the file goes once both have it; a profile that
//! loses the work or its Downloads limit is refused the next chunk and
//! told to remove the copy at its check-in; what was played offline is
//! kept only where it's newer; and clearing up: a file nobody collects
//! goes after the grace period, its download waiting for its device, the
//! budget evicts the oldest file no device is collecting, and ended
//! downloads go after 30 days.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, Auth, Viewer};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use transcoder_api::{
    API_VERSION, Capabilities, ConversionState, ConversionStatus, JobRequest, Limits, MediaInfo, MediaStream,
    StreamKind, SubtitleRequest, TranscoderInfo,
};
use uuid::Uuid;

pub(crate) const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
pub(crate) const ALEX: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
pub(crate) const SAMS_PHONE: Uuid = Uuid::from_u128(0xa);
pub(crate) const ALEXS_TABLET: Uuid = Uuid::from_u128(0xb);
const TOKEN: &str = "fake-token";
/// The converted file: two whole chunks and a bit.
const CONVERTED: usize = 2 * 8 * 1024 * 1024 + 1000;

/// Who asks: `x-viewer: alex`, else Sam.
struct ByHeader;

impl Auth for ByHeader {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let alex = headers.get("x-viewer").is_some_and(|v| v == "alex");
        Box::pin(std::future::ready(Some(if alex { ALEX } else { SAM })))
    }
}

/// A transcoder that converts each file at once, and counts them.
#[derive(Clone, Default)]
struct Fake {
    conversions: Arc<Mutex<Vec<JobRequest>>>,
    deleted: Arc<Mutex<Vec<String>>>,
}

fn converted() -> Vec<u8> {
    (0..CONVERTED).map(|n| (n % 253) as u8).collect()
}

impl Fake {
    async fn serve(self) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/v1/info", get(info))
            .route("/v1/conversions", post(convert))
            .route("/v1/conversions/{id}", get(status).delete(delete))
            .route("/v1/conversions/{id}/file", get(file))
            .route("/v1/subtitles", post(subtitles))
            .with_state(self);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    }
}

async fn info() -> Response {
    Json(TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: "0.0.0".into(),
        api_version: API_VERSION,
        capabilities: Capabilities { ffmpeg_available: true, ffprobe_available: true, ..Capabilities::default() },
        limits: Limits { max_jobs: 4, max_hw_jobs: 0 },
        ..TranscoderInfo::default()
    })
    .into_response()
}

fn done(id: &str) -> ConversionStatus {
    ConversionStatus {
        id: id.into(),
        state: ConversionState::Done,
        progress: 1.0,
        duration_ms: 600_000,
        size: Some(CONVERTED as u64),
        ..ConversionStatus::default()
    }
}

async fn convert(State(fake): State<Fake>, Json(request): Json<JobRequest>) -> Response {
    let mut conversions = fake.conversions.lock().unwrap();
    conversions.push(request);
    Json(done(&format!("c{}", conversions.len()))).into_response()
}

async fn status(Path(id): Path<String>) -> Response {
    Json(done(&id)).into_response()
}

async fn delete(State(fake): State<Fake>, Path(id): Path<String>) -> StatusCode {
    fake.deleted.lock().unwrap().push(id);
    StatusCode::NO_CONTENT
}

async fn file() -> Response {
    converted().into_response()
}

async fn subtitles(Json(request): Json<SubtitleRequest>) -> Response {
    format!("WEBVTT\n\n00:00.000 --> 00:01.000\nTrack {}\n", request.stream_index.unwrap_or(-1)).into_response()
}

pub(crate) struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    pub(crate) api: Api,
    pub(crate) db: db::Db,
    pub(crate) context: Context,
    pub(crate) work: Uuid,
    copy: Uuid,
    fake: Fake,
    conversions: std::path::PathBuf,
    pub(crate) clock: Arc<ManualClock>,
    playback: playback::Playback,
    downloads: playback::Downloads,
}

/// A server with one film, an MKV of H.264 at 1080p with English and
/// French audio and English subtitles in SubRip, scanned and probed; two
/// accounts, Sam's and Alex's, both allowed downloads; and a fake
/// transcoder.
pub(crate) async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    for (viewer, name) in [(SAM, "sam"), (ALEX, "alex")] {
        let mut tx = db.write().await.unwrap();
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(viewer.account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, 3, 1, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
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
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let film = media.path().join("Heat (1995).mkv");
    std::fs::write(&film, vec![7u8; 10_000]).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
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
    let stream = |index, kind, codec: &str, language: Option<&str>| MediaStream {
        index,
        kind,
        codec: codec.into(),
        language: language.map(str::to_owned),
        ..MediaStream::default()
    };
    let info = MediaInfo {
        container: Some("matroska".into()),
        duration_ms: Some(600_000),
        streams: vec![
            MediaStream { width: Some(1920), height: Some(1080), ..stream(0, StreamKind::Video, "h264", None) },
            MediaStream { channels: Some(6), default: true, ..stream(1, StreamKind::Audio, "ac3", Some("eng")) },
            MediaStream { channels: Some(2), ..stream(2, StreamKind::Audio, "aac", Some("fre")) },
            stream(3, StreamKind::Subtitle, "subrip", Some("eng")),
        ],
        ..MediaInfo::default()
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies").fetch_one(db.read()).await.unwrap();
    let fake = Fake::default();
    let addr = fake.clone().serve().await;
    let transcoder = playback::Transcoder::connect(format!("http://{addr}/").parse().unwrap(), TOKEN).await.unwrap();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::fixed(transcoder),
    );
    let conversions = dir.path().join("conversions");
    let downloads = playback::Downloads::new(playback.clone(), conversions.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone())
        .handler(downloads.handler())
        .capacity(playback::downloads::TRANSCODER_SLOT, playback::downloads::AT_ONCE)
        .build();
    downloads.set_jobs(jobs.clone());
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api = Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs, Arc::new(ByHeader))
        .with_playback(playback.clone())
        .with_downloads(downloads.clone());
    // Downloads are off until allowed.
    for viewer in [SAM, ALEX] {
        let limits = limits::Limits { downloads: true, ..limits::Limits::default() };
        api.seer().limits().set(viewer.profile, limits).await.unwrap();
    }
    Server { _dir: dir, _media: media, api, db, context, work, copy, fake, conversions, clock, playback, downloads }
}

impl Server {
    pub(crate) async fn send(
        &self,
        who: &str,
        method: Method,
        uri: &str,
        body: Option<Value>,
        range: Option<&str>,
    ) -> Response {
        let mut request =
            Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-viewer", who);
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    pub(crate) async fn device(&self, who: &str, device: Uuid, name: &str) {
        let body = json!({ "name": name, "keeps_downloads": true });
        let answer = self.send(who, Method::PUT, &format!("/api/v1/devices/{device}"), Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    }

    pub(crate) async fn ask(&self, who: &str, device: Uuid) -> Response {
        let body =
            json!({ "works": [self.work], "size": "1080p", "audio": "fr", "subtitles": ["en"], "device": device });
        self.send(who, Method::POST, "/api/v1/conversions", Some(body), None).await
    }

    /// Asks for the film at `size` for Sam's phone: the download's id.
    async fn ask_size(&self, size: &str) -> String {
        let body = json!({ "works": [self.work], "size": size, "device": SAMS_PHONE });
        let answer = self.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned()
    }

    /// Waits for one of Sam's downloads to be in `state`: the list.
    async fn until(&self, download: &str, state: &str) -> Value {
        for _ in 0..200 {
            let list = self.list("sam").await;
            if self.state_of(&list, download) == state {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never {state}: {}", self.list("sam").await);
    }

    fn state_of(&self, list: &Value, download: &str) -> String {
        let found = list["downloads"].as_array().unwrap().iter().find(|d| d["id"] == download);
        found.map_or_else(String::new, |d| d["state"].as_str().unwrap().to_owned())
    }

    pub(crate) async fn list(&self, who: &str) -> Value {
        json(self.send(who, Method::GET, "/api/v1/conversions", None, None).await).await
    }

    pub(crate) async fn check_in(&self, who: &str, device: Uuid) -> Value {
        let answer = self.send(who, Method::GET, &format!("/api/v1/devices/{device}/downloads"), None, None).await;
        assert_eq!(answer.status(), StatusCode::OK);
        json(answer).await
    }

    async fn report(&self, who: &str, device: Uuid, download: &str, state: &str) -> StatusCode {
        let uri = format!("/api/v1/devices/{device}/downloads/{download}");
        self.send(who, Method::PUT, &uri, Some(json!({ "state": state })), None).await.status()
    }

    /// Waits for `who`'s downloads all to be ready.
    pub(crate) async fn ready(&self, who: &str) -> Value {
        for _ in 0..200 {
            let list = self.list(who).await;
            let downloads = list["downloads"].as_array().unwrap();
            if !downloads.is_empty() && downloads.iter().all(|d| d["state"] == "ready") {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never ready: {}", self.list(who).await);
    }

    /// Fetches a download's file chunk by chunk, checking each against
    /// its hash: the whole file.
    pub(crate) async fn collect(&self, file: &Value) -> Vec<u8> {
        let url = file["url"].as_str().unwrap();
        let chunk = file["chunk_bytes"].as_u64().unwrap();
        let size = file["bytes"].as_u64().unwrap();
        let mut whole = Vec::new();
        for (n, hash) in file["chunks"].as_array().unwrap().iter().enumerate() {
            let start = n as u64 * chunk;
            let end = (start + chunk).min(size) - 1;
            // A keyed address takes no cookie: anyone holding it.
            let answer = self.send("nobody", Method::GET, url, None, Some(&format!("bytes={start}-{end}"))).await;
            assert_eq!(answer.status(), StatusCode::PARTIAL_CONTENT);
            let bytes = answer.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(hex(&Sha256::digest(&bytes)), hash.as_str().unwrap(), "chunk {n} is as its hash says");
            whole.extend_from_slice(&bytes);
        }
        assert_eq!(whole.len() as u64, size);
        whole
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

fn files_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn two_profiles_share_one_conversion_and_the_file_goes_once_both_collected_it() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("alex", ALEXS_TABLET, "iPad, Safari").await;
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1, "an account sees its own devices alone");
    assert_eq!(devices["devices"][0]["name"], "iPhone, Safari");

    // A device of another account isn't a target.
    assert_eq!(s.ask("sam", ALEXS_TABLET).await.status(), StatusCode::NOT_FOUND);
    let asked = s.ask("sam", SAMS_PHONE).await;
    assert_eq!(asked.status(), StatusCode::CREATED);
    let asked = json(asked).await;
    assert_eq!(asked["downloads"][0]["size"], "1080p");
    assert_eq!(s.ask("alex", ALEXS_TABLET).await.status(), StatusCode::CREATED);

    let sams = s.ready("sam").await;
    s.ready("alex").await;
    let conversions = s.fake.conversions.lock().unwrap().clone();
    assert_eq!(conversions.len(), 1, "one conversion for both");
    let request = &conversions[0];
    assert_eq!(request.audio.as_ref().and_then(|a| a.stream_index), Some(2), "the French track, as asked");
    assert_eq!(request.audio.as_ref().and_then(|a| a.channels), Some(2), "stereo");
    assert_eq!(request.video.as_ref().and_then(|v| v.max_height), Some(1080));
    assert!(request.subtitle.is_none(), "a text subtitle comes beside, not burned in");

    // Sam's phone collects it, checking each chunk.
    let sams_download = sams["downloads"][0]["id"].as_str().unwrap().to_owned();
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let entry = &check_in["downloads"][0];
    assert_eq!(entry["action"], "collect");
    let file = &entry["file"];
    assert_eq!(file["bytes"], CONVERTED);
    assert_eq!(file["chunks"].as_array().unwrap().len(), 3);
    assert_eq!(file["subtitles"][0]["track"], 3);
    assert_eq!(file["subtitles"][0]["language"], "eng", "as the rest of playback names languages");
    let vtt = s.send("nobody", Method::GET, file["subtitles"][0]["url"].as_str().unwrap(), None, None).await;
    assert_eq!(vtt.status(), StatusCode::OK);
    assert_eq!(s.collect(file).await, converted());
    let collecting = s.list("sam").await;
    assert_eq!(collecting["downloads"][0]["state"], "collecting", "from its first chunk");
    assert_eq!(s.report("sam", SAMS_PHONE, &sams_download, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(s.list("sam").await["downloads"][0]["state"], "on_device");
    assert!(files_in(&s.conversions).iter().any(|f| f.ends_with(".mp4")), "Alex's tablet hasn't collected it yet");
    // The key of a download on its device opens nothing any more.
    let again = s.send("nobody", Method::GET, file["url"].as_str().unwrap(), None, None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);

    // Another device of Sam's account isn't given it.
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "keep");

    // Alex's tablet collects it too: then it goes from the server.
    let alexs = s.check_in("alex", ALEXS_TABLET).await;
    let alexs_download = alexs["downloads"][0]["download"]["id"].as_str().unwrap().to_owned();
    assert_eq!(s.collect(&alexs["downloads"][0]["file"]).await, converted());
    assert_eq!(s.report("alex", ALEXS_TABLET, &alexs_download, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(files_in(&s.conversions), Vec::<String>::new(), "the file and its subtitles go");

    // Removed on Sam's phone by the person: it's listed as ended.
    assert_eq!(s.report("sam", SAMS_PHONE, &sams_download, "removed").await, StatusCode::NO_CONTENT);
    assert_eq!(s.list("sam").await["downloads"][0]["state"], "expired");
    // Another profile's download is never reached.
    assert_eq!(s.report("sam", SAMS_PHONE, &alexs_download, "removed").await, StatusCode::NOT_FOUND);
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{alexs_download}"), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_loses_its_downloads_limit_is_refused_the_next_chunk_and_told_to_remove_it() {
    let s = server().await;
    let me = json(s.send("sam", Method::GET, "/api/v1/me", None, None).await).await;
    assert_eq!(me["profile"]["downloads"], true, "who's signed in says it may download: {me}");
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("sam").await;
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let file = check_in["downloads"][0]["file"].clone();
    let url = file["url"].as_str().unwrap();
    let first = s.send("nobody", Method::GET, url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);

    let limits = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, limits).await.unwrap();
    let me = json(s.send("sam", Method::GET, "/api/v1/me", None, None).await).await;
    assert_eq!(me["profile"]["downloads"], false, "nor, now, that it may: {me}");
    let next = s.send("nobody", Method::GET, url, None, Some("bytes=100-199")).await;
    assert_eq!(next.status(), StatusCode::NOT_FOUND, "refused at the next chunk");
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "remove");
    assert_eq!(check_in["downloads"][0]["download"]["state"], "failed");
    assert_eq!(check_in["downloads"][0]["download"]["error"], "not_allowed");
    assert_eq!(files_in(&s.conversions), Vec::<String>::new(), "no one needs the file");
    // Nor can it ask for more.
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_loses_the_work_is_told_to_remove_what_its_device_has() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    let sams = s.ready("sam").await;
    let download = sams["downloads"][0]["id"].as_str().unwrap().to_owned();
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    s.collect(&check_in["downloads"][0]["file"]).await;
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "on_device").await, StatusCode::NO_CONTENT);

    let limits = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, limits).await.unwrap();
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "remove");
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "removed").await, StatusCode::NO_CONTENT);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "none", "listed, failed, with nothing left to do");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_has_twenty_downloads_waiting_at_most_and_one_cancelled_frees_its_place() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let any = json!({ "works": [s.work], "size": "360p", "device": "any" });
    let mut ids = Vec::new();
    for size in ["1080p", "720p", "540p", "360p"] {
        let body = json!({ "works": [s.work], "size": size, "device": "any" });
        let answer = s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        ids.push(json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned());
    }
    for _ in 4..20 {
        let answer = s.send("sam", Method::POST, "/api/v1/conversions", Some(any.clone()), None).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
    }
    let over = s.send("sam", Method::POST, "/api/v1/conversions", Some(any.clone()), None).await;
    assert_eq!(over.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(json(over).await["code"], "limit_reached");
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{}", ids[0]), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
    let again = s.send("sam", Method::POST, "/api/v1/conversions", Some(any), None).await;
    assert_eq!(again.status(), StatusCode::CREATED);
    // Four sizes, four files: the rest share the 360p one.
    s.ready("sam").await;
    assert!(s.fake.conversions.lock().unwrap().len() <= 4);
    // For any of the account's devices: the first to check in takes them.
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert!(check_in["downloads"].as_array().unwrap().iter().all(|d| d["action"] == "collect"));
    assert_eq!(s.list("sam").await["downloads"][0]["collector"], SAMS_PHONE.to_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_played_offline_is_kept_only_where_its_newer() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let now = 1_795_000_000_000_i64;
    let played = |position: i64, at: i64| json!({ "plays": [{ "work": s.work, "copy": s.copy, "position_ms": position, "played_ms": 60_000, "at": at }] });
    let uri = format!("/api/v1/devices/{SAMS_PHONE}/played");
    let kept = json(s.send("sam", Method::POST, &uri, Some(played(300_000, now - 60_000)), None).await).await;
    assert_eq!(kept["kept"], 1);
    // An older report, sent later, doesn't undo it.
    let older = json(s.send("sam", Method::POST, &uri, Some(played(100_000, now - 120_000)), None).await).await;
    assert_eq!(older["kept"], 0);
    s.clock.advance(Duration::from_secs(60));
    // Past 90 %, later: watched, and a play in History.
    let watched = json(s.send("sam", Method::POST, &uri, Some(played(590_000, now + 30_000)), None).await).await;
    assert_eq!(watched["kept"], 1);
    let work = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
    assert_eq!(work["watched"], true, "{work}");
    // Too many at once is refused.
    let many: Vec<Value> =
        (0..501).map(|_| json!({ "work": s.work, "copy": s.copy, "position_ms": 1, "at": now })).collect();
    let refused = s.send("sam", Method::POST, &uri, Some(json!({ "plays": many })), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[tokio::test(flavor = "multi_thread")]
async fn a_file_nobody_collects_goes_after_the_grace_period_and_its_download_waits_for_its_device() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let download = s.ask_size("720p").await;
    s.ready("sam").await;
    assert!(files_in(&s.conversions).iter().any(|f| f.ends_with(".mp4")));

    // Six days on, it's kept.
    s.clock.advance(6 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 0);
    assert_eq!(s.list("sam").await["downloads"][0]["state"], "ready");

    // Past seven days, it goes, and its download waits for its device.
    s.clock.advance(DAY + Duration::from_secs(60));
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 1);
    let list = s.list("sam").await;
    assert_eq!(list["downloads"][0]["state"], "waiting");
    assert!(list["downloads"][0]["bytes"].is_null(), "no file to tell the size of");
    assert_eq!(files_in(&s.conversions), Vec::<String>::new(), "the file and its subtitles go");

    // Its device checks in: it's made again, and collected.
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "wait");
    let state = check_in["downloads"][0]["download"]["state"].as_str().unwrap().to_owned();
    assert!(state == "queued" || state == "converting", "back in the queue: {state}");
    s.until(&download, "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2, "converted again");
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(s.collect(&check_in["downloads"][0]["file"]).await, converted());
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(files_in(&s.conversions), Vec::<String>::new(), "collected: it goes");

    // Ended, it's listed for 30 days, then removed.
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "removed").await, StatusCode::NO_CONTENT);
    assert_eq!(s.list("sam").await["downloads"][0]["state"], "expired");
    s.clock.advance(29 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().ended, 0);
    assert_eq!(s.list("sam").await["downloads"].as_array().unwrap().len(), 1);
    s.clock.advance(2 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().ended, 1);
    assert_eq!(s.list("sam").await["downloads"].as_array().unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_budget_evicts_the_oldest_file_no_device_is_collecting() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // Three files, a minute apart: the oldest being collected.
    let mut asked = Vec::new();
    for size in ["360p", "540p", "720p"] {
        let id = s.ask_size(size).await;
        s.until(&id, "ready").await;
        asked.push(id);
        s.clock.advance(Duration::from_secs(60));
    }
    let [collecting, oldest, newest] = <[String; 3]>::try_from(asked).unwrap();
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let entries = check_in["downloads"].as_array().unwrap();
    assert_eq!(entries[0]["download"]["id"], collecting.as_str(), "the oldest asked first");
    let url = entries[0]["file"]["url"].as_str().unwrap();
    let first = s.send("nobody", Method::GET, url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);
    let oldest_url = entries[1]["file"]["url"].as_str().unwrap().to_owned();
    // As big as real ones: the 2 GB budget full.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE download_files SET bytes = CASE size WHEN '360p' THEN 100000000 ELSE 950000000 END
         WHERE state = 'ready'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.playback.change_settings(|settings| settings.conversions_budget_gb = 2).await.unwrap();

    // Another file won't fit beside them (it's guessed at no more than its
    // copy, 10 kB here): the oldest file no device is collecting goes
    // first, and that's room enough.
    let biggest = s.ask_size("1080p").await;
    let list = s.until(&biggest, "ready").await;
    assert_eq!(s.state_of(&list, &collecting), "collecting", "never one being fetched");
    assert_eq!(s.state_of(&list, &oldest), "waiting");
    assert_eq!(s.state_of(&list, &newest), "ready");
    let mp4s = files_in(&s.conversions).into_iter().filter(|f| f.ends_with(".mp4")).count();
    assert_eq!(mp4s, 3);
    let gone = s.send("nobody", Method::GET, &oldest_url, None, None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND, "its key opens nothing");

    // The queue, as Activity lists it: every one still on the server.
    let queue = s.downloads.queue(&[SAM.profile]).await.unwrap();
    let states: Vec<&str> = queue.iter().map(|d| d.state.as_str()).collect();
    assert_eq!(states, ["collecting", "waiting", "ready", "ready"]);
    assert_eq!(queue[0].device.as_ref().map(|(_, name)| name.as_str()), Some("iPhone, Safari"));
    assert_eq!(queue[0].fetched, Some(100), "as far as its device asked");
    assert!(s.downloads.queue(&[ALEX.profile]).await.unwrap().is_empty(), "only the profiles the caller sees");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_a_new_download_joined_has_its_own_grace_period() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = s.ask_size("720p").await;
    s.until(&first, "ready").await;
    s.clock.advance(6 * DAY);
    // The same again, for any of Sam's devices: it joins the file, ready.
    let body = json!({ "works": [s.work], "size": "720p", "device": "any" });
    let answer = s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await;
    let second = json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(s.state_of(&s.list("sam").await, &second), "ready");

    s.clock.advance(DAY + Duration::from_secs(60));
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 0, "seven days from the newest download");
    s.clock.advance(6 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 1);
    let list = s.list("sam").await;
    assert_eq!((s.state_of(&list, &first), s.state_of(&list, &second)), ("waiting".into(), "waiting".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_on_a_device_that_went_quiet_expire_and_a_canceled_one_goes() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let kept = s.ask_size("720p").await;
    let canceled = s.ask_size("360p").await;
    s.until(&kept, "ready").await;
    s.until(&canceled, "ready").await;
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    for entry in check_in["downloads"].as_array().unwrap() {
        s.collect(&entry["file"]).await;
        let id = entry["download"]["id"].as_str().unwrap();
        assert_eq!(s.report("sam", SAMS_PHONE, id, "on_device").await, StatusCode::NO_CONTENT);
    }
    // Cancelled on the phone, which is to be told at its next check-in.
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{canceled}"), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);

    // The phone never checks in again.
    s.clock.advance(29 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().expired, 0);
    s.clock.advance(2 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().expired, 1);
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &kept), "expired", "the phone let it go");
    assert_eq!(s.state_of(&list, &canceled), "", "the canceled one goes");
}
