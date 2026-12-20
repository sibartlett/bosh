//! How soon a library's first scan is ready and probed, measured rather
//! than tested: a TV library of many small files, read through a source
//! that waits as a hard disk seeks, scanned and probed by the job queue
//! with a fake transcoder whose probes seek the same disk. Ignored, as it
//! takes minutes and its numbers depend on the computer; run it with
//!
//! ```text
//! cargo nextest run -p playback --run-ignored only --no-capture onboarding
//! ```
//!
//! and `BENCH_SHOWS`, `BENCH_EPISODES`, `BENCH_SEEK_MS`, `BENCH_HEADS` (a
//! disk's seeks served at once: 1 for one disk, 4 for an array of four),
//! `BENCH_PROBE_SEEKS`, `BENCH_PROBE_MS` (a probe's processor time) and
//! `BENCH_MINUTES` (when to give up) to change what it measures.

#![allow(clippy::unwrap_used, clippy::print_stdout)]

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use catalog::{Catalog, NewLibrary, NewLocation};
use context::Context;
use futures_util::stream::BoxStream;
use integrations::{BoxFuture, Config, Connection, ConnectionContext, Health, Integration, OpenError, Opened};
use integrations::{Role, RoleHandle, Secrets, Summary};
use playback::{Prober, Transcoder, Transcoders};
use reqwest::Url;
use sources_api::{Backend, ByteStream, Capabilities, Entry, Locator, Reader, Source, SourceError, SourcePath};
use tokio::sync::Semaphore;
use transcoder_api::{API_VERSION, Capabilities as TranscoderCapabilities, Limits, MediaInfo, MediaStream};
use transcoder_api::{StreamKind, TranscoderInfo};

const TOKEN: &str = "a-token-long-enough-to-take";
/// The first titles, by name: what Home's A to Z shows first, and where a
/// first scan's order begins.
const FIRST: usize = 50;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// A disk: `heads` seeks at once, each taking `seek`.
struct Disk {
    heads: Semaphore,
    seek: Duration,
}

impl Disk {
    async fn seek(&self) {
        let _head = self.heads.acquire().await.unwrap();
        tokio::time::sleep(self.seek).await;
    }
}

struct Slow(Arc<Disk>);

struct SlowConnection(Arc<dyn Backend>);

struct SlowBackend(Arc<Disk>);

struct SlowSource {
    inner: Arc<dyn Source>,
    disk: Arc<Disk>,
}

impl Integration for Slow {
    fn id(&self) -> &'static str {
        "slow"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::Source]
    }

    fn config_schema(&self) -> schemars::Schema {
        schemars::Schema::try_from(serde_json::json!({ "type": "object" })).unwrap()
    }

    fn open<'a>(&'a self, _: ConnectionContext, _: Config, _: Secrets) -> BoxFuture<'a, Result<Opened, OpenError>> {
        let backend: Arc<dyn Backend> = Arc::new(SlowBackend(self.0.clone()));
        let opened = Opened { connection: Arc::new(SlowConnection(backend)), summary: Summary::default() };
        Box::pin(std::future::ready(Ok(opened)))
    }
}

impl Connection for SlowConnection {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(std::future::ready(Health::Online))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Source).then(|| sources_api::backend_handle(self.0.clone()))
    }
}

impl Backend for SlowBackend {
    fn at(&self, root: &str) -> Result<Arc<dyn Source>, SourceError> {
        let inner = sources_local::LocalBackend.at(root)?;
        Ok(Arc::new(SlowSource { inner, disk: self.0.clone() }))
    }
}

impl Source for SlowSource {
    fn capabilities(&self) -> &Capabilities {
        self.inner.capabilities()
    }

    /// Listing is as quick as the folders are cached: not what's measured.
    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry, SourceError>> {
        self.inner.walk(under)
    }

    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>, SourceError>> {
        self.inner.stat(path)
    }

    /// A seek, then the bytes.
    fn read<'a>(
        &'a self,
        path: &'a SourcePath,
        range: Option<Range<u64>>,
    ) -> BoxFuture<'a, Result<ByteStream, SourceError>> {
        Box::pin(async move {
            self.disk.seek().await;
            self.inner.read(path, range).await
        })
    }

    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator, SourceError>> {
        self.inner.locate(path, reader)
    }
}

/// A transcoder whose probes seek the disk `seeks` times, then work for
/// `work`.
#[derive(Clone)]
struct Probes {
    disk: Arc<Disk>,
    seeks: u64,
    work: Duration,
}

async fn transcoder_info() -> impl IntoResponse {
    Json(TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: API_VERSION,
        capabilities: TranscoderCapabilities {
            ffprobe_available: true,
            probe_version: 1,
            ..TranscoderCapabilities::default()
        },
        limits: Limits { max_jobs: 8, max_hw_jobs: 0 },
        ..TranscoderInfo::default()
    })
}

async fn probe(State(probes): State<Probes>) -> impl IntoResponse {
    for _ in 0..probes.seeks {
        probes.disk.seek().await;
    }
    // FFprobe's own work: the processor's, not the disk's.
    tokio::time::sleep(probes.work).await;
    Json(MediaInfo {
        container: Some("mkv".into()),
        duration_ms: Some(2_700_000),
        streams: vec![MediaStream {
            index: 0,
            kind: StreamKind::Video,
            codec: "h264".into(),
            width: Some(1920),
            height: Some(1080),
            ..MediaStream::default()
        }],
        ..MediaInfo::default()
    })
}

