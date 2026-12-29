//! Converted downloads through the API (playback.md#converted-downloads),
//! against a server with one film and a fake transcoder that converts at
//! once: two profiles asking for the same at the same size share one file
//! and one conversion, each device collects it in checked chunks at a
//! keyed address, and the file is kept once both have it, for another
//! download of the same to take without a second conversion; a profile that
//! loses the work or its Downloads limit is refused the next chunk and
//! told to remove the copy at its check-in; what was played offline is
//! kept only where it's newer; and clearing up: a file nobody collects
//! goes after the grace period, its download waiting for its device, the
//! budget evicts the oldest file no device is collecting, kept files go
//! first, for the budget, the disk and after 30 days, and ended downloads
//! go after 30 days.

#![allow(clippy::unwrap_used)]

mod low_disk;
mod original;
mod progressive;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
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
    SUBTITLES_COMPLETE_HEADER, StreamKind, SubtitleRequest, TranscoderInfo,
};
use uuid::Uuid;

use crate::Served;
use crate::told::told_until;

pub(crate) const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
pub(crate) const ALEX: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
pub(crate) const SAMS_PHONE: Uuid = Uuid::from_u128(0xa);
pub(crate) const ALEXS_TABLET: Uuid = Uuid::from_u128(0xb);
const SAMS_LAPTOP: Uuid = Uuid::from_u128(0xc);
/// Another of Sam's profiles, not the main one.
pub(crate) const SAMS_KID: Viewer = Viewer { account: SAM.account, profile: Uuid::from_u128(5), admin: false };
/// An administrator's profile of Sam's account, not the main one.
const SAMS_ADMIN: Viewer = Viewer { account: SAM.account, profile: Uuid::from_u128(6), admin: true };
const TOKEN: &str = "fake-token";
/// The converted file: one chunk, small enough to make and collect many
/// times.
const CONVERTED: usize = 100_000;
/// One of two whole chunks and a bit, for the tests of collecting them.
const THREE_CHUNKS: usize = 2 * 8 * 1024 * 1024 + 1000;
/// How often a conversion is asked how far it has come, and a test looks.
const LOOK_EVERY: Duration = Duration::from_millis(10);

/// Who asks: `x-viewer: alex`, `kid` or `sams-admin`, else Sam.
struct ByHeader;

impl Auth for ByHeader {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(async move { Some(self.signed_in(headers).await?.0) })
    }

    /// `x-session`, a session's id, where it's sent.
    fn signed_in<'a>(&'a self, headers: &'a HeaderMap) -> api::SignedInAs<'a> {
        let viewer = match headers.get("x-viewer").and_then(|v| v.to_str().ok()) {
            Some("alex") => ALEX,
            Some("kid") => SAMS_KID,
            Some("sams-admin") => SAMS_ADMIN,
            _ => SAM,
        };
        let session = headers.get("x-session").and_then(|v| v.to_str().ok()).and_then(|v| Uuid::parse_str(v).ok());
        Box::pin(std::future::ready(Some((viewer, session))))
    }
}

/// A transcoder that converts each file at once, and counts them.
#[derive(Clone, Default)]
struct Fake {
    /// How large each converted file is.
    size: usize,
    conversions: Arc<Mutex<Vec<JobRequest>>>,
    deleted: Arc<Mutex<Vec<String>>>,
    reprobe: Arc<Mutex<Option<db::Db>>>,
    subtitles: Arc<Mutex<Vec<SubtitleRequest>>>,
    /// What goes wrong next, once each.
    wrong: Arc<Mutex<Vec<Wrong>>>,
    /// Conversions are still under way while this is set.
    busy: Arc<AtomicBool>,
    prefix: Arc<Mutex<Option<(String, usize)>>>,
}

/// What can go wrong with a conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrong {
    /// A read error cuts its film short.
    FilmCut,
    /// A read error cuts its subtitles short.
    SubtitlesCut,
    /// Its subtitles never come.
    SubtitlesHang,
    /// The transcoder is stopping as its subtitles are asked for.
    SubtitlesBusy,
    Film,
    Restart,
}

impl Fake {
    /// Whether one of `wrongs` is what goes wrong now: it doesn't again.
    fn goes_wrong(&self, wrongs: &[Wrong]) -> Option<Wrong> {
        let mut next = self.wrong.lock().unwrap();
        next.last().is_some_and(|wrong| wrongs.contains(wrong)).then(|| next.pop()).flatten()
    }

    /// A converted file.
    fn converted(&self) -> Vec<u8> {
        let mut file = (0..253).collect::<Vec<u8>>().repeat(self.size.div_ceil(253));
        file.truncate(self.size);
        file
    }

    async fn serve(self) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/v1/info", get(info))
            .route("/v1/conversions", post(convert))
            .route("/v1/conversions/{id}", get(status).delete(delete))
            .route("/v1/conversions/{id}/file", get(file))
            .route("/v1/conversions/{id}/prefix/{attempt}/{start}/{end}", get(progressive::prefix))
            .route("/v1/subtitles", post(subtitles))
            .with_state(self);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    }
}

async fn info() -> Response {
    Json(TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: API_VERSION,
        capabilities: Capabilities { ffmpeg_available: true, ffprobe_available: true, ..Capabilities::default() },
        limits: Limits { max_jobs: 4, max_hw_jobs: 0 },
        ..TranscoderInfo::default()
    })
    .into_response()
}

fn done(id: &str, size: usize) -> ConversionStatus {
    ConversionStatus {
        id: id.into(),
        state: ConversionState::Done,
        progress: 1.0,
        duration_ms: 600_000,
        size: Some(size as u64),
        ..ConversionStatus::default()
    }
}

async fn convert(State(fake): State<Fake>, Json(request): Json<JobRequest>) -> Response {
    let mut conversions = fake.conversions.lock().unwrap();
    conversions.push(request);
    Json(done(&format!("c{}", conversions.len()), fake.size)).into_response()
}

async fn status(State(fake): State<Fake>, Path(id): Path<String>) -> Response {
    if fake.goes_wrong(&[Wrong::Restart]).is_some() {
        return (StatusCode::NOT_FOUND, Json(json!({"code":"not_found","message":"gone"}))).into_response();
    }
    let reprobe = fake.reprobe.lock().unwrap().take();
    if let Some(db) = reprobe {
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE files SET probe = json_set(probe, '$.streams[0].sample_aspect_ratio', '1:1')")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    if let Some(wrong) = fake.goes_wrong(&[Wrong::FilmCut, Wrong::Film]) {
        let unread = wrong == Wrong::FilmCut;
        let error = Some("it went wrong".into());
        return Json(ConversionStatus { id, state: ConversionState::Failed, error, unread, ..Default::default() })
            .into_response();
    }
    let mut status = done(&id, fake.size);
    if fake.busy.load(Ordering::SeqCst) {
        status = ConversionStatus { state: ConversionState::Running, progress: 0.0, size: None, ..status };
    }
    if let Some((attempt, bytes)) = fake.prefix.lock().unwrap().clone() {
        status.attempt = Some(attempt);
        status.available = status.size.unwrap_or(bytes as u64);
    }
    Json(status).into_response()
}

async fn delete(State(fake): State<Fake>, Path(id): Path<String>) -> StatusCode {
    fake.deleted.lock().unwrap().push(id);
    StatusCode::NO_CONTENT
}

async fn file(State(fake): State<Fake>) -> Response {
    fake.converted().into_response()
}

async fn subtitles(State(fake): State<Fake>, Json(request): Json<SubtitleRequest>) -> Response {
    fake.subtitles.lock().unwrap().push(request.clone());
    let whole = match fake.goes_wrong(&[Wrong::SubtitlesCut, Wrong::SubtitlesHang, Wrong::SubtitlesBusy]) {
        Some(Wrong::SubtitlesHang) => std::future::pending().await,
        Some(Wrong::SubtitlesBusy) => {
            let error = json!({ "code": "busy", "message": "the transcoder is shutting down" });
            return (StatusCode::SERVICE_UNAVAILABLE, Json(error)).into_response();
        }
        Some(_) => "0",
        None => "1",
    };
    let text = format!("WEBVTT\n\n00:00.000 --> 00:01.000\nTrack {}\n", request.stream_index.unwrap_or(-1));
    ([(SUBTITLES_COMPLETE_HEADER, whole)], text).into_response()
}

pub(crate) struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    pub(crate) api: Served,
    accounts: accounts::Accounts,
    pub(crate) db: db::Db,
    pub(crate) context: Context,
    pub(crate) work: Uuid,
    copy: Uuid,
    fake: Fake,
    conversions: std::path::PathBuf,
    pub(crate) clock: Arc<ManualClock>,
    playback: playback::Playback,
    pub(crate) downloads: playback::Downloads,
    jobs: jobs::Jobs,
}

/// A disk with room for anything, whatever the real one has.
fn roomy() -> playback::downloads::DiskSpace {
    Arc::new(|_: &std::path::Path| Some((1_000_000_000_000, 2_000_000_000_000)))
}

/// One film, English and French audio, English subtitles and two accounts.
pub(crate) async fn server() -> Server {
    server_converting(CONVERTED).await
}

/// [`server`], whose converted files are `size` bytes.
async fn server_converting(size: usize) -> Server {
    server_with(size, None).await
}

