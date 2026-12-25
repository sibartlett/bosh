//! Probing a scanned movie library in a folder on this computer, with a
//! fake transcoder, against a real catalog.

#![allow(clippy::unwrap_used)]

use crate::common;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use common::Fake;
use context::{Context, ManualClock, SeededRandom};
use jobs::{Handler, Retried};
use playback::{ProbeError, ProbeRun, Prober, Transcoder, TranscoderError, Transcoders};
use reqwest::Url;
use uuid::Uuid;

const TOKEN: &str = "a-token-long-enough-to-take";

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    media: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    connections: integrations::Connections,
    scanner: Arc<scan::Scanner>,
    location: Uuid,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    Setup { _dir: dir, clock, media, db, catalog, connections, scanner, location: added.locations[0].id }
}

impl Setup {
    /// Writes a movie file, made long ago, and scans it in.
    async fn movie(&self, path: &str) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        let bytes: Vec<u8> = path.bytes().cycle().take(200_000).collect();
        std::fs::write(&full, bytes).unwrap();
        let file = std::fs::File::options().write(true).open(&full).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
        self.scanner.scan(self.location, || false).await.unwrap();
    }

    fn prober(&self, transcoders: Transcoders) -> Arc<Prober> {
        Prober::new(self.catalog.clone(), self.connections.clone(), transcoders)
    }
}

async fn transcoder(fake: Fake) -> (Transcoders, Fake) {
    let addr = fake.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    (Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap()), fake)
}

#[tokio::test]
async fn scanned_files_are_probed_once_with_their_paths() {
    let s = setup().await;
    s.movie("Heat (1995)/Heat (1995).mkv").await;
    s.movie("Alien (1979).mkv").await;
    let (transcoders, fake) = transcoder(Fake::new(TOKEN)).await;
    let prober = s.prober(transcoders);

    let run = prober.probe(None, || false).await.unwrap();
    assert_eq!((run.probed, run.failed, run.skipped), (2, 0, 0));
    assert_eq!(run.probed_files.len(), 2, "each file probed is named");
    let mut asked = fake.asked();
    asked.sort();
    let root = std::fs::canonicalize(s.media.path()).unwrap();
    assert_eq!(
        asked,
        vec![
            root.join("Alien (1979).mkv").to_str().unwrap().to_owned(),
            root.join("Heat (1995)").join("Heat (1995).mkv").to_str().unwrap().to_owned(),
        ],
        "the transcoder reads them by their paths"
    );

    let rows: Vec<(String, i64, i64, String)> =
        sqlx::query_as("SELECT path, probe_version, duration, video_codec FROM files ORDER BY path")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(rows[0], ("Alien (1979).mkv".into(), 1, 3_600_000, "hevc".into()));
    let durations: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT duration FROM copies").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(durations, vec![Some(3_600_000), Some(3_600_000)]);
    let probe: String = sqlx::query_scalar("SELECT probe FROM files LIMIT 1").fetch_one(s.db.read()).await.unwrap();
    assert!(probe.contains("\"container\":\"mkv\""), "kept whole: {probe}");

    assert_eq!(prober.probe(None, || false).await.unwrap(), ProbeRun::default(), "nothing is left");
    assert_eq!(fake.asked().len(), 2);
}

#[tokio::test]
async fn a_newer_prober_probes_again() {
    let s = setup().await;
    s.movie("Alien (1979).mkv").await;
    let (old, _) = transcoder(Fake::new(TOKEN)).await;
    assert_eq!(s.prober(old).probe(None, || false).await.unwrap().probed, 1);
    let (new, fake) = transcoder(Fake { probe_version: 2, ..Fake::new(TOKEN) }).await;
    assert_eq!(s.prober(new).probe(None, || false).await.unwrap().probed, 1);
    assert_eq!(fake.asked().len(), 1);
}