/// Seconds since `start`, to a tenth.
fn secs(start: SystemTime, at: Option<SystemTime>) -> String {
    at.map_or_else(|| "-".to_owned(), |at| format!("{:.1}", at.duration_since(start).unwrap_or_default().as_secs_f64()))
}

/// This process's processor time so far, in seconds, as `ps` says it.
fn cpu_seconds() -> f64 {
    let out =
        std::process::Command::new("ps").args(["-o", "time=", "-p", &std::process::id().to_string()]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().split(':').fold(0.0, |total, part| total * 60.0 + part.parse::<f64>().unwrap_or(0.0))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement, minutes long"]
async fn onboarding() {
    let shows = env("BENCH_SHOWS", 150) as usize;
    let episodes = env("BENCH_EPISODES", 20) as usize;
    let disk = Arc::new(Disk {
        heads: Semaphore::new(env("BENCH_HEADS", 1) as usize),
        seek: Duration::from_millis(env("BENCH_SEEK_MS", 12)),
    });
    let probes = Probes {
        disk: disk.clone(),
        seeks: env("BENCH_PROBE_SEEKS", 3),
        work: Duration::from_millis(env("BENCH_PROBE_MS", 100)),
    };
    let give_up = Duration::from_secs(env("BENCH_MINUTES", 15) * 60);

    let dir = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    for show in 0..shows {
        let folder = media.path().join(format!("Show {show:03} (2001)")).join("Season 01");
        std::fs::create_dir_all(&folder).unwrap();
        for episode in 1..=episodes {
            let name = format!("Show {show:03} (2001) - S01E{episode:02}.mkv");
            let bytes: Vec<u8> = name.bytes().cycle().take(8 * 1024).collect();
            let path = folder.join(name);
            std::fs::write(&path, bytes).unwrap();
            // Long there, so none waits to settle.
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
        }
    }
    let total = shows * episodes;
    let first = FIRST.min(shows) * episodes;

    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::system();
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(Slow(disk.clone()))).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let slow = connections.registry().get("slow").unwrap().clone();
    let info = connections.store().create(slow.as_ref(), "Slow", &[Role::Source], serde_json::json!({})).await.unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: info.id, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = added.locations[0].id;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router =
        axum::Router::new().route("/v1/info", get(transcoder_info)).route("/v1/probe", post(probe)).with_state(probes);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let transcoders = Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap());

    let scanner = scan::Scanner::with_follow_ups(
        context.clone(),
        catalog.clone(),
        connections.clone(),
        vec![scan::FollowUp::Location(playback::PROBE)],
        None,
    );
    let prober = Prober::new(catalog.clone(), connections.clone(), transcoders);
    // As the server has it, with no storage found yet: the location's own.
    let storage: jobs::StorageClaims = Arc::new(|location| vec![jobs::Claim::new(format!("disk.{location}"), 1)]);
    scanner.set_storage(storage.clone());
    prober.set_storage(storage);
    let jobs = jobs::Jobs::builder(context.clone(), db.clone())
        .handler(scanner)
        .handler(prober)
        .schedule(Prober::schedule())
        .build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });

    let cpu = cpu_seconds();
    let start = context.clock().now();
    scan::queue(&jobs, &[location], jobs::Class::New).await.unwrap();
    let (mut ready_first, mut ready_all, mut probed_first, mut probed_all) = (None, None, None, None);
    let last_first = format!("Show {:03}", FIRST.min(shows));
    while context.clock().now().duration_since(start).unwrap_or_default() < give_up && probed_all.is_none() {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (ready, probed, ready_head, probed_head): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM copy_parts),
                    (SELECT COUNT(*) FROM files WHERE probe_version IS NOT NULL),
                    (SELECT COUNT(*) FROM copy_parts p JOIN files f ON f.id = p.file_id WHERE f.path < ?1),
                    (SELECT COUNT(*) FROM files WHERE probe_version IS NOT NULL AND path < ?1)",
        )
        .bind(&last_first)
        .fetch_one(db.read())
        .await
        .unwrap();
        let now = context.clock().now();
        let at = |done: i64, of: usize| (usize::try_from(done).unwrap() >= of).then_some(now);
        ready_first = ready_first.or(at(ready_head, first));
        ready_all = ready_all.or(at(ready, total));
        probed_first = probed_first.or(at(probed_head, first));
        probed_all = probed_all.or(at(probed, total));
    }
    println!(
        "files {total} | seek {:?} x{} heads | probe {} seeks + {:?} | first {FIRST} titles ready {} s, probed {} s | all ready {} s, probed {} s | cpu {:.1} s",
        disk.seek,
        env("BENCH_HEADS", 1),
        env("BENCH_PROBE_SEEKS", 3),
        Duration::from_millis(env("BENCH_PROBE_MS", 100)),
        secs(start, ready_first),
        secs(start, probed_first),
        secs(start, ready_all),
        secs(start, probed_all),
        cpu_seconds() - cpu,
    );
}