async fn server_with(size: usize, real: Option<(&std::path::Path, playback::Transcoders)>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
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
    if let Some((source, _)) = &real {
        std::fs::copy(source, &film).unwrap();
    } else {
        std::fs::write(&film, vec![7u8; 10_000]).unwrap();
    }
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
    let fake = Fake { size, ..Fake::default() };
    let (transcoders, info) = match real {
        Some((_, transcoders)) => {
            let (info, _) = transcoders.current().unwrap().probe(film.to_str().unwrap()).await.unwrap();
            (transcoders, info)
        }
        None => {
            let addr = fake.clone().serve().await;
            let transcoder =
                playback::Transcoder::connect(format!("http://{addr}/").parse().unwrap(), TOKEN).await.unwrap();
            (playback::Transcoders::fixed(transcoder), info)
        }
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies").fetch_one(db.read()).await.unwrap();
    let playback =
        playback::Playback::new(context.clone(), db.clone(), catalog.clone(), connections.clone(), transcoders);
    let conversions = dir.path().join("conversions");
    let downloads = playback::Downloads::new(playback.clone(), conversions.clone());
    downloads.set_disk_space(roomy());
    downloads.set_look_every(LOOK_EVERY);
    let jobs = jobs::Jobs::builder(context.clone(), db.clone())
        .handler(downloads.handler())
        .capacity(playback::downloads::TRANSCODER_SLOT, playback::downloads::AT_ONCE)
        .build();
    downloads.set_jobs(jobs.clone());
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api =
        Api::new(context.clone(), db.clone(), accounts.clone(), catalog, connections, jobs.clone(), Arc::new(ByHeader))
            .with_playback(playback.clone())
            .with_downloads(downloads.clone());
    // Downloads are off until allowed.
    for viewer in [SAM, ALEX] {
        let limits = limits::Limits { downloads: true, ..limits::Limits::default() };
        api.seer().limits().set(viewer.profile, limits).await.unwrap();
    }
    Server {
        _dir: dir,
        _media: media,
        api: api.into(),
        accounts,
        db,
        context,
        work,
        copy,
        fake,
        conversions,
        clock,
        playback,
        downloads,
        jobs,
    }
}

impl Server {
    async fn execute(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    pub(crate) async fn send(
        &self,
        who: &str,
        method: Method,
        uri: &str,
        body: Option<Value>,
        range: Option<&str>,
    ) -> Response {
        let request =
            Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-viewer", who);
        self.send_built(request, body, range).await
    }

    /// As Sam, signed in with `session`.
    pub(crate) async fn send_in(&self, session: Uuid, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "web")
            .header("x-session", session.to_string());
        self.send_built(request, body, None).await
    }

    async fn send_built(
        &self,
        mut request: axum::http::request::Builder,
        body: Option<Value>,
        range: Option<&str>,
    ) -> Response {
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

    /// Robin: another of Sam's profiles, not the main one, allowed downloads.
    pub(crate) async fn add_kid(&self) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Robin', 3, 0, 0)",
        )
        .bind(SAMS_KID.profile)
        .bind(SAMS_KID.account)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let limits = limits::Limits { downloads: true, ..limits::Limits::default() };
        self.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    }

    pub(crate) async fn device(&self, who: &str, device: Uuid, name: &str) {
        let body = json!({ "name": name, "keeps_downloads": true });
        let answer = self.send(who, Method::PUT, &format!("/api/v1/devices/{device}"), Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    }

    pub(crate) async fn ask(&self, who: &str, device: Uuid) -> Response {
        let body = json!({ "works": [self.work], "size": "1080p", "audio": "fr", "subtitles": ["en"], "device": device, "from": device });
        self.send(who, Method::POST, "/api/v1/conversions", Some(body), None).await
    }

    /// Asks for the film at `size` for Sam's phone, from it: the
    /// download's id.
    async fn ask_size(&self, size: &str) -> String {
        self.ask_size_for(SAMS_PHONE, size).await["id"].as_str().unwrap().to_owned()
    }

    /// Asks for the film at `size` for one of Sam's devices, from his
    /// phone: the download as listed.
    async fn ask_size_for(&self, device: Uuid, size: &str) -> Value {
        let body = json!({ "works": [self.work], "size": size, "device": device, "from": SAMS_PHONE });
        let answer = self.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        json(answer).await["downloads"][0].clone()
    }

    /// Waits for one of Sam's downloads to be in `state`: the list.
    async fn until(&self, download: &str, state: &str) -> Value {
        for _ in 0..2_000 {
            let list = self.list("sam").await;
            if self.state_of(&list, download) == state {
                return list;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
        panic!("never {state}: {}", self.list("sam").await);
    }

    /// Waits for `count` runs `filter` finds to be kept: a run is, once its job has ended.
    async fn until_runs(&self, filter: &jobs::RunFilter, count: usize) -> Vec<jobs::Run> {
        for _ in 0..2_000 {
            let runs = self.jobs.runs(filter, 200).await.unwrap();
            if runs.len() == count {
                return runs;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{count} runs were never kept");
    }

    /// Waits for `count` jobs to have failed once.
    async fn tried(&self, count: usize) {
        for _ in 0..2_000 {
            let jobs = self.jobs.list(9).await.unwrap();
            if jobs.iter().filter(|job| job.attempts == 1 && !job.running).count() == count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never {count} tried");
    }

    /// Waits for `conversions/` to hold just `files`.
    async fn holds(&self, files: &[String]) {
        for _ in 0..1_000 {
            if files_in(&self.conversions) == files {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(files_in(&self.conversions), files);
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

    /// Collects every download `who`'s `device` is told to, each reported
    /// on the device.
    async fn collect_all(&self, who: &str, device: Uuid) {
        let check_in = self.check_in(who, device).await;
        for entry in check_in["downloads"].as_array().unwrap() {
            if entry["action"] != "collect" {
                continue;
            }
            self.collect(&entry["file"]).await;
            let id = entry["download"]["id"].as_str().unwrap();
            assert_eq!(self.report(who, device, id, "on_device").await, StatusCode::NO_CONTENT);
        }
    }

    async fn report(&self, who: &str, device: Uuid, download: &str, state: &str) -> StatusCode {
        let uri = format!("/api/v1/devices/{device}/downloads/{download}");
        self.send(who, Method::PUT, &uri, Some(json!({ "state": state })), None).await.status()
    }

    /// Waits for `who`'s downloads all to be ready.
    pub(crate) async fn ready(&self, who: &str) -> Value {
        for _ in 0..2_000 {
            let list = self.list(who).await;
            let downloads = list["downloads"].as_array().unwrap();
            if !downloads.is_empty() && downloads.iter().all(|d| d["state"] == "ready") {
                return list;
            }
            tokio::time::sleep(LOOK_EVERY).await;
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

/// How many files are kept, no download needing them.
async fn kept(s: &Server) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM download_files WHERE kept IS NOT NULL")
        .fetch_one(s.db.read())
        .await
        .unwrap()
}

/// The bytes the files in `folder` take.
fn bytes_in(folder: &std::path::Path) -> u64 {
    std::fs::read_dir(folder)
        .map(|entries| entries.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0)
}

fn files_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_keeps_a_newer_probe_when_the_file_changed_during_conversion() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "Phone").await;
    *s.fake.reprobe.lock().unwrap() = Some(s.db.clone());
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("sam").await;
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let media: MediaInfo = serde_json::from_str(&probe).unwrap();
    assert_eq!(media.video().unwrap().sample_aspect_ratio.as_deref(), Some("1:1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_profiles_share_one_conversion_and_the_file_is_kept_once_both_collected_it() {
    let s = server_converting(THREE_CHUNKS).await;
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
    // What the phone keeps beside it to show it offline: a film, ten minutes long, not begun.
    assert_eq!(entry["about"]["show"], Value::Null);
    assert_eq!(entry["about"]["duration_ms"], 600_000);
    let unseen = json!({ "resume_ms": null, "watched": false, "begins_in_turn": false, "watched_from_ms": 540_000 });
    assert_eq!((&entry["viewing"], &entry["watched_from"]), (&unseen, &Value::Null));
    let file = &entry["file"];
    assert_eq!(file["bytes"], THREE_CHUNKS);
    assert_eq!(file["chunks"].as_array().unwrap().len(), 3);
    assert_eq!(file["subtitles"][0]["track"], 3);
    assert_eq!(file["subtitles"][0]["language"], "eng", "as the rest of playback names languages");
    let asked = s.fake.subtitles.lock().unwrap().clone();
    assert!(!asked.is_empty() && asked.iter().all(|asked| !asked.urgent), "nobody waits: {asked:?}");
    let vtt = s.send("nobody", Method::GET, file["subtitles"][0]["url"].as_str().unwrap(), None, None).await;
    assert_eq!(vtt.status(), StatusCode::OK);
    assert_eq!(s.collect(file).await, s.fake.converted());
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
    assert_eq!(check_in["downloads"][0]["about"], Value::Null, "told once, as it's collected");

    // Alex's tablet collects it too: no download needs it now, and it's
    // kept, its subtitles with it.
    let alexs = s.check_in("alex", ALEXS_TABLET).await;
    let alexs_download = alexs["downloads"][0]["download"]["id"].as_str().unwrap().to_owned();
    assert_eq!(s.collect(&alexs["downloads"][0]["file"]).await, s.fake.converted());
    assert_eq!(s.report("alex", ALEXS_TABLET, &alexs_download, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(files_in(&s.conversions).len(), 2, "kept: {:?}", files_in(&s.conversions));

    // There already, it isn't canceled as one still on its way.
    let coming = format!("/api/v1/conversions/{sams_download}?coming=true");
    assert_eq!(s.send("sam", Method::DELETE, &coming, None, None).await.status(), StatusCode::CONFLICT);
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &sams_download), "on_device");
    assert_eq!(list["downloads"][0]["removing"], false);
    // Removed on Sam's phone by the person: it goes.
    assert_eq!(s.report("sam", SAMS_PHONE, &sams_download, "removed").await, StatusCode::NO_CONTENT);
    assert!(s.list("sam").await["downloads"].as_array().unwrap().is_empty());
    // Another profile's download is never reached.
    assert_eq!(s.report("sam", SAMS_PHONE, &alexs_download, "removed").await, StatusCode::NOT_FOUND);
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{alexs_download}"), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn subtitles_not_asked_for_are_those_the_profiles_setting_shows() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let ask = |audio: &str, subtitles: Option<Value>| {
        let mut body =
            json!({ "works": [s.work], "size": "720p", "audio": audio, "device": SAMS_PHONE, "from": SAMS_PHONE });
        if let Some(subtitles) = subtitles {
            body["subtitles"] = subtitles;
        }
        s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None)
    };
    // French audio isn't Sam's language: his setting (When it isn't my
    // language) shows the English subtitles.
    assert_eq!(ask("fr", None).await.status(), StatusCode::CREATED);
    // English is: none.
    assert_eq!(ask("en", None).await.status(), StatusCode::CREATED);
    // None asked for: none.
    assert_eq!(ask("fr", Some(json!([]))).await.status(), StatusCode::CREATED);
    let asked: Vec<(i64, String)> =
        sqlx::query_as("SELECT audio, subtitles FROM downloads ORDER BY rowid").fetch_all(s.db.read()).await.unwrap();
    let asked: Vec<(i64, &str)> = asked.iter().map(|(a, s)| (*a, s.as_str())).collect();
    assert_eq!(asked, [(2, "[3]"), (1, "[]"), (2, "[]")]);
}

/// The film's subtitles in German are pictures too, burned into a download.
async fn add_german_pictures(s: &Server) {
    s.execute(
        "UPDATE files SET probe = json_insert(probe, '$.streams[#]',
             json('{\"index\":4,\"kind\":\"subtitle\",\"codec\":\"hdmv_pgs_subtitle\",\"language\":\"ger\"}'))",
    )
    .await;
}

/// Asks as Sam, on his phone for it, for the film with `more`.
async fn ask_with(s: &Server, more: Value) -> Response {
    let mut body = json!({ "works": [s.work], "size": "720p", "device": SAMS_PHONE, "from": SAMS_PHONE });
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await
}

/// [`ask_with`]: the download's id, once it failed.
async fn asked_and_failed(s: &Server, more: Value) -> String {
    let answer = ask_with(s, more).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let id = json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned();
    s.until(&id, "ready").await;
    fail(s).await;
    id
}

/// Every download and its file fail.
async fn fail(s: &Server) {
    s.execute(
        "UPDATE downloads SET state = 'failed', error = 'conversion', ended = 1;
         UPDATE download_files SET state = 'failed', error = 'conversion';",
    )
    .await;
}

/// Another copy of the film, added since and in English alone: the one the
/// server takes for a size where none is named.
async fn add_a_newer_copy(s: &Server) {
    s.execute(
        "INSERT INTO files (id, location_id, path, size, probe, probe_version, change_seq, added)
         SELECT x'000000000000000000000000000000d2', location_id, 'Newer.mkv', size, json_remove(probe, '$.streams[2]'),
             probe_version, change_seq, added FROM files;
         INSERT INTO copies (id, work_id, origin, added, seq)
         SELECT x'000000000000000000000000000000d3', work_id, 'scan', added + 1, seq + 1 FROM copies;
         INSERT INTO copy_parts (copy_id, position, file_id)
         VALUES (x'000000000000000000000000000000d3', 0, x'000000000000000000000000000000d2');",
    )
    .await;
}

/// Asks again, as `who` on `from`, for the failed `download`.
async fn again(s: &Server, who: &str, download: &str, from: Uuid) -> Response {
    let uri = format!("/api/v1/conversions/{download}/again");
    s.send(who, Method::POST, &uri, Some(json!({ "from": from })), None).await
}

/// What each download is made of, the first made first: its id, size, audio
/// track, subtitle burned in and those beside it.
async fn made_of_each(s: &Server) -> Vec<(String, String, i64, i64, String)> {
    let rows: Vec<(Uuid, String, i64, i64, String)> =
        sqlx::query_as("SELECT id, size, audio, burned, subtitles FROM downloads ORDER BY rowid")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    rows.into_iter().map(|(id, size, audio, burned, beside)| (id.to_string(), size, audio, burned, beside)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_is_asked_for_again_as_it_was_first_asked_for() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    add_german_pictures(&s).await;
    let cases = [
        // A track of its own language, and pictures burned in.
        (json!({ "audio": "fr", "subtitles": ["de"] }), (2, 4, "[]")),
        (json!({ "audio": "fr", "subtitles": ["en", "de"], "copy": s.copy }), (2, 4, "[3]")),
        // The usual over it, and none, which isn't the usual.
        (json!({ "audio": "fr" }), (2, -1, "[3]")),
        (json!({ "audio": "fr", "subtitles": [] }), (2, -1, "[]")),
        // All the usual.
        (json!({}), (1, -1, "[]")),
    ];
    for (asked, (audio, burned, beside)) in cases {
        let mut failed = asked_and_failed(&s, asked.clone()).await;
        // Asked for again, and once more: still what was asked first.
        for _ in 0..2 {
            let answer = again(&s, "sam", &failed, SAMS_PHONE).await;
            assert_eq!(answer.status(), StatusCode::CREATED, "{asked}");
            let id = json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned();
            assert_ne!(id, failed);
            // The failed one went with it.
            let made = (id.clone(), "720p".to_owned(), audio, burned, beside.to_owned());
            assert_eq!(made_of_each(&s).await, [made], "{asked}");
            s.until(&id, "ready").await;
            fail(&s).await;
            failed = id;
        }
        s.execute("DELETE FROM downloads").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_asked_for_again_is_the_size_asked_for_not_the_one_it_was_made_at() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // Burned in, it can't be the original: 1080p instead.
    add_german_pictures(&s).await;
    let first = asked_and_failed(&s, json!({ "size": "original", "subtitles": ["de"] })).await;
    assert_eq!(made_of_each(&s).await, [(first.clone(), "1080p".into(), 1, 4, "[]".into())]);
    // The copy's subtitles are gone since: the original can be made.
    s.execute("UPDATE files SET probe = json_remove(probe, '$.streams[4]')").await;
    let answer = again(&s, "sam", &first, SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    assert_eq!(json(answer).await["downloads"][0]["size"], "original");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_whose_named_copy_went_is_asked_for_again_of_one_the_server_chooses() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = asked_and_failed(&s, json!({ "copy": s.copy, "audio": "fr" })).await;
    s.execute(
        "UPDATE downloads SET copy_id = x'00000000000000000000000000000009',
             ask_copy = x'00000000000000000000000000000009'",
    )
    .await;
    let answer = again(&s, "sam", &first, SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let made = json(answer).await["downloads"][0].clone();
    assert_eq!(made["copy"], s.copy.to_string());
    let (id, _, audio, ..) = made_of_each(&s).await.remove(0);
    assert_eq!((json!(id), audio), (made["id"].clone(), 2));

    // One that was only away for a while, its file back: still the copy named.
    s.until(made["id"].as_str().unwrap(), "ready").await;
    fail(&s).await;
    add_a_newer_copy(&s).await;
    s.execute("UPDATE downloads SET error = 'copy_gone', ask_copy = copy_id").await;
    let answer = again(&s, "sam", made["id"].as_str().unwrap(), SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let made = json(answer).await["downloads"][0].clone();
    assert_eq!(made["copy"], s.copy.to_string());

    // Still listed, but not to be read: the other, not the same failure again.
    s.until(made["id"].as_str().unwrap(), "ready").await;
    fail(&s).await;
    s.execute(
        "UPDATE downloads SET error = 'copy_gone', ask_copy = copy_id;
         UPDATE files SET missing_since = 1 WHERE id <> x'000000000000000000000000000000d2'",
    )
    .await;
    let answer = again(&s, "sam", made["id"].as_str().unwrap(), SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let made = json(answer).await["downloads"][0].clone();
    assert_eq!(made["copy"], Uuid::from_u128(0xd3).to_string());
    // Nor once the other, which has no file here, fails for another reason.
    s.until(made["id"].as_str().unwrap(), "failed").await;
    fail(&s).await;
    let answer = again(&s, "sam", made["id"].as_str().unwrap(), SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    assert_eq!(json(answer).await["downloads"][0]["copy"], made["copy"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_from_before_what_was_asked_was_kept_is_asked_for_again_as_it_was_made() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // With nothing kept of what it was asked with, as the update leaves it.
    let (_, old) = download_left(&s, 1, "540p", "failed").await;
    let coming = format!("/api/v1/conversions/{old}?coming=true");
    let stays = s.send("sam", Method::DELETE, &coming, None, None).await;
    assert_eq!(stays.status(), StatusCode::CONFLICT, "no longer on its way");
    let answer = again(&s, "sam", &old.to_string(), SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let made = json(answer).await["downloads"][0].clone();
    assert_eq!((&made["size"], &made["copy"]), (&json!("540p"), &json!(s.copy)));
    // The usual tracks.
    let id = made["id"].as_str().unwrap().to_owned();
    assert_eq!(made_of_each(&s).await, [(id, "540p".into(), 1, -1, "[]".into())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_again_is_checked_as_a_new_ask_is_and_leaves_the_failed_one_when_refused() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let answer = s.ask("kid", SAMS_PHONE).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let robins = json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned();
    // Not failed: nothing to ask again for.
    assert_eq!(again(&s, "kid", &robins, SAMS_PHONE).await.status(), StatusCode::CONFLICT);
    s.ready("kid").await;
    fail(&s).await;

    // Another profile's is nobody's to repeat: not a manager's of the account, nor another account's.
    assert_eq!(again(&s, "sam", &robins, SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(again(&s, "alex", &robins, SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    // From another device, only with leave to send.
    let refused = again(&s, "kid", &robins, SAMS_LAPTOP).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["details"]["reason"], "not_sent");
    // To its device, only while the profile downloads there.
    let set = |limits| s.api.seer().limits().set(SAMS_KID.profile, limits);
    set(limits::Limits { downloads: true, download_devices: Some(vec![SAMS_LAPTOP]), ..limits::Limits::default() })
        .await
        .unwrap();
    let refused = again(&s, "kid", &robins, SAMS_PHONE).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["details"]["reason"], "not_there");
    set(limits::Limits { downloads: false, ..limits::Limits::default() }).await.unwrap();
    assert_eq!(again(&s, "kid", &robins, SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.state_of(&s.list("kid").await, &robins), "failed", "still there, for later");

    set(limits::Limits { downloads: true, ..limits::Limits::default() }).await.unwrap();
    assert_eq!(again(&s, "kid", &robins, SAMS_PHONE).await.status(), StatusCode::CREATED);
    // Asked for already: gone.
    assert_eq!(again(&s, "kid", &robins, SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.list("kid").await["downloads"].as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_its_device_has_still_to_remove_goes_as_its_asked_for_again() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = asked_and_failed(&s, json!({})).await;
    s.execute("UPDATE downloads SET remove = 1").await;
    assert_eq!(again(&s, "sam", &first, SAMS_PHONE).await.status(), StatusCode::CREATED);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    // Its device, no longer told of it, drops what it has of it.
    let told = check_in["downloads"].as_array().unwrap();
    assert_eq!(told.len(), 1);
    assert_ne!(told[0]["download"]["id"], first.as_str());
    // Not to be asked for a second time.
    assert_eq!(again(&s, "sam", &first, SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
}

/// The rest of a season asked for on a device that has still to remove a
/// failed one, say.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_goes_as_its_work_is_asked_for_anew_there_and_stays_when_thats_refused() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = asked_and_failed(&s, json!({})).await;
    s.execute("UPDATE downloads SET remove = 1").await;
    let ids = async || {
        let list = s.list("sam").await;
        list["downloads"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    // For another device, it stays; refused, as well.
    let other = SAMS_LAPTOP;
    s.device("sam", other, "iPad, Safari").await;
    let there = s.ask_size_for(other, "720p").await["id"].as_str().unwrap().to_owned();
    let unknown = json!({ "works": [s.work, Uuid::from_u128(0xbad)] });
    assert_eq!(ask_with(&s, unknown).await.status(), StatusCode::NOT_FOUND);
    assert!(ids().await.contains(&first));

    let new = s.ask_size("540p").await;
    let mut left = ids().await;
    left.sort();
    let mut kept = vec![new.clone(), there];
    kept.sort();
    assert_eq!(left, kept);
    // Its device, no longer told of it, drops what it has of it: none is listed as going.
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let told: Vec<&Value> = check_in["downloads"].as_array().unwrap().iter().map(|d| &d["download"]["id"]).collect();
    assert_eq!(told, [&json!(new)]);
}

/// Its device was refused it and hasn't said it's gone (another profile was
/// in use there, say): cleared, it's a copy to be removed, until it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_cleared_is_listed_as_going_until_its_device_has_removed_it() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let limits = async |downloads: bool| {
        let limits = limits::Limits { downloads, ..limits::Limits::default() };
        s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    };
    let clear = async |id: &str| {
        let uri = format!("/api/v1/conversions/{id}");
        assert_eq!(s.send("kid", Method::DELETE, &uri, None, None).await.status(), StatusCode::NO_CONTENT);
    };
    for whole in [true, false] {
        limits(true).await;
        assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::CREATED);
        let id = s.ready("kid").await["downloads"][0]["id"].as_str().unwrap().to_owned();
        let check_in = s.check_in("sam", SAMS_PHONE).await;
        s.collect(&check_in["others"][0]["file"]).await;
        if whole {
            assert_eq!(s.report("sam", SAMS_PHONE, &id, "on_device").await, StatusCode::NO_CONTENT);
        }
        limits(false).await;
        let check_in = s.check_in("sam", SAMS_PHONE).await;
        assert_eq!(check_in["others"][0]["action"], "remove");
        let there = check_in["others_bytes"].clone();
        assert_ne!(there, 0, "what it has takes room, whole or in part");
        limits(true).await;
        let failed = s.list("kid").await["downloads"][0].clone();
        assert_eq!((failed["state"].as_str(), failed["removing"].as_bool()), (Some("failed"), Some(true)));

        // Twice, as from two tabs.
        for _ in 0..2 {
            clear(&id).await;
            let going = s.list("kid").await["downloads"][0].clone();
            assert_eq!((going["state"].as_str(), going["removing"].as_bool()), (Some("on_device"), Some(true)));
            assert!(going["error"].is_null(), "{going}");
        }
        // Refused again before it's gone, it doesn't fail anew.
        limits(false).await;
        for _ in 0..2 {
            let check_in = s.check_in("sam", SAMS_PHONE).await;
            assert_eq!(check_in["others"][0]["action"], "remove", "told until it says so");
            assert_eq!(check_in["others_bytes"], there, "still there until it's removed");
        }
        assert_eq!(s.check_in("kid", SAMS_PHONE).await["downloads"][0]["download"]["state"], "on_device");
        assert_eq!(s.report("kid", SAMS_PHONE, &id, "removed").await, StatusCode::NO_CONTENT);
        assert_eq!(s.list("kid").await["downloads"], json!([]));
        assert_eq!(s.check_in("sam", SAMS_PHONE).await["others_bytes"], 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_with_the_audio_asked_for_is_taken_over_the_usual_one_without_it() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // The usual copy, for its being newer, is in English alone.
    add_a_newer_copy(&s).await;
    let copy_of = async |answer: Response| {
        assert_eq!(answer.status(), StatusCode::CREATED);
        json(answer).await["downloads"][0]["copy"].clone()
    };
    assert_eq!(copy_of(ask_with(&s, json!({ "audio": "fr" })).await).await, json!(s.copy));
    // Only audio that's asked for: the profile's own language makes no copy win.
    s.execute("UPDATE profiles SET audio_language = 'fr'").await;
    assert_eq!(copy_of(ask_with(&s, json!({})).await).await, json!(Uuid::from_u128(0xd3)));
    s.execute("UPDATE profiles SET audio_language = NULL; DELETE FROM downloads").await;

    // The subtitles said beforehand are those over it.
    let english = json!({ "subtitles": { "language": "eng", "forced": false, "burned": false } });
    assert_eq!(usual(&s, "sam", &s.work.to_string(), "size=720p&audio=fr").await, (StatusCode::OK, english));

    // Asked for again, it's the same.
    let first = asked_and_failed(&s, json!({ "audio": "fr" })).await;
    assert_eq!(copy_of(again(&s, "sam", &first, SAMS_PHONE).await).await, json!(s.copy));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_with_the_subtitles_asked_for_is_taken_after_the_audio_and_said_beforehand() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // The usual copy, for its being newer, is in English and has no subtitles.
    add_a_newer_copy(&s).await;
    s.execute("UPDATE files SET probe = json_remove(probe, '$.streams[2]') WHERE path = 'Newer.mkv'").await;
    let newer = Uuid::from_u128(0xd3);
    let copy_of = async |more: Value| {
        let answer = ask_with(&s, more).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        json(answer).await["downloads"][0]["copy"].clone()
    };
    assert_eq!(copy_of(json!({})).await, json!(newer));
    assert_eq!(copy_of(json!({ "subtitles": [] })).await, json!(newer), "none asked for");
    assert_eq!(copy_of(json!({ "subtitles": ["en"] })).await, json!(s.copy));
    assert_eq!(copy_of(json!({ "subtitles": ["es"] })).await, json!(newer), "none has them");

    // The work says so, for each language of its copies as they name it, where it isn't the usual copy.
    let said = async || {
        let film = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
        assert_eq!(film["downloads"][0]["copy"], json!(newer), "{film}");
        let of = |x: &Value| json!([x["audio"], x["subtitles"], x["downloads"][0]["copy"]]);
        film["downloads_for"].as_array().unwrap().iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(
        said().await,
        [json!([null, ["eng"], s.copy]), json!(["eng", ["eng"], s.copy]), json!(["fre", [], s.copy])],
        "French is all in the older one, its subtitles too"
    );
    // A copy in a library the profile doesn't see is never said, nor taken.
    let shelf = Uuid::from_u128(0xf1);
    s.execute(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (x'000000000000000000000000000000f1', 'Attic', 'movies', 1, 'en', 'US', 0, 0);
         INSERT INTO locations (id, library_id, connection_id, root, position)
         SELECT x'000000000000000000000000000000f2', x'000000000000000000000000000000f1', connection_id, '/attic', 0
         FROM locations;
         INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
         SELECT x'000000000000000000000000000000f1', work_id, root_id, kind, 1, 1 FROM library_works;
         UPDATE files SET location_id = x'000000000000000000000000000000f2'
         WHERE id != x'000000000000000000000000000000d2'",
    )
    .await;
    assert_eq!(said().await.len(), 3, "seen there too");
    let seen: Uuid =
        sqlx::query_scalar("SELECT id FROM libraries WHERE id != ?1").bind(shelf).fetch_one(s.db.read()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profile_limits SET limits = json_set(limits, '$.libraries', json(?2)) WHERE profile_id = ?1")
        .bind(SAM.profile)
        .bind(json!([seen]).to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(said().await, [] as [Value; 0]);
    assert_eq!(copy_of(json!({ "subtitles": ["en"] })).await, json!(newer));
}

/// What `who` is told of the usual subtitles of downloads of `works`, `asked` for so.
async fn usual(s: &Server, who: &str, works: &str, asked: &str) -> (StatusCode, Value) {
    let uri = format!("/api/v1/conversions/usual?works={works}&{asked}");
    let answer = s.send(who, Method::GET, &uri, None, None).await;
    (answer.status(), json(answer).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_usual_subtitles_are_said_before_a_download_is_asked_for() {
    let s = server().await;
    let english = json!({ "language": "eng", "forced": false, "burned": false });
    // Sam's own is English: subtitles only over the French dub.
    let film = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
    assert_eq!(film["copies"][0]["download_usual"], json!([{ "audio": "fre", "subtitles": english }]));
    let heat = s.work.to_string();
    let said = |usual: &Value| (StatusCode::OK, json!({ "subtitles": usual }));
    assert_eq!(usual(&s, "sam", &heat, "size=720p").await, said(&Value::Null));
    assert_eq!(usual(&s, "sam", &heat, "size=720p&audio=fr").await, said(&english));

    // Another title, in French alone: asked for with the first, its subtitles come though the first has none.
    s.execute(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (x'000000000000000000000000000000e1', 'movie', x'000000000000000000000000000000e1', 'en', 'Diva', 'diva', 'provider', 0);
         INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
         SELECT library_id, x'000000000000000000000000000000e1', x'000000000000000000000000000000e1', kind, 1, 1 FROM library_works;
         INSERT INTO files (id, location_id, path, size, probe, probe_version, change_seq, added)
         SELECT x'000000000000000000000000000000e2', location_id, 'Diva.mkv', size, json_remove(probe, '$.streams[1]'), probe_version, change_seq, added
         FROM files;
         INSERT INTO copies (id, work_id, origin, added, seq)
         VALUES (x'000000000000000000000000000000e3', x'000000000000000000000000000000e1', 'scan', 0, 0);
         INSERT INTO copy_parts (copy_id, position, file_id)
         VALUES (x'000000000000000000000000000000e3', 0, x'000000000000000000000000000000e2');",
    )
    .await;
    let diva = Uuid::from_u128(0xe1);
    assert_eq!(usual(&s, "sam", &format!("{heat},{diva}"), "size=720p").await, said(&english));
    // One it can't see counts for nothing.
    assert_eq!(usual(&s, "sam", &format!("{heat},{}", Uuid::from_u128(9)), "size=720p").await, said(&Value::Null));
    assert_eq!(usual(&s, "sam", "heat", "size=720p").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(usual(&s, "sam", &heat, "size=8k").await.0, StatusCode::BAD_REQUEST);
    let off = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, off).await.unwrap();
    assert_eq!(usual(&s, "sam", &heat, "size=720p").await.0, StatusCode::NOT_FOUND);
}

/// A download of a file of two episodes goes as a title that becomes hidden
/// does, once either is: refused, and removed from its device.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_goes_once_another_episode_of_its_file_is_hidden() {
    let s = server().await;
    s.add_kid().await;
    s.execute(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq) VALUES
           (x'000000000000000000000000000000a1', 'show', NULL, x'000000000000000000000000000000a1', 'en', 'Show', 'show', 1, 'provider', 0),
           (x'000000000000000000000000000000a2', 'season', x'000000000000000000000000000000a1', x'000000000000000000000000000000a1', 'en', 'Season 1', 'season', 1, 'provider', 0),
           (x'000000000000000000000000000000a3', 'episode', x'000000000000000000000000000000a2', x'000000000000000000000000000000a1', 'en', 'Second', 'second', 2, 'provider', 0);
         UPDATE works SET kind = 'episode', parent_id = x'000000000000000000000000000000a2',
                          root_id = x'000000000000000000000000000000a1', \"index\" = 1 WHERE kind = 'movie';
         UPDATE library_works SET kind = 'episode', parent_id = x'000000000000000000000000000000a2',
                                  root_id = x'000000000000000000000000000000a1';
         INSERT INTO copies (id, work_id, origin, added, seq, part_of)
         SELECT x'000000000000000000000000000000a4', x'000000000000000000000000000000a3', origin, added, seq, id FROM copies;
         INSERT INTO copy_parts (copy_id, position, file_id)
         SELECT x'000000000000000000000000000000a4', position, file_id FROM copy_parts;",
    )
    .await;
    let limits = limits::Limits { downloads: true, hidden: vec!["Sad".into()], ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    s.device("kid", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("kid").await;
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    let url = check_in["downloads"][0]["file"]["url"].as_str().unwrap().to_owned();
    let first = s.send("nobody", Method::GET, &url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);

    s.execute(
        "INSERT INTO work_tags (work_id, kind, value) VALUES (x'000000000000000000000000000000a3', 'label', 'Sad')",
    )
    .await;
    let next = s.send("nobody", Method::GET, &url, None, Some("bytes=100-199")).await;
    assert_eq!(next.status(), StatusCode::NOT_FOUND, "refused at the next chunk");
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "remove", "{check_in}");
    assert_eq!(check_in["downloads"][0]["download"]["error"], "not_allowed");
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND, "nor asked for again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_loses_its_downloads_limit_is_refused_the_next_chunk_and_told_to_remove_it() {
    let s = server().await;
    s.add_kid().await;
    let me = json(s.send("kid", Method::GET, "/api/v1/me", None, None).await).await;
    assert_eq!(me["profile"]["downloads"], true, "who's signed in says it may download: {me}");
    s.device("kid", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("kid").await;
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    let file = check_in["downloads"][0]["file"].clone();
    let url = file["url"].as_str().unwrap();
    let first = s.send("nobody", Method::GET, url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);

    let limits = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    let me = json(s.send("kid", Method::GET, "/api/v1/me", None, None).await).await;
    assert_eq!(me["profile"]["downloads"], false, "nor, now, that it may: {me}");
    let next = s.send("nobody", Method::GET, url, None, Some("bytes=100-199")).await;
    assert_eq!(next.status(), StatusCode::NOT_FOUND, "refused at the next chunk");
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "remove");
    assert_eq!(check_in["downloads"][0]["download"]["state"], "failed");
    assert_eq!(check_in["downloads"][0]["download"]["error"], "not_allowed");
    assert_eq!(files_in(&s.conversions).len(), 2, "kept, reached only through another download");
    // Nor can it ask for more.
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    // The account's main profile may, whatever its other permissions say;
    // until downloads are off for the whole account.
    let narrow = limits::Limits { download_devices: Some(Vec::new()), ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, narrow).await.unwrap();
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    let off = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, off).await.unwrap();
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_being_sent_stops_and_its_address_opens_nothing_once_its_sign_in_ends() {
    // Large enough that it isn't sent before anyone reads it.
    let s = server_converting(CONVERTED * 64).await;
    let [phones, laptops] = [71, 72].map(Uuid::from_u128);
    for session in [phones, laptops] {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used)
             VALUES (?1, ?1, ?2, ?3, 0, 0)",
        )
        .bind(session)
        .bind(SAM.account)
        .bind(SAM.profile)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    tokio::spawn((*s.api).clone().end_with_sign_ins());
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("sam").await;
    let uri = format!("/api/v1/devices/{SAMS_PHONE}/downloads");
    let address = async |session| {
        let check_in = json(s.send_in(session, Method::GET, &uri, None).await).await;
        check_in["downloads"][0]["file"]["url"].as_str().unwrap().to_owned()
    };
    let (signed_out, stays) = (address(phones).await, address(laptops).await);
    let sent = async |url: &str| {
        let answer = s.send("nobody", Method::GET, url, None, None).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let mut body = answer.into_body();
        assert!(body.frame().await.unwrap().is_ok(), "it's being sent");
        body
    };
    let (mut cut, whole) = (sent(&signed_out).await, sent(&stays).await);

    s.execute("DELETE FROM sessions WHERE id = x'00000000000000000000000000000047'").await;
    s.accounts.sign_ins_may_have_ended();
    // Read no faster than a device does: at full speed it could be sent whole
    // before its end is seen to.
    while cut.frame().await.expect("it stops short, never as if it were whole").is_ok() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let again = s.send("nobody", Method::GET, &signed_out, None, None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
    // The other browser's goes on, to its end.
    assert!(whole.collect().await.is_ok());
    drop(sent(&stays).await);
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
    let any = json!({ "works": [s.work], "size": "360p", "device": SAMS_PHONE });
    let mut ids = Vec::new();
    for size in ["1080p", "720p", "540p", "360p"] {
        let body = json!({ "works": [s.work], "size": size, "device": SAMS_PHONE });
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
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert!(check_in["downloads"].as_array().unwrap().iter().all(|d| d["action"] == "collect"));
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
    let named = sqlx::query_scalar::<_, String>("SELECT device FROM history");
    let named = named.fetch_all(s.db.read()).await.unwrap();
    assert_eq!(named.len(), 1);
    assert!(!named[0].is_empty(), "named, though it never streamed");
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
    s.fake.busy.store(true, Ordering::SeqCst);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "wait");
    let state = check_in["downloads"][0]["download"]["state"].as_str().unwrap().to_owned();
    assert!(state == "queued" || state == "converting", "back in the queue: {state}");
    s.fake.busy.store(false, Ordering::SeqCst);
    s.until(&download, "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2, "converted again");
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(s.collect(&check_in["downloads"][0]["file"]).await, s.fake.converted());
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(kept(&s).await, 1, "collected: it's kept");

    // Lost by the browser, it's listed failed for 30 days, then removed.
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "failed").await, StatusCode::NO_CONTENT);
    assert_eq!(s.list("sam").await["downloads"][0]["state"], "failed");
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
    assert_eq!(queue[0].device.as_ref().map(|(_, name, _)| name.as_str()), Some("iPhone, Safari"));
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
    // The same again, for Sam's laptop: it joins the file, ready.
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let body = json!({ "works": [s.work], "size": "720p", "device": SAMS_LAPTOP });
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
async fn downloads_stay_on_a_quiet_device_until_it_is_forgotten_after_a_year() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let kept = s.ask_size("720p").await;
    let canceled = s.ask_size("360p").await;
    s.until(&kept, "ready").await;
    s.until(&canceled, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    // Cancelled on the phone, which is to be told at its next check-in.
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{canceled}"), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);

    // The phone stays away: nothing runs out on it.
    s.clock.advance(300 * DAY);
    let cleared = s.downloads.clear_up().await.unwrap();
    assert_eq!((cleared.ended, cleared.devices), (0, 0));
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &kept), "on_device");
    assert_eq!(s.state_of(&list, &canceled), "on_device", "still to be told to go");

    // Unseen for a year, with nothing waiting for it: forgotten, with what it held.
    s.clock.advance(66 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().devices, 1);
    assert!(s.list("sam").await["downloads"].as_array().unwrap().is_empty());
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert!(devices["devices"].as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_with_no_downloads_is_forgotten_after_30_days() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let kept = s.ask_size("720p").await;
    s.until(&kept, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    s.clock.advance(29 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().devices, 0);
    s.clock.advance(2 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().devices, 1, "the laptop, which never kept one");
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1);
    assert_eq!(devices["devices"][0]["name"], "iPhone, Safari");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_the_person_named_or_set_is_kept_a_year_with_no_downloads() {
    let s = server().await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let change = json!({ "name": "Kids' laptop" });
    let renamed = s.send("sam", Method::PATCH, &format!("/api/v1/devices/{SAMS_LAPTOP}"), Some(change), None).await;
    assert_eq!(renamed.status(), StatusCode::OK);
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let change = json!({ "remove_watched": true });
    let set = s.send("sam", Method::PATCH, &format!("/api/v1/devices/{SAMS_PHONE}"), Some(change), None).await;
    assert_eq!(set.status(), StatusCode::OK);
    s.clock.advance(31 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().devices, 0, "named, or removing once watched");
    s.clock.advance(335 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().devices, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_the_browser_lost_is_failed_for_the_person_to_ask_again() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let download = s.ask_size("720p").await;
    s.until(&download, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "failed").await, StatusCode::NO_CONTENT);
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &download), "failed");
    assert_eq!(list["downloads"][0]["error"], "device");
    assert_eq!(s.report("sam", SAMS_PHONE, &download, "expired").await, StatusCode::BAD_REQUEST, "no such report");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_removed_is_told_to_remove_what_it_has_and_comes_back_as_new() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let on_it = s.ask_size("720p").await;
    s.until(&on_it, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    let change = json!({ "name": "Old iPhone", "remove_watched": true });
    let renamed = s.send("sam", Method::PATCH, &format!("/api/v1/devices/{SAMS_PHONE}"), Some(change), None).await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let coming = s.ask_size("360p").await;
    s.until(&coming, "ready").await;

    // Only the account's own.
    let theirs = s.send("alex", Method::DELETE, &format!("/api/v1/devices/{SAMS_PHONE}"), None, None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND);
    let removed = s.send("sam", Method::DELETE, &format!("/api/v1/devices/{SAMS_PHONE}"), None, None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &coming), "", "one under way is canceled");
    assert_eq!(s.state_of(&list, &on_it), "", "nor is one on it said, though it's still to be told");
    assert_eq!(kept(&s).await, 2, "both files kept, for another device");
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert!(devices["devices"].as_array().unwrap().is_empty());
    // Not a device until it says what it is again.
    let answer = s.send("sam", Method::GET, &format!("/api/v1/devices/{SAMS_PHONE}/downloads"), None, None).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);

    // It comes back: a new device, its own name, told to remove what it had.
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["devices"][0]["name"], "iPhone, Safari");
    assert_eq!(devices["devices"][0]["remove_watched"], false);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"].as_array().unwrap().len(), 1);
    assert_eq!(check_in["downloads"][0]["action"], "remove");
    assert_eq!(s.report("sam", SAMS_PHONE, &on_it, "removed").await, StatusCode::NO_CONTENT);
    assert!(s.list("sam").await["downloads"].as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_renamed_keeps_its_name_whatever_it_says_of_itself() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let uri = format!("/api/v1/devices/{SAMS_PHONE}");
    let rename = |name: Value| s.send("sam", Method::PATCH, &uri, Some(json!({ "name": name })), None);
    let renamed = json(rename(json!("  Old \t  iPhone ")).await).await;
    assert_eq!(renamed["name"], "Old iPhone", "spaces run together: {renamed}");
    assert_eq!(renamed["own_name"], "iPhone, Safari");
    assert_eq!(renamed["remove_watched"], false);

    // Its check-in says what it is again, and the chosen name stays.
    s.device("sam", SAMS_PHONE, "iPhone · Bosh app").await;
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["devices"][0]["name"], "Old iPhone");
    assert_eq!(devices["devices"][0]["own_name"], "iPhone · Bosh app");
    // Activity's queue names it so too, with when it was last seen.
    let download = s.ask_size("360p").await;
    let queue = s.downloads.queue(&[SAM.profile]).await.unwrap();
    let device = queue.iter().find(|d| d.id.to_string() == download).and_then(|d| d.device.clone()).unwrap();
    assert_eq!(device.1, "Old iPhone");

    assert_eq!(rename(json!("x".repeat(41))).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    for back in [json!(null), json!(" "), json!("iPhone · Bosh app")] {
        assert_eq!(rename(json!("Old iPhone")).await.status(), StatusCode::OK);
        let named = json(rename(back.clone()).await).await;
        assert_eq!(named["name"], "iPhone · Bosh app", "{back} goes back to its own");
    }
    // A field left out stays as it was.
    assert_eq!(rename(json!("Old iPhone")).await.status(), StatusCode::OK);
    let watched = json!({ "remove_watched": true });
    let changed = json(s.send("sam", Method::PATCH, &uri, Some(watched), None).await).await;
    assert_eq!((changed["name"].as_str(), changed["remove_watched"].as_bool()), (Some("Old iPhone"), Some(true)));
    let theirs = s.send("alex", Method::PATCH, &uri, Some(json!({ "name": "Mine" })), None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND, "another account's device");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_removes_downloads_once_watched_is_told_where_and_to() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let download = s.ask_size("720p").await;
    s.until(&download, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["remove_watched"], false);
    assert!(check_in["downloads"][0]["watched_from"].is_null(), "only where it removes them");
    // Watched since, by streaming: a device that keeps it is told so, for where it starts offline.
    assert_eq!(check_in["downloads"][0]["viewing"]["watched"], false);
    let mark = format!("/api/v1/works/{}/watched", s.work);
    let marked = s.send("sam", Method::PUT, &mark, Some(json!({ "watched": true })), None).await;
    assert!(marked.status().is_success(), "{}", marked.status());
    let kept = s.check_in("sam", SAMS_PHONE).await["downloads"][0].clone();
    assert_eq!((&kept["action"], &kept["viewing"]["watched"]), (&json!("keep"), &json!(true)));
    assert!(check_in["play_until"].is_null(), "no offline limit: as long as it's kept");

    let uri = format!("/api/v1/devices/{SAMS_PHONE}");
    let on = s.send("sam", Method::PATCH, &uri, Some(json!({ "remove_watched": true })), None).await;
    assert_eq!(on.status(), StatusCode::OK);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["remove_watched"], true);
    // 90 % of its 10 minutes.
    assert_eq!(check_in["downloads"][0]["watched_from"], 540_000);
    assert_eq!(check_in["downloads"][0]["action"], "keep");

    // Played offline past it: removed at the next check-in.
    let now = s.context.now_ms();
    let played = json!({ "plays": [{ "work": s.work, "copy": s.copy, "position_ms": 560_000, "played_ms": 560_000, "at": now }] });
    let sent = s.send("sam", Method::POST, &format!("/api/v1/devices/{SAMS_PHONE}/played"), Some(played), None).await;
    assert_eq!(sent.status(), StatusCode::OK);
    assert_eq!(s.check_in("sam", SAMS_PHONE).await["downloads"][0]["action"], "remove");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profiles_offline_limit_says_until_when_its_downloads_play() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let limits = limits::Limits {
        downloads: true,
        age: Some(limits::AgeLimit::Age { age: 12 }),
        offline_days: Some(7),
        ..limits::Limits::default()
    };
    s.api.seer().limits().set(SAM.profile, limits).await.unwrap();
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(check_in["play_until"], s.context.now_ms() + 7 * 86_400_000);
    assert_eq!(check_in["offline_days"], 7, "the days it gives at a time");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_manager_changes_the_accounts_devices() {
    let s = server().await;
    // Another of Sam's profiles, which doesn't manage by default.
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let uri = format!("/api/v1/devices/{SAMS_PHONE}");
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["may_manage"], true, "the main profile always does");
    let devices = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["may_manage"], false, "so the client hides the controls");
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1, "it still sees them");

    let changes = || {
        [
            (Method::PATCH, Some(json!({ "name": "Mine now" }))),
            (Method::PATCH, Some(json!({ "remove_watched": true }))),
            (Method::DELETE, None),
        ]
    };
    for (method, body) in changes() {
        let answer = s.send("kid", method.clone(), &uri, body, None).await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{method}");
        assert_eq!(json(answer).await["details"]["reason"], "not_manager");
    }
    // Nothing changed, and the device still says what it is of itself from any profile.
    s.device("kid", SAMS_PHONE, "iPhone · Bosh app").await;
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["devices"][0]["name"], "iPhone · Bosh app");
    assert_eq!(devices["devices"][0]["remove_watched"], false);

    // An administrator's profile that isn't the account's main one
    // manages no more than Robin does.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Ash', 2, 0, 0)")
        .bind(SAMS_ADMIN.profile)
        .bind(SAMS_ADMIN.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let devices = json(s.send("sams-admin", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["may_manage"], false, "{devices}");
    let answer = s.send("sams-admin", Method::DELETE, &uri, None, None).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);

    // Given the permission, Robin manages them too.
    let manages = limits::Limits { manage_downloads: true, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, manages).await.unwrap();
    assert_eq!(json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await["may_manage"], true);
    for (method, body) in changes() {
        let answer = s.send("kid", method.clone(), &uri, body, None).await;
        assert!(answer.status().is_success(), "{method}: {}", answer.status());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manager_sees_and_cancels_every_profiles_downloads() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let on_it = s.ask_size("720p").await;
    s.until(&on_it, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    s.ask_size("360p").await;
    let mut robins = Vec::new();
    for size in ["720p", "540p", "360p"] {
        let body = json!({ "works": [s.work], "size": size, "device": SAMS_PHONE, "from": SAMS_PHONE });
        let answer = s.send("kid", Method::POST, "/api/v1/conversions", Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        robins.push(json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned());
    }
    let counts = |devices: &Value, device: Uuid| -> Vec<(String, String, u64)> {
        let found = devices["devices"].as_array().unwrap().iter().find(|d| d["id"] == device.to_string()).unwrap();
        let rows = found["downloads"].as_array().unwrap();
        assert!(rows.iter().all(|r| r["bytes"].is_u64()), "{found}");
        rows.iter()
            .map(|r| {
                let profile = r["profile"].as_str().unwrap().to_owned();
                (profile, r["name"].as_str().unwrap().to_owned(), r["count"].as_u64().unwrap())
            })
            .collect()
    };

    // The manager: each profile's count and space on each device.
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(
        counts(&devices, SAMS_PHONE),
        vec![(SAM.profile.to_string(), "sam".into(), 2), (SAMS_KID.profile.to_string(), "Robin".into(), 3)],
        "on it and coming to it, the asker's first"
    );
    assert_eq!(counts(&devices, SAMS_LAPTOP), vec![]);
    // Robin, who doesn't manage: only their own.
    let devices = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(counts(&devices, SAMS_PHONE), vec![(SAMS_KID.profile.to_string(), "Robin".into(), 3)]);

    // The manager's list has the others' downloads, with titles and whose.
    let list = s.list("sam").await;
    let others = list["others"].as_array().unwrap();
    assert_eq!(others.len(), 3, "{list}");
    assert!(others.iter().all(|o| o["profile"] == SAMS_KID.profile.to_string() && o["profile_name"] == "Robin"));
    assert_eq!(others[0]["download"]["title"], "Heat");
    assert_eq!(s.list("kid").await["others"], json!([]), "Robin sees only their own");
    // Robin can't cancel Sam's; Sam cancels Robin's.
    let sams = format!("/api/v1/conversions/{on_it}");
    assert_eq!(s.send("kid", Method::DELETE, &sams, None, None).await.status(), StatusCode::NOT_FOUND);
    let robins_first = format!("/api/v1/conversions/{}", robins[0]);
    assert_eq!(s.send("sam", Method::DELETE, &robins_first, None, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.list("kid").await["downloads"].as_array().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manager_is_told_of_every_profiles_downloads() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    tokio::spawn(s.api.clone().send_download_changes());
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None, None).await.into_body();
    let mut robins = s.send("kid", Method::GET, "/api/v1/events", None, None).await.into_body();

    // Robin's download: Robin is told, and Sam, who manages the account's.
    let body = json!({ "works": [s.work], "size": "720p", "device": SAMS_PHONE, "from": SAMS_PHONE });
    let answer = s.send("kid", Method::POST, "/api/v1/conversions", Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::CREATED);
    let robins_download = json(answer).await["downloads"][0]["id"].as_str().unwrap().to_owned();
    let told = told_until(&mut sams, "event: conversion_changed\n").await;
    assert!(told.contains(&robins_download), "{told}");
    let told = told_until(&mut robins, "event: conversion_changed\n").await;
    assert!(told.contains(&robins_download), "{told}");

    // Sam's: Robin, who doesn't manage, isn't told.
    let sams_download = s.ask_size("360p").await;
    let told = told_until(&mut sams, &sams_download).await;
    assert!(told.contains("event: conversion_changed\n"), "{told}");
    let mut heard = String::new();
    while let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(300), robins.frame()).await {
        heard.push_str(&String::from_utf8_lossy(&frame.into_data().unwrap_or_default()));
    }
    assert!(!heard.contains(&sams_download), "{heard}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_collects_for_every_profile_of_its_account() {
    let s = server().await;
    s.add_kid().await;
    // Robin is held back by an age limit; Sam has an offline limit of 3 days.
    let robins =
        limits::Limits { age: Some(limits::AgeLimit::Age { age: 7 }), unrated: true, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, robins).await.unwrap();
    let sams = limits::Limits { offline_days: Some(3), ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, sams).await.unwrap();
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let for_phone = s.ask_size("720p").await;
    s.until(&for_phone, "ready").await;

    // Robin opens Bosh on the phone: Sam's for the phone comes too, judged by Sam's limits.
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    assert!(check_in["downloads"].as_array().unwrap().is_empty(), "Robin has none: {check_in}");
    let in_3_days = s.context.now_ms() + 3 * 86_400_000;
    assert_eq!(check_in["play_until"], in_3_days, "Robin's, within Sam's as its main profile");
    let others = check_in["others"].as_array().unwrap();
    assert_eq!(others.len(), 1, "{check_in}");
    let other = &others[0];
    assert_eq!(other["id"], for_phone.as_str());
    assert_eq!(other["profile"], SAM.profile.to_string());
    assert_eq!(other["action"], "collect");
    assert_eq!(other["play_until"], in_3_days, "Sam's offline limit");
    assert!(other.get("title").is_none(), "no title of another profile's: {other}");
    let bytes = other["file"]["bytes"].clone();
    s.collect(&other["file"]).await;
    // Robin reports it on the device, and nothing else of Sam's.
    assert_eq!(s.report("kid", SAMS_PHONE, &for_phone, "on_device").await, StatusCode::NO_CONTENT);
    assert_eq!(s.state_of(&s.list("sam").await, &for_phone), "on_device");
    assert_eq!(s.check_in("kid", SAMS_PHONE).await["others_bytes"], bytes, "the space Sam's takes here");
    assert_eq!(s.report("kid", SAMS_PHONE, &for_phone, "failed").await, StatusCode::FORBIDDEN);

    // Kept for Sam whoever checks in next; once cancelled, its removal is Sam's to report.
    assert_eq!(s.check_in("kid", SAMS_PHONE).await["others"][0]["action"], "keep");
    let cancel = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{for_phone}"), None, None).await;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    assert_eq!(check_in["others"][0]["action"], "remove");
    assert_eq!(check_in["others_bytes"], bytes, "still on the device until it's removed");
    let uri = format!("/api/v1/devices/{SAMS_PHONE}/downloads/{for_phone}");
    let refused = s.send("kid", Method::PUT, &uri, Some(json!({ "state": "removed" })), None).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["details"]["reason"], "not_yours");
    // Another account's profile never reports one of Sam's.
    assert_eq!(s.report("alex", SAMS_PHONE, &for_phone, "removed").await, StatusCode::NOT_FOUND);
    assert_eq!(s.report("sam", SAMS_PHONE, &for_phone, "removed").await, StatusCode::NO_CONTENT);
    assert_eq!(s.state_of(&s.list("sam").await, &for_phone), "");
    assert_eq!(s.check_in("kid", SAMS_PHONE).await["others_bytes"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_downloads_and_sends_where_its_permissions_say() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let may = |devices: &Value, device: Uuid| {
        devices["devices"].as_array().unwrap().iter().find(|d| d["id"] == device.to_string()).unwrap()["may_download"]
            .clone()
    };
    let ask = |device: Uuid, from: Option<Uuid>| {
        let body = json!({ "works": [s.work], "size": "360p", "device": device, "from": from });
        s.send("kid", Method::POST, "/api/v1/conversions", Some(body), None)
    };
    let refused = |answer: Response, reason: &'static str| async move {
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        assert_eq!(json(answer).await["details"]["reason"], reason);
    };

    // A new profile's defaults: downloads on any device, sends to none.
    let robins = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!((may(&robins, SAMS_PHONE), may(&robins, SAMS_LAPTOP)), (json!(true), json!(true)));
    assert_eq!((robins["may_send"].clone(), robins["may_manage"].clone()), (json!(false), json!(false)));
    assert_eq!(robins["any_device"], true);
    assert_eq!(ask(SAMS_PHONE, Some(SAMS_PHONE)).await.status(), StatusCode::CREATED, "for the device it's on");
    refused(ask(SAMS_LAPTOP, Some(SAMS_PHONE)).await, "not_sent").await;
    refused(ask(SAMS_PHONE, None).await, "not_sent").await;

    // Only the phone, and sending: to the phone from anywhere, never to the laptop.
    // Only devices of the account's that keep downloads are chosen.
    let robins_limits = format!("/api/v1/profiles/{}/limits", SAMS_KID.profile);
    let chosen = |devices: Vec<Uuid>| json!({ "download_devices": devices, "send_downloads": true });
    s.device("alex", ALEXS_TABLET, "iPad, Safari").await;
    let set = s.send("sam", Method::PUT, &robins_limits, Some(chosen(vec![ALEXS_TABLET])), None).await;
    assert_eq!(set.status(), StatusCode::UNPROCESSABLE_ENTITY, "Alex's tablet isn't Sam's");
    let set = s.send("sam", Method::PUT, &robins_limits, Some(chosen(vec![SAMS_PHONE])), None).await;
    assert_eq!(set.status(), StatusCode::OK);
    let robins = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!((may(&robins, SAMS_PHONE), may(&robins, SAMS_LAPTOP)), (json!(true), json!(false)));
    assert_eq!(robins["may_send"], true);
    assert_eq!(robins["any_device"], false, "only the phone");
    assert_eq!(ask(SAMS_PHONE, Some(SAMS_LAPTOP)).await.status(), StatusCode::CREATED);
    refused(ask(SAMS_LAPTOP, Some(SAMS_PHONE)).await, "not_there").await;
    refused(ask(SAMS_LAPTOP, Some(SAMS_LAPTOP)).await, "not_there").await;
    // A device added later isn't among those chosen.
    let ipad = Uuid::from_u128(0xd);
    s.device("sam", ipad, "iPad, Safari").await;
    refused(ask(ipad, Some(ipad)).await, "not_there").await;

    // Downloads off: no device at all.
    let off = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, off).await.unwrap();
    let robins = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!((may(&robins, SAMS_PHONE), may(&robins, SAMS_LAPTOP)), (json!(false), json!(false)));
    assert_eq!(robins["any_device"], false, "none at all");
    assert_eq!(ask(SAMS_PHONE, Some(SAMS_PHONE)).await.status(), StatusCode::NOT_FOUND);
    // The main profile sends to every device, whatever its permissions say.
    let narrow = limits::Limits { download_devices: Some(Vec::new()), ..limits::Limits::default() };
    s.api.seer().limits().set(SAM.profile, narrow).await.unwrap();
    let sams = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(
        (may(&sams, SAMS_PHONE), may(&sams, SAMS_LAPTOP), sams["may_send"].clone()),
        (json!(true), json!(true), json!(true))
    );
    let body = json!({ "works": [s.work], "size": "360p", "device": SAMS_LAPTOP, "from": SAMS_PHONE });
    assert_eq!(
        s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await.status(),
        StatusCode::CREATED
    );

    // A chosen device removed is taken out of Robin's chosen ones.
    let set = s.send("sam", Method::PUT, &robins_limits, Some(chosen(vec![SAMS_PHONE])), None).await;
    assert_eq!(set.status(), StatusCode::OK);
    let removed = s.send("sam", Method::DELETE, &format!("/api/v1/devices/{SAMS_PHONE}"), None, None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let read = json(s.send("sam", Method::GET, &robins_limits, None, None).await).await;
    assert_eq!(read["limits"]["download_devices"], json!([]), "{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collection_that_stalled_for_a_week_is_made_again_when_its_device_is_back() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let download = s.ask_size("720p").await;
    s.until(&download, "ready").await;
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let url = check_in["downloads"][0]["file"]["url"].as_str().unwrap().to_owned();
    let first = s.send("nobody", Method::GET, &url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);
    // Another download joins the file later, so the file itself stays young.
    s.clock.advance(6 * DAY);
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let body = json!({ "works": [s.work], "size": "720p", "device": SAMS_LAPTOP });
    assert_eq!(
        s.send("sam", Method::POST, "/api/v1/conversions", Some(body), None).await.status(),
        StatusCode::CREATED
    );

    s.clock.advance(DAY + Duration::from_secs(60));
    let cleared = s.downloads.clear_up().await.unwrap();
    assert_eq!(cleared.stalled, 1);
    assert_eq!(s.state_of(&s.list("sam").await, &download), "waiting");
    assert_eq!(s.send("nobody", Method::GET, &url, None, None).await.status(), StatusCode::NOT_FOUND);
    assert!(files_in(&s.conversions).iter().any(|f| f.ends_with(".mp4")), "the other download holds the file");

    // Back, it takes the file kept for the other.
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let entry = check_in["downloads"].as_array().unwrap().iter().find(|e| e["download"]["id"] == download.as_str());
    assert_eq!(entry.unwrap()["download"]["state"], "ready");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_apps_device_is_listed_as_one_but_never_takes_a_converted_download() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let tv = Uuid::from_u128(0xe);
    s.downloads
        .app_device(s.db.write().await.unwrap(), SAM.account, tv, "Infuse", "Apple TV", "infuse-tv")
        .await
        .unwrap();
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    let kinds: Vec<(Value, Value, Value)> = devices["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["kind"].clone(), d["app"].clone(), d["name"].clone()))
        .collect();
    assert!(kinds.contains(&(json!("app"), json!("Infuse"), json!("Infuse · Apple TV"))), "{devices}");
    assert!(kinds.contains(&(json!("browser"), Value::Null, json!("iPhone, Safari"))), "{devices}");
    // Robin may download there, as an app does its own; a converted download
    // is never for it.
    let robins = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    let app = robins["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "app").unwrap().clone();
    assert_eq!(app["may_download"], true);
    assert_eq!(s.ask("sam", tv).await.status(), StatusCode::NOT_FOUND);
    // A browser saying it's the app's device never takes it over, nor
    // checks in as it.
    let body = json!({ "name": "Not the TV", "keeps_downloads": true });
    let answer = s.send("sam", Method::PUT, &format!("/api/v1/devices/{tv}"), Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    let answer = s.send("sam", Method::GET, &format!("/api/v1/devices/{tv}/downloads"), None, None).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    let app = devices["devices"].as_array().unwrap().iter().find(|d| d["id"] == tv.to_string()).unwrap().clone();
    assert_eq!((app["kind"].clone(), app["name"].clone()), (json!("app"), json!("Infuse · Apple TV")));
}

#[tokio::test]
async fn a_list_of_apps_devices_alone_makes_no_bosh_downloads() {
    let s = server().await;
    s.add_kid().await;
    s.device("kid", SAMS_PHONE, "iPhone, Safari").await;
    let tv = Uuid::from_u128(0xe);
    s.downloads
        .app_device(s.db.write().await.unwrap(), SAM.account, tv, "Infuse", "Apple TV", "infuse-tv")
        .await
        .unwrap();
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.ready("kid").await;
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    let url = check_in["downloads"][0]["file"]["url"].as_str().unwrap().to_owned();

    // Robin is let download only on the TV's app: as Off, for Bosh,
    // sending and managing included.
    let only_tv = Some(vec![tv]);
    let limits = limits::Limits {
        downloads: true,
        download_devices: only_tv,
        send_downloads: true,
        manage_downloads: true,
        ..limits::Limits::default()
    };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    let me = json(s.send("kid", Method::GET, "/api/v1/me", None, None).await).await;
    assert_eq!(me["profile"]["downloads"], false, "{me}");
    assert_eq!(s.send("nobody", Method::GET, &url, None, Some("bytes=0-99")).await.status(), StatusCode::NOT_FOUND);
    let check_in = s.check_in("kid", SAMS_PHONE).await;
    assert_eq!(check_in["downloads"][0]["action"], "remove");
    assert_eq!(check_in["downloads"][0]["download"]["error"], "not_allowed");
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND, "as a profile that doesn't download");
    // The app's own files as they are still are.
    let robins = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    let app = robins["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "app").unwrap().clone();
    assert_eq!(app["may_download"], true, "{robins}");
    assert_eq!((robins["may_send"].clone(), robins["may_manage"].clone()), (json!(false), json!(false)), "{robins}");
    let body = json!({ "name": "Den TV" });
    let answer = s.send("kid", Method::PATCH, &format!("/api/v1/devices/{tv}"), Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);

    // With a browser's device on the list too, Bosh's are back.
    let limits =
        limits::Limits { downloads: true, download_devices: Some(vec![tv, SAMS_PHONE]), ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn past_the_most_apps_devices_the_longest_unseen_not_renamed_makes_way() {
    let s = server().await;
    let account = SAM.account;
    let most = u128::try_from(playback::downloads::DEVICES_AT_MOST).unwrap();
    for n in 0..most {
        s.downloads
            .app_device(
                s.db.write().await.unwrap(),
                account,
                Uuid::from_u128(0x1000 + n),
                "Swiftfin",
                "iPad",
                "swiftfin-ipad",
            )
            .await
            .unwrap();
        s.clock.advance(Duration::from_secs(1));
    }
    // The oldest is renamed, so the next oldest makes way.
    let renamed = Uuid::from_u128(0x1000);
    let body = json!({ "name": "Kitchen iPad" });
    let answer = s.send("sam", Method::PATCH, &format!("/api/v1/devices/{renamed}"), Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let new = Uuid::from_u128(0x2000);
    s.downloads.app_device(s.db.write().await.unwrap(), account, new, "Infuse", "Apple TV", "infuse-tv").await.unwrap();
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    let ids: Vec<String> =
        devices["devices"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(ids.len(), usize::try_from(most).unwrap());
    assert!(ids.contains(&new.to_string()) && ids.contains(&renamed.to_string()));
    assert!(!ids.contains(&Uuid::from_u128(0x1001).to_string()));
}

/// One that's connected keeps its record, however long unseen; with none
/// to make way, a new one isn't kept.
#[tokio::test]
async fn past_the_most_apps_devices_one_connected_never_makes_way() {
    let s = server().await;
    let account = SAM.account;
    let most = u128::try_from(playback::downloads::DEVICES_AT_MOST).unwrap();
    let id = |n: u128| Uuid::from_u128(0x1000 + n);
    let heard = async |n| {
        s.downloads.app_device(s.db.write().await.unwrap(), account, id(n), "Swiftfin", "iPad", "swiftfin-ipad").await
    };
    let kept = async |n| s.downloads.device(account, id(n)).await.unwrap().is_some();
    for n in 0..most {
        heard(n).await.unwrap();
        s.clock.advance(Duration::from_secs(1));
    }
    let oldest = s.downloads.device_open(account, id(0));
    heard(most).await.unwrap();
    assert!(kept(0).await && !kept(1).await && kept(most).await);

    let _rest: Vec<_> = (2..=most).map(|n| s.downloads.device_open(account, id(n))).collect();
    let refused = heard(1).await;
    assert!(matches!(refused, Err(playback::downloads::DownloadError::TooManyDevices)), "{refused:?}");
    drop(oldest);
    heard(1).await.unwrap();
    assert!(!kept(0).await);
}

/// Removing an app's device and signing the app out are one change: where
/// one can't be written neither is, and removing it again does both.
#[tokio::test]
async fn an_apps_device_is_never_removed_with_its_app_left_signed_in() {
    let s = server().await;
    let tv = Uuid::from_u128(0x7e);
    s.downloads
        .app_device(s.db.write().await.unwrap(), SAM.account, tv, "Infuse", "Apple TV", "infuse-tv")
        .await
        .unwrap();
    s.execute(
        "INSERT INTO jellyfin_tokens (id, token_hash, account_id, profile_id, app, device_id, created, last_used)
             SELECT X'01', X'02', account_id, id, 'Infuse', 'infuse-tv', 0, 0 FROM profiles WHERE name = 'sam';
         CREATE TRIGGER refuse_sign_out BEFORE DELETE ON jellyfin_tokens BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .await;
    let remove = || s.send("sam", Method::DELETE, "/api/v1/devices/00000000-0000-0000-0000-00000000007e", None, None);
    let signed_in = async || {
        let count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM jellyfin_tokens");
        count.fetch_one(s.db.read()).await.unwrap()
    };
    assert_eq!(remove().await.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(s.downloads.device(SAM.account, tv).await.unwrap().is_some(), "still there to remove");
    assert_eq!(signed_in().await, 1);

    s.execute("DROP TRIGGER refuse_sign_out").await;
    assert_eq!(remove().await.status(), StatusCode::NO_CONTENT);
    assert!(s.downloads.device(SAM.account, tv).await.unwrap().is_none());
    assert_eq!(signed_in().await, 0);
}

/// A device removed is removed, though its downloads' work can't be
/// ended just after.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_removed_though_its_downloads_files_cant_go_yet() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    assert_eq!(s.ask("sam", SAMS_PHONE).await.status(), StatusCode::CREATED);
    s.execute(
        "CREATE TRIGGER refuse_keeping BEFORE UPDATE OF kept ON download_files
         BEGIN SELECT RAISE(ABORT, 'refused'); END;
         CREATE TRIGGER refuse_going BEFORE DELETE ON download_files BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .await;
    let uri = format!("/api/v1/devices/{SAMS_PHONE}");
    assert_eq!(s.send("sam", Method::DELETE, &uri, None, None).await.status(), StatusCode::NO_CONTENT);
    assert!(s.downloads.device(SAM.account, SAMS_PHONE).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manager_is_told_who_downloads_only_on_chosen_devices() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let robins_limits = format!("/api/v1/profiles/{}/limits", SAMS_KID.profile);
    let chosen = json!({ "download_devices": [SAMS_PHONE] });
    let set = s.send("sam", Method::PUT, &robins_limits, Some(chosen), None).await;
    assert_eq!(set.status(), StatusCode::OK);

    // Sam manages: Robin's list, for what removing the phone leaves Robin with.
    let devices = json(s.send("sam", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["chosen"], json!([{ "profile": SAMS_KID.profile, "name": "Robin", "devices": [SAMS_PHONE] }]));
    // Robin doesn't: told nothing of anyone's.
    let devices = json(s.send("kid", Method::GET, "/api/v1/devices", None, None).await).await;
    assert_eq!(devices["chosen"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profiles_limits_say_whether_its_the_main_one_and_offer_the_accounts_devices() {
    let s = server().await;
    s.add_kid().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let robins =
        json(s.send("sam", Method::GET, &format!("/api/v1/profiles/{}/limits", SAMS_KID.profile), None, None).await)
            .await;
    assert_eq!((robins["main"].clone(), robins["has_pin"].clone()), (json!(false), json!(false)));
    assert_eq!(
        robins["devices"],
        json!([{ "id": SAMS_PHONE, "kind": "browser", "name": "iPhone, Safari", "seen": s.context.now_ms() }])
    );
    let sams =
        json(s.send("sam", Method::GET, &format!("/api/v1/profiles/{}/limits", SAM.profile), None, None).await).await;
    assert_eq!(sams["main"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_playback_settings_say_what_converted_downloads_take_now() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let read =
        || async { json(s.send("sams-admin", Method::GET, "/api/v1/playback/settings", None, None).await).await };
    assert_eq!(read().await["conversions_in_use_bytes"], 0);
    let made = s.ask_size("720p").await;
    s.until(&made, "ready").await;
    let bytes: i64 = sqlx::query_scalar("SELECT SUM(bytes) FROM download_files WHERE state = 'ready'")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(bytes > 0);
    assert_eq!(read().await["conversions_in_use_bytes"], bytes);
}

/// Each file on the server: its size, audio track, and whether it's kept,
/// in that order.
async fn files_held(s: &Server) -> Vec<(String, i64, bool)> {
    let mut rows: Vec<(String, i64, bool)> = sqlx::query_as("SELECT size, audio, kept IS NOT NULL FROM download_files")
        .fetch_all(s.db.read())
        .await
        .unwrap();
    rows.sort();
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_kept_once_collected_goes_to_another_device_without_a_second_conversion() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    // Sent to the wrong device first, collected there, then removed.
    let wrong = s.ask_size("720p").await;
    s.until(&wrong, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(s.report("sam", SAMS_PHONE, &wrong, "removed").await, StatusCode::NO_CONTENT);
    assert_eq!(kept(&s).await, 1, "no download needs it: kept");

    // Kept across a restart: the server started again over the same data.
    let again = playback::Downloads::new(s.playback.clone(), s.conversions.clone());
    again.set_disk_space(roomy());
    again.set_look_every(LOOK_EVERY);
    again.resume().await.unwrap();
    assert_eq!(again.clear_up().await.unwrap().files, 0);
    assert_eq!(kept(&s).await, 1);
    assert!(files_in(&s.conversions).iter().any(|f| f.ends_with(".mp4")));

    // The right device: the same kind is ready at once, no conversion made.
    let right = s.ask_size_for(SAMS_LAPTOP, "720p").await;
    assert_eq!(right["state"], "ready");
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1, "converted once");
    assert_eq!(kept(&s).await, 0, "needed again");
    let check_in = s.check_in("sam", SAMS_LAPTOP).await;
    assert_eq!(check_in["downloads"][0]["action"], "collect");
    assert_eq!(s.collect(&check_in["downloads"][0]["file"]).await, s.fake.converted());

    // Another kind is converted as ever.
    let smaller = s.ask_size_for(SAMS_LAPTOP, "360p").await;
    s.until(smaller["id"].as_str().unwrap(), "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2);

    // A canceled download's file is kept too.
    let cancel = s
        .send("sam", Method::DELETE, &format!("/api/v1/conversions/{}", smaller["id"].as_str().unwrap()), None, None)
        .await;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
    assert_eq!(kept(&s).await, 1);

    // One its device couldn't collect isn't kept: it may be what's wrong.
    let right = right["id"].as_str().unwrap();
    assert_eq!(s.report("sam", SAMS_LAPTOP, right, "failed").await, StatusCode::NO_CONTENT);
    assert_eq!(files_held(&s).await, [("360p".into(), 1, true)]);

    // The copy's file written again: what was kept of it isn't taken, and
    // it's made again.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET modified = modified + 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let again = s.ask_size_for(SAMS_LAPTOP, "360p").await;
    s.until(again["id"].as_str().unwrap(), "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 3);
    assert_eq!(files_held(&s).await, [("360p".into(), 1, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn kept_files_go_first_to_keep_to_the_budget_oldest_kept_first_and_never_one_being_fetched() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    // The oldest: ready for the laptop, not collected.
    let waiting_for_laptop = s.ask_size_for(SAMS_LAPTOP, "540p").await;
    let waiting_for_laptop = waiting_for_laptop["id"].as_str().unwrap().to_owned();
    s.until(&waiting_for_laptop, "ready").await;
    s.clock.advance(Duration::from_secs(60));
    // Then two collected on the phone, kept a minute apart.
    for size in ["720p", "1080p"] {
        let id = s.ask_size(size).await;
        s.until(&id, "ready").await;
        s.collect_all("sam", SAMS_PHONE).await;
        s.clock.advance(Duration::from_secs(60));
    }
    // And one the phone is fetching.
    let fetching = s.ask_size("360p").await;
    s.until(&fetching, "ready").await;
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    let entry = check_in["downloads"].as_array().unwrap().iter().find(|e| e["download"]["id"] == fetching.as_str());
    let url = entry.unwrap()["file"]["url"].as_str().unwrap().to_owned();
    let first = s.send("nobody", Method::GET, &url, None, Some("bytes=0-99")).await;
    assert_eq!(first.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        files_held(&s).await,
        [("1080p".into(), 1, true), ("360p".into(), 1, false), ("540p".into(), 1, false), ("720p".into(), 1, true)]
    );
    // As big as real ones: 2.5 GB against a 2 GB budget.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE download_files SET bytes = CASE size WHEN '360p' THEN 100000000 WHEN '1080p' THEN 500000000
             ELSE 950000000 END",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.playback.change_settings(|settings| settings.conversions_budget_gb = 2).await.unwrap();

    // Another file won't fit: the oldest kept goes first, before the
    // older ready one a device has still to collect, and that's room
    // enough.
    let asked = json(s.ask("sam", SAMS_PHONE).await).await;
    let french = asked["downloads"][0]["id"].as_str().unwrap().to_owned();
    s.until(&french, "ready").await;
    assert_eq!(
        files_held(&s).await,
        [("1080p".into(), 1, true), ("1080p".into(), 2, false), ("360p".into(), 1, false), ("540p".into(), 1, false)]
    );
    assert_eq!(s.state_of(&s.list("sam").await, &waiting_for_laptop), "ready");

    // A lower budget: the last kept goes, then the oldest ready one, never
    // the one being fetched.
    s.playback.change_settings(|settings| settings.conversions_budget_gb = 1).await.unwrap();
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 2);
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &waiting_for_laptop), "waiting");
    assert_eq!(s.state_of(&list, &fetching), "collecting");
    assert_eq!(s.state_of(&list, &french), "ready");
    assert_eq!(files_held(&s).await, [("1080p".into(), 2, false), ("360p".into(), 1, false)]);

    // What converted downloads take counts kept files.
    let held = s.downloads.held_bytes().await.unwrap();
    assert_eq!(held, 100_000_000 + CONVERTED as u64);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_file_goes_after_30_days_or_once_its_copy_is_gone() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = s.ask_size("720p").await;
    s.until(&first, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(kept(&s).await, 1);

    // Past the grace period, it's still kept: no device waits for it.
    s.clock.advance(29 * DAY);
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 0);
    assert_eq!(kept(&s).await, 1);
    s.clock.advance(DAY + Duration::from_secs(60));
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 1);
    assert_eq!(kept(&s).await, 0);
    assert!(!files_in(&s.conversions).iter().any(|f| f.ends_with(".mp4")), "its file and subtitles go");
    assert_eq!(s.state_of(&s.list("sam").await, &first), "on_device", "what's on the device stays");

    // One whose copy is gone goes at the next clear-up.
    let second = s.ask_size("360p").await;
    s.until(&second, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(kept(&s).await, 1);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM copy_parts WHERE copy_id = ?1").bind(s.copy).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 1);
    assert_eq!(kept(&s).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn kept_files_go_before_a_conversion_waits_for_disk_space() {
    use std::sync::atomic::AtomicI64;
    let s = server().await;
    // A disk 5 GB short of its first threshold by `slack`, less what
    // `conversions/` holds.
    let slack = Arc::new(AtomicI64::new(1_000_000_000_000));
    let measure: playback::downloads::DiskSpace = {
        let (slack, folder) = (slack.clone(), s.conversions.clone());
        Arc::new(move |_: &std::path::Path| {
            let free = 5_000_000_000 + slack.load(Ordering::SeqCst) - i64::try_from(bytes_in(&folder)).unwrap();
            Some((u64::try_from(free.max(0)).unwrap(), 100_000_000_000))
        })
    };
    s.downloads.set_disk_space(measure);
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let first = s.ask_size("720p").await;
    s.until(&first, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    let held = i64::try_from(bytes_in(&s.conversions)).unwrap();

    // Low on space with it, enough without: the clear-up lets it go.
    slack.store(held / 2, Ordering::SeqCst);
    assert_eq!(s.downloads.clear_up().await.unwrap().files, 1);
    assert_eq!(kept(&s).await, 0);

    // So does a conversion, before it waits.
    let second = s.ask_size("540p").await;
    s.until(&second, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(kept(&s).await, 1);
    slack.store(held / 2, Ordering::SeqCst);
    let third = s.ask_size("360p").await;
    s.until(&third, "ready").await;
    assert_eq!(files_held(&s).await, [("360p".into(), 1, false)]);

    // Nothing kept to let go: the next waits for disk space, and a file a
    // device has still to collect stays.
    slack.store(-1_000_000_000, Ordering::SeqCst);
    let fourth = s.ask_size("1080p").await;
    let file: Uuid = sqlx::query_scalar("SELECT file_id FROM downloads WHERE id = ?1")
        .bind(Uuid::parse_str(&fourth).unwrap())
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let mut waited = false;
    for _ in 0..2_000 {
        // Its conversion held, to look again later: not running, not before
        // then.
        let waits: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'playback.downloads' AND subject = ?1 AND running = 0
                 AND not_before > 0",
        )
        .bind(file.to_string())
        .fetch_one(s.db.read())
        .await
        .unwrap();
        if waits > 0 {
            waited = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(waited, "it waits for disk space");
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &fourth), "queued");
    assert_eq!(s.state_of(&list, &third), "ready");
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_copies_the_video_and_is_kept_and_shared_like_any_size() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    // The film, H.264 at 1080p in SDR, offers its own video.
    let work = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
    let kbps = work["copies"][0]["original_kbps"].as_u64().unwrap();
    assert!(kbps > 0);
    // Each size with the copy it takes, and its bitrate with its sound's.
    let sizes = |work: &Value| -> Vec<(String, u64)> {
        let sizes = work["downloads"].as_array().unwrap().iter();
        sizes
            .map(|d| {
                assert_eq!(d["copy"], json!(s.copy));
                (d["size"].as_str().unwrap().to_owned(), d["kbps"].as_u64().unwrap())
            })
            .collect()
    };
    let ladder = [("1080p", 8_192), ("720p", 4_192), ("540p", 2_192), ("360p", 892)].map(|(s, k)| (s.to_owned(), k));
    assert_eq!(sizes(&work)[0], ("original".to_owned(), kbps + 192));
    assert_eq!(sizes(&work)[1..], ladder);

    let first = s.ask_size_for(SAMS_PHONE, "original").await;
    assert_eq!(first["size"], "original");
    let first = first["id"].as_str().unwrap().to_owned();
    s.until(&first, "ready").await;
    {
        let asked = s.fake.conversions.lock().unwrap();
        let video = asked[0].video.as_ref().unwrap();
        assert_eq!(video.mode, transcoder_api::VideoMode::Copy, "the video copied as it is");
        assert_eq!((video.max_height, video.max_bitrate_kbps), (None, None));
        let audio = asked[0].audio.as_ref().unwrap();
        assert_eq!((audio.codec, audio.channels), (transcoder_api::AudioCodec::Aac, Some(2)));
    }
    // Collected, then removed: kept, and taken by another device at once.
    s.collect_all("sam", SAMS_PHONE).await;
    assert_eq!(s.report("sam", SAMS_PHONE, &first, "removed").await, StatusCode::NO_CONTENT);
    assert_eq!(kept(&s).await, 1);
    let again = s.ask_size_for(SAMS_LAPTOP, "original").await;
    assert_eq!(again["state"], "ready");
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1, "one file for the kind");
    // 1080p is another kind.
    let other = s.ask_size_for(SAMS_LAPTOP, "1080p").await;
    s.until(other["id"].as_str().unwrap(), "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2);
    assert_eq!(files_held(&s).await, [("1080p".into(), 1, false), ("original".into(), 1, false)]);

    // An HEVC copy offers no original: asked for, it's the largest that fits.
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let hevc = probe.replacen("\"h264\"", "\"hevc\"", 1);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1").bind(hevc).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let work = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
    assert!(work["copies"][0].get("original_kbps").is_none());
    assert_eq!(sizes(&work), ladder);
    let fallen = s.ask_size_for(SAMS_PHONE, "original").await;
    assert_eq!(fallen["size"], "1080p");
}

/// Turns the film's copy into HEVC, as a file replaced since it was asked
/// for: its video can't be copied any more.
async fn copy_becomes_hevc(s: &Server) {
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1")
        .bind(probe.replacen("\"h264\"", "\"hevc\"", 1))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// An original of the film for Sam's phone, its file converting when the
/// server stopped: `(file, download)`.
async fn original_cut_short(s: &Server) -> (Uuid, Uuid) {
    download_left(s, 1, "original", "converting").await
}

/// Sam's `n`th download of the film for his phone, at `size`, in `state` when the
/// server stopped, as is its file: `(file, download)`.
async fn download_left(s: &Server, n: u8, size: &str, state: &str) -> (Uuid, Uuid) {
    let (file, download) = (Uuid::from_u128(0xf0 + u128::from(n)), Uuid::from_u128(0xd0 + u128::from(n)));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO download_files (id, copy_id, size, audio, burned, state, created)
         VALUES (?1, ?2, ?3, 1, -1, ?4, 0)",
    )
    .bind(file)
    .bind(s.copy)
    .bind(size)
    .bind(state)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downloads (id, account_id, profile_id, device_id, work_id, copy_id, size, audio, burned,
             file_id, state, asked, ask_size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, -1, ?8, ?9, ?10, ?7)",
    )
    .bind(download)
    .bind(SAM.account)
    .bind(SAM.profile)
    .bind(SAMS_PHONE)
    .bind(s.work)
    .bind(s.copy)
    .bind(size)
    .bind(file)
    .bind(state)
    .bind(n)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (file, download)
}

/// Has `file` be made in the turn of `whose`, who asked for the `next` download.
async fn in_turn(s: &Server, whose: Viewer, file: Uuid, next: Uuid) {
    let mut tx = s.db.write().await.unwrap();
    for (query, id) in [
        ("UPDATE download_files SET turn_of = ?1 WHERE id = ?2", file),
        ("UPDATE downloads SET profile_id = ?1 WHERE id = ?2", next),
    ] {
        sqlx::query(query).bind(whose.profile).bind(id).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// The next of a person whose turn it was goes on where their download takes a
/// file made already, though nothing is converted for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_made_already_lets_its_persons_next_go_on() {
    // So does that of another whose turn it was, though the download isn't theirs.
    for whose in [SAM, SAMS_KID] {
        let s = server().await;
        s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
        s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
        s.add_kid().await;
        let made = s.ask_size_for(SAMS_LAPTOP, "1080p").await["id"].as_str().unwrap().to_owned();
        s.until(&made, "ready").await;
        let mut files = files_in(&s.conversions);
        copy_becomes_hevc(&s).await;
        let (file, download) = download_left(&s, 1, "original", "queued").await;
        let (next_file, next) = download_left(&s, 2, "540p", "queued").await;
        in_turn(&s, whose, file, next).await;
        // Asked for one at a time, as they were: the server didn't restart since.
        s.jobs.queue(playback::downloads::DOWNLOADS, &file.to_string(), jobs::Class::Upkeep, false).await.unwrap();
        s.until(&download.to_string(), "ready").await;
        files.extend(made_of(next_file));
        files.sort();
        s.holds(&files).await;
    }
}

/// The files made of `file`, whole, with its subtitles.
fn made_of(file: Uuid) -> [String; 2] {
    [format!("{}.3.vtt", file.simple()), format!("{}.mp4", file.simple())]
}

/// A download whose film, or whose subtitles, a read error cuts short is tried
/// again, nothing of it kept, and its person's others go on meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_cut_short_by_a_read_error_is_tried_again_and_the_next_goes_on() {
    for (wrong, conversions) in [(Wrong::FilmCut, 2), (Wrong::SubtitlesCut, 1)] {
        let s = server().await;
        s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
        s.fake.wrong.lock().unwrap().push(wrong);
        let (cut_file, cut) = download_left(&s, 1, "720p", "queued").await;
        let (next_file, next) = download_left(&s, 2, "540p", "queued").await;
        s.downloads.resume().await.unwrap();
        let list = s.until(&next.to_string(), "ready").await;
        assert_eq!(s.state_of(&list, &cut.to_string()), "queued", "{wrong:?}");
        s.holds(&made_of(next_file)).await;
        // One whose subtitles can't be read isn't converted for nothing.
        assert_eq!(s.fake.conversions.lock().unwrap().len(), conversions, "{wrong:?}");

        s.clock.advance(Duration::from_secs(60));
        s.jobs.wake();
        s.until(&cut.to_string(), "ready").await;
        let mut made = [made_of(cut_file), made_of(next_file)].concat();
        made.sort();
        s.holds(&made).await;
    }
}

/// Where none of a person's can be read, two are in line at most, whatever they
/// asked for: others' turns come as well.
#[tokio::test(flavor = "multi_thread")]
async fn two_downloads_of_a_person_that_cannot_be_read_are_in_line_at_most() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    *s.fake.wrong.lock().unwrap() = vec![Wrong::SubtitlesCut; 3];
    for (n, size) in [(1, "720p"), (2, "540p"), (3, "360p")] {
        download_left(&s, n, size, "queued").await;
    }
    s.downloads.resume().await.unwrap();
    s.tried(2).await;
    // The second's failure is written after it would have queued a third.
    assert_eq!(s.jobs.list(9).await.unwrap().len(), 2);
    s.fake.wrong.lock().unwrap().clear();
    s.clock.advance(Duration::from_secs(60));
    s.jobs.wake();
    s.ready("sam").await;
}

/// Where someone else still waits for one that can't be read, the person whose
/// turn it was has their next go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_cannot_be_read_lets_the_next_of_whose_turn_it_was_go_on() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.add_kid().await;
    s.fake.wrong.lock().unwrap().push(Wrong::SubtitlesCut);
    let (cut_file, _) = download_left(&s, 1, "720p", "queued").await;
    let (next_file, next) = download_left(&s, 2, "540p", "queued").await;
    in_turn(&s, SAMS_KID, cut_file, next).await;
    s.downloads.resume().await.unwrap();
    s.holds(&made_of(next_file)).await;
}

/// One whose subtitles the transcoder was away for isn't made without them.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_waits_for_its_subtitles_while_the_transcoder_is_away() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.fake.wrong.lock().unwrap().push(Wrong::SubtitlesBusy);
    let (file, download) = download_left(&s, 1, "720p", "queued").await;
    s.downloads.resume().await.unwrap();
    s.tried(1).await;
    assert!(s.fake.conversions.lock().unwrap().is_empty());
    s.clock.advance(Duration::from_secs(60));
    s.jobs.wake();
    s.until(&download.to_string(), "ready").await;
    s.holds(&made_of(file)).await;
}

/// One canceled while its subtitles are read out lets the next go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_canceled_while_its_subtitles_are_read_makes_way() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.fake.wrong.lock().unwrap().push(Wrong::SubtitlesHang);
    let first = s.ask_size("720p").await;
    for _ in 0..2_000 {
        if !s.fake.subtitles.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let next = s.ask_size("540p").await;
    let canceled = s.send("sam", Method::DELETE, &format!("/api/v1/conversions/{first}"), None, None).await;
    assert_eq!(canceled.status(), StatusCode::NO_CONTENT);
    s.until(&next, "ready").await;
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1);
}

/// One whose file can't be read to its end at the last try either is given up
/// on, as any that can't be made for days is.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_cut_short_at_every_try_fails_in_the_end() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    *s.fake.wrong.lock().unwrap() = vec![Wrong::SubtitlesCut; 2];
    let download = s.ask_size("720p").await;
    let mut failed = false;
    for _ in 0..2_000 {
        failed = s.jobs.list(1).await.unwrap().first().is_some_and(|job| job.attempts == 1 && !job.running);
        if failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(failed);
    // As if every try but the last had been.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE jobs SET attempts = ?1, again = 0").bind(jobs::ATTEMPTS - 1).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.clock.advance(Duration::from_secs(60));
    s.jobs.wake();
    let list = s.until(&download, "failed").await;
    assert_eq!(list["downloads"][0]["error"], "gave_up");
    assert_eq!(s.fake.subtitles.lock().unwrap().len(), 2);
    assert!(s.fake.conversions.lock().unwrap().is_empty());
    s.holds(&[]).await;
}

/// One the transcoder can't make, its file read, fails at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_cannot_be_made_is_not_tried_again() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.fake.wrong.lock().unwrap().push(Wrong::Film);
    let download = s.ask_size("720p").await;
    let list = s.until(&download, "failed").await;
    assert_eq!(list["downloads"][0]["error"], "conversion");
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1);
    s.holds(&[]).await;
    // Its run says it failed and why, by the key the download has.
    let failures = jobs::RunFilter { failures: true, ..Default::default() };
    let run = s.until_runs(&failures, 1).await.remove(0);
    assert_eq!((run.kind.as_str(), run.done, run.failed), (playback::downloads::DOWNLOADS, 0, 1), "{run:?}");
    assert_eq!((run.outcome, run.error.as_deref()), (jobs::Outcome::Finished, Some("conversion")));
    assert_eq!(run.summary.as_deref(), Some("The download couldn't be made"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_whose_copy_changed_before_its_turn_is_made_and_recorded_at_the_ladder() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    copy_becomes_hevc(&s).await;
    let (_, download) = original_cut_short(&s).await;
    s.downloads.resume().await.unwrap();
    let list = s.until(&download.to_string(), "ready").await;
    assert_eq!(list["downloads"][0]["size"], "1080p", "said as what it is");
    let video = s.fake.conversions.lock().unwrap()[0].video.clone().unwrap();
    assert_eq!(video.mode, transcoder_api::VideoMode::Transcode);
    assert_eq!(files_held(&s).await, [("1080p".into(), 1, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_whose_copy_changed_takes_the_file_made_at_that_size_already() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    // 1080p with the same audio, made and kept.
    let made = s.ask_size_for(SAMS_LAPTOP, "1080p").await;
    let made = made["id"].as_str().unwrap().to_owned();
    s.until(&made, "ready").await;
    copy_becomes_hevc(&s).await;
    let (file, download) = original_cut_short(&s).await;
    s.downloads.resume().await.unwrap();
    let list = s.until(&download.to_string(), "ready").await;
    let found = list["downloads"].as_array().unwrap().iter().find(|d| d["id"] == download.to_string()).unwrap();
    assert_eq!(found["size"], "1080p");
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1, "no second conversion");
    let gone: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_files WHERE id = ?1")
        .bind(file)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(gone, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_being_collected_tells_each_percent_its_device_fetched() {
    let s = server_converting(THREE_CHUNKS).await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let mut changes = s.downloads.changes();
    let made = s.ask_size("720p").await;
    s.until(&made, "ready").await;
    // Told of a moment after its state says so.
    for change in ["asked for", "converting", "ready"] {
        let told = tokio::time::timeout(Duration::from_secs(30), changes.recv()).await;
        assert!(!told.expect(change).unwrap().progress, "{change}");
    }
    // In the queue, counted alone as it's listed.
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 1);
    assert_eq!(s.downloads.queue_count(&[ALEX.profile]).await.unwrap(), 0);
    let check_in = s.check_in("sam", SAMS_PHONE).await;
    s.collect(&check_in["downloads"][0]["file"]).await;
    let mut told = Vec::new();
    while let Ok(changed) = changes.try_recv() {
        told.push(changed.progress);
    }
    // Its first chunk makes it collecting, which its device checks in for; the other two, only further on.
    assert_eq!(told, [false, true, true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn browsers_only_connected_make_room_for_one_that_keeps_downloads() {
    let s = server().await;
    let id = |n: u128| Uuid::from_u128(0x100 + n);
    // The longest unseen: one named, one removing downloads once watched,
    // one that keeps downloads; then as many only connected as the
    // account keeps.
    for n in 0..2 {
        s.downloads.browser_connected(SAM.account, id(n), "Chrome on Mac").await.unwrap();
    }
    let uri = |n| format!("/api/v1/devices/{}", id(n));
    let name = json!({ "name": "Studio" });
    assert_eq!(s.send("sam", Method::PATCH, &uri(0), Some(name), None).await.status(), StatusCode::OK);
    let set = json!({ "remove_watched": true });
    assert_eq!(s.send("sam", Method::PATCH, &uri(1), Some(set), None).await.status(), StatusCode::OK);
    s.device("sam", id(2), "Mac, Safari").await;
    for n in 3..playback::downloads::DEVICES_AT_MOST as u128 {
        s.clock.advance(Duration::from_secs(1));
        assert!(s.downloads.browser_connected(SAM.account, id(n), "Firefox on Linux").await.unwrap().is_some());
    }
    // One recorded keeps its place.
    s.device("sam", id(2), "Mac, Safari").await;
    // The longest unseen only connected makes way for a new one.
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let gone = s.send("sam", Method::GET, &uri(3), None, None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    for n in 0..3 {
        assert_eq!(s.send("sam", Method::GET, &uri(n), None, None).await.status(), StatusCode::OK, "{n}");
    }
}

/// At the most browsers, and once long unseen, one with a tab open keeps
/// its record however long it's idle (playback.md#an-accounts-devices).
#[tokio::test]
async fn a_browser_with_a_tab_open_keeps_its_record_while_others_make_way() {
    let s = server().await;
    let id = |n: u128| Uuid::from_u128(0x100 + n);
    let recorded = async |n| s.downloads.device(SAM.account, id(n)).await.unwrap().is_some();
    let connect = async |n| {
        s.clock.advance(Duration::from_secs(1));
        s.downloads.browser_connected(SAM.account, id(n), "Firefox on Linux").await.unwrap()
    };
    let most = playback::downloads::DEVICES_AT_MOST as u128;
    let tabs = [s.downloads.device_open(SAM.account, id(0)), s.downloads.device_open(SAM.account, id(0))];
    // Another account's tab on a browser with the same id is no matter.
    let _alexs = s.downloads.device_open(Uuid::from_u128(0xa1), id(1));
    for n in 0..most {
        assert!(connect(n).await.is_some());
    }
    assert!(connect(most).await.is_some());
    assert!(recorded(0).await, "idle the longest, but open");
    assert!(!recorded(1).await, "the longest unseen of the others made way");

    // Unseen past a month, but open: the daily clear-up leaves it too.
    s.clock.advance(Duration::from_secs(31 * 24 * 3600));
    s.downloads.clear_up().await.unwrap();
    assert!(recorded(0).await);
    assert!(!recorded(2).await);
    // Until its last tab goes.
    let [first, last] = tabs;
    drop(first);
    s.downloads.clear_up().await.unwrap();
    assert!(recorded(0).await);
    drop(last);
    s.downloads.clear_up().await.unwrap();
    assert!(!recorded(0).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_removed_that_connects_again_says_again_it_keeps_downloads() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let removed = s.send("sam", Method::DELETE, &format!("/api/v1/devices/{SAMS_PHONE}"), None, None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    s.downloads.browser_connected(SAM.account, SAMS_PHONE, "Safari on iPhone").await.unwrap();
    // Its check-in finds it unknown, so it says what it is again.
    let answer = s.send("sam", Method::GET, &format!("/api/v1/devices/{SAMS_PHONE}/downloads"), None, None).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.check_in("sam", SAMS_PHONE).await;
}