#[tokio::test]
async fn a_file_ffprobe_rejects_is_recorded_and_left_and_one_that_times_out_waits() {
    let s = setup().await;
    s.movie("broken (1999).mkv").await;
    s.movie("asleep (2001).mkv").await;
    s.movie("Alien (1979).mkv").await;
    let (transcoders, fake) = transcoder(Fake::new(TOKEN)).await;
    let prober = s.prober(transcoders);

    let run = prober.probe(Some(s.location), || false).await.unwrap();
    assert_eq!((run.probed, run.failed, run.skipped, run.stopped), (1, 1, 1, false));
    let (broken, error, code): (Uuid, Option<String>, Option<String>) =
        sqlx::query_as("SELECT id, probe_error, probe_error_code FROM files WHERE path LIKE 'broken%'")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(error.as_deref(), Some("ffmpeg_failed!"), "FFprobe's own words");
    assert_eq!(code.as_deref(), Some("ffprobe"));
    assert_eq!(run.failed_files, [(broken, "ffprobe")], "the file that failed is named, with why");

    // Neither is asked about again at once; the one asleep is, after a
    // wait, and then waits twice as long.
    assert_eq!(prober.probe(Some(s.location), || false).await.unwrap(), ProbeRun::default());
    s.clock.advance(catalog::PROBE_AGAIN_FIRST);
    let run = prober.probe(Some(s.location), || false).await.unwrap();
    assert_eq!((run.probed, run.failed, run.skipped), (0, 0, 1));
    s.clock.advance(catalog::PROBE_AGAIN_FIRST);
    assert_eq!(prober.probe(Some(s.location), || false).await.unwrap(), ProbeRun::default());
    assert_eq!(fake.asked().iter().filter(|p| p.contains("broken")).count(), 1);
    assert_eq!(fake.asked().iter().filter(|p| p.contains("asleep")).count(), 2);

    // A scan someone asks for tries the rejected one again.
    s.catalog.retry_failed_probes(&[s.location]).await.unwrap();
    let run = prober.probe(Some(s.location), || false).await.unwrap();
    assert_eq!(run.failed, 1);
    assert_eq!(fake.asked().iter().filter(|p| p.contains("broken")).count(), 2);

    // Tasks' Try again on the one file: its location's next pass reads it.
    assert_eq!(s.catalog.still_unprobed(&[broken, s.location]).await.unwrap(), [broken].into());
    assert_eq!(s.catalog.forget_probe_failure(broken).await.unwrap(), Some(s.location));
    assert!(s.catalog.still_unprobed(&[broken]).await.unwrap().is_empty());
    assert_eq!(s.catalog.forget_probe_failure(broken).await.unwrap(), None, "it no longer waits on its failure");
    assert_eq!(prober.probe(Some(s.location), || false).await.unwrap().failed, 1);
    assert_eq!(fake.asked().iter().filter(|p| p.contains("broken")).count(), 3);
}

/// Tasks' Try again on a file that couldn't be read says why it can't be
/// tried, and leaves its failure as it was.
#[tokio::test]
async fn try_again_on_a_file_says_why_it_cant_be_tried() {
    let s = setup().await;
    s.movie("broken (1999).mkv").await;
    let (transcoders, _) = transcoder(Fake::new(TOKEN)).await;
    let prober = s.prober(transcoders);
    let run = prober.probe(Some(s.location), || false).await.unwrap();
    let (broken, _) = run.failed_files[0];
    let jobs = jobs::Jobs::builder(Context::new(s.clock.clone(), Arc::new(SeededRandom::new(1))), s.db.clone())
        .handler(prober.clone())
        .build();
    let still = async || !s.catalog.still_unprobed(&[broken]).await.unwrap().is_empty();

    let reachable = async |yes: bool| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE locations SET reachable = ?1").bind(yes).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    reachable(false).await;
    assert_eq!(prober.retry_item(&jobs, broken).await.unwrap(), Retried::Offline);
    assert!(still().await);
    reachable(true).await;
    // With no transcoder too: it's read once there is one, as Files with problems says.
    assert_eq!(s.prober(Transcoders::new()).retry_item(&jobs, broken).await.unwrap(), Retried::Queued);
    assert!(!still().await);
    assert_eq!(prober.retry_item(&jobs, broken).await.unwrap(), Retried::Settled);
}

/// A file that can't be read now (its share dropped) is tried again later,
/// is never taken for a damaged one, and keeps what an older prober found.
#[tokio::test]
async fn a_file_that_cannot_be_read_now_waits_and_keeps_its_probe() {
    let s = setup().await;
    s.movie("Alien (1979).mkv").await;
    let (old, _) = transcoder(Fake::new(TOKEN)).await;
    assert_eq!(s.prober(old).probe(None, || false).await.unwrap().probed, 1);
    s.movie("Heat (1995).mkv").await;

    let (new, fake) = transcoder(Fake { probe_version: 2, ..Fake::new(TOKEN) }).await;
    *fake.unread.lock().unwrap() = vec!["Alien".into(), "Heat".into()];
    let prober = s.prober(new);
    let run = prober.probe(None, || false).await.unwrap();
    assert_eq!((run.probed, run.failed, run.skipped), (0, 0, 2));
    type Row = (Option<i64>, Option<String>, Option<i64>, i64);
    let rows = || async {
        sqlx::query_as::<_, Row>("SELECT probe_version, probe_error, duration, probe_tries FROM files ORDER BY path")
            .fetch_all(s.db.read())
            .await
            .unwrap()
    };
    assert_eq!(rows().await, [(Some(1), None, Some(3_600_000), 1), (None, None, None, 1)]);

    // The share is back.
    fake.unread.lock().unwrap().clear();
    s.clock.advance(catalog::PROBE_AGAIN_FIRST);
    assert_eq!(prober.probe(None, || false).await.unwrap().probed, 2);
    assert_eq!(rows().await, [(Some(2), None, Some(3_600_000), 0), (Some(2), None, Some(3_600_000), 0)]);
}

#[tokio::test]
async fn a_file_with_other_content_loses_what_was_probed_of_it() {
    let s = setup().await;
    s.movie("Alien (1979).mkv").await;
    s.movie("broken (1999).mkv").await;
    let (transcoders, _) = transcoder(Fake::new(TOKEN)).await;
    let run = s.prober(transcoders).probe(None, || false).await.unwrap();
    assert_eq!((run.probed, run.failed), (1, 1));
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM file_tracks").fetch_one(s.db.read()).await.unwrap();
    assert!(tracks > 0);

    // Both replaced: another size, another time, another fingerprint.
    for path in ["Alien (1979).mkv", "broken (1999).mkv"] {
        let full = s.media.path().join(path);
        std::fs::write(&full, vec![9; 300_000]).unwrap();
        let file = std::fs::File::options().write(true).open(&full).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_710_000_000)).unwrap();
    }
    s.scanner.scan(s.location, || false).await.unwrap();

    type Row = (Option<i64>, Option<String>, Option<String>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT probe_version, probe_error, video_codec, duration, probe_retry_at FROM files ORDER BY path",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(rows, vec![(None, None, None, None, None); 2]);
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM file_tracks").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(tracks, 0);
    let durations: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT duration FROM copies").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(durations, vec![None, None]);
}

#[tokio::test]
async fn a_copy_moved_after_its_probe_gets_its_duration_back() {
    let s = setup().await;
    s.movie("Heat (1995).mkv").await;
    let (transcoders, _) = transcoder(Fake::new(TOKEN)).await;
    let prober = s.prober(transcoders);
    prober.probe(None, || false).await.unwrap();
    assert_eq!(prober.recount_durations().await.unwrap(), 0, "probing kept it right");
    // A copy whose duration was left behind, as a file moved to a copy of
    // its own leaves it.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE catalog_seq SET value = value + 1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE copies SET duration = NULL, seq = (SELECT value FROM catalog_seq)")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(prober.recount_durations().await.unwrap(), 1);
    let durations: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT duration FROM copies").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(durations, vec![Some(3_600_000)]);
    assert_eq!(prober.recount_durations().await.unwrap(), 0, "nothing changed since");
}

#[tokio::test]
async fn a_pass_stops_when_asked() {
    let s = setup().await;
    s.movie("Alien (1979).mkv").await;
    let (transcoders, fake) = transcoder(Fake::new(TOKEN)).await;
    let run = s.prober(transcoders).probe(None, || true).await.unwrap();
    assert!(run.stopped);
    assert!(fake.asked().is_empty());
}

#[tokio::test]
async fn without_a_transcoder_that_probes_nothing_is_done() {
    let s = setup().await;
    s.movie("Alien (1979).mkv").await;
    let err = s.prober(Transcoders::new()).probe(None, || false).await.unwrap_err();
    assert!(matches!(err, ProbeError::NoTranscoder), "{err}");
    let (transcoders, fake) = transcoder(Fake { ffprobe: false, ..Fake::new(TOKEN) }).await;
    let err = s.prober(transcoders).probe(None, || false).await.unwrap_err();
    assert!(matches!(err, ProbeError::NoFfprobe), "{err}");
    assert!(fake.asked().is_empty());
}

#[tokio::test]
async fn the_transcoder_takes_its_own_token_alone() {
    let addr = Fake::new(TOKEN).serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let err = Transcoder::connect(url, "another-token-entirely").await.unwrap_err();
    assert!(matches!(err, TranscoderError::Refused { status: 401, .. }), "{err}");
}

/// A transcoder of another release is refused, even one speaking the same
/// protocol, and the message names both versions.
#[tokio::test]
async fn a_transcoder_of_another_release_is_refused() {
    async fn serve(info: serde_json::Value) -> Url {
        let router = axum::Router::new().route("/v1/info", axum::routing::get(move || async move { axum::Json(info) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Url::parse(&format!("http://{addr}/")).unwrap()
    }
    let ours = env!("CARGO_PKG_VERSION");
    let other = serve(serde_json::json!({"version": "9.8.7", "api_version": transcoder_api::API_VERSION})).await;
    let err = Transcoder::connect(other, TOKEN).await.unwrap_err();
    assert!(matches!(&err, TranscoderError::Release { theirs } if theirs == "9.8.7"), "{err}");
    let message = err.to_string();
    assert!(message.contains("9.8.7") && message.contains(ours), "{message}");
    let older = serve(serde_json::json!({"version": "0.0.1-old", "api_version": 0})).await;
    let err = Transcoder::connect(older, TOKEN).await.unwrap_err();
    assert!(matches!(&err, TranscoderError::Version { theirs: 0, release } if release == "0.0.1-old"), "{err}");
    let message = err.to_string();
    assert!(message.contains("0.0.1-old") && message.contains(ours), "{message}");
}

/// Runs `jobs` until no probe is queued (what they queue for others stays).
async fn run_queue(jobs: &jobs::Jobs) {
    let handle = tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let emptied = tokio::time::timeout(Duration::from_secs(15), async {
        while jobs.list(100).await.unwrap().iter().any(|j| j.kind == playback::PROBE) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(emptied.is_ok(), "still queued: {:?}", jobs.list(100).await.unwrap());
    // Not stopped, which would be for good: run again later.
    handle.abort();
    let _ = handle.await;
}

#[tokio::test]
async fn jobs_hold_their_storage_and_an_opened_title_is_probed_on_its_own() {
    use jobs::{Claim, Handler};
    let s = setup().await;
    s.movie("Heat (1995)/Heat (1995).mkv").await;
    s.movie("Alien (1979).mkv").await;
    let (transcoders, fake) = transcoder(Fake::new(TOKEN)).await;
    let prober = s.prober(transcoders);
    let (location, alien): (Uuid, Uuid) =
        sqlx::query_as("SELECT location_id, id FROM files WHERE path = 'Alien (1979).mkv'")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    let work: Uuid =
        sqlx::query_scalar("SELECT c.work_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id WHERE p.file_id = ?1")
            .bind(alien)
            .fetch_one(s.db.read())
            .await
            .unwrap();

    // A location's job holds the storage, as its scan and previews do (its
    // turn where that isn't known); an opened file's goes beside them.
    let subject = playback::probe::file_subject(location, alien);
    assert_eq!(prober.claims(&location.to_string()), [Claim::new(playback::PROBE, 1)], "no storage known");
    // Its own disk for the location; storage found for any other.
    prober.set_storage(Arc::new(move |l| {
        vec![Claim::new(if l == location { format!("disk.{l}") } else { "disk.found".to_owned() }, 1)]
    }));
    assert_eq!(
        prober.claims(&location.to_string()),
        [Claim::new(format!("disk.{location}"), 1), Claim::new("playback.probe.unknown", 1)],
        "only its own: it may share a disk with any other, so it takes turns"
    );
    assert_eq!(prober.claims(&Uuid::nil().to_string()), [Claim::new("disk.found", 1)]);
    assert_eq!(prober.claims(playback::EVERY_LOCATION), [Claim::new(playback::PROBE, 1)]);
    assert!(prober.claims(&subject).iter().all(|c| c.resource != playback::PROBE && !c.resource.starts_with("disk.")));

    // Opened: its file alone is probed, as someone waits.
    let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(8)));
    let jobs = jobs::Jobs::builder(context, s.db.clone()).handler(prober.clone()).build();
    playback::probe::opened(&jobs, &s.catalog, work).await.unwrap();
    let queued = jobs.list(10).await.unwrap();
    assert_eq!(
        queued.iter().map(|j| (j.subject.as_str(), j.class)).collect::<Vec<_>>(),
        [(subject.as_str(), jobs::Class::Waiting)]
    );
    run_queue(&jobs).await;
    let root = std::fs::canonicalize(s.media.path()).unwrap();
    assert_eq!(fake.asked(), [root.join("Alien (1979).mkv").to_str().unwrap().to_owned()]);
    playback::probe::opened(&jobs, &s.catalog, work).await.unwrap();
    assert!(!jobs.list(10).await.unwrap().iter().any(|j| j.kind == playback::PROBE), "probed: nothing to queue");

    // Every location's job queues each with files to probe, which probes them.
    jobs.queue(playback::PROBE, playback::EVERY_LOCATION, jobs::Class::Upkeep, false).await.unwrap();
    run_queue(&jobs).await;
    assert_eq!(fake.asked().len(), 2, "Heat too, by its location's job");
}
