//! Probing a scanned movie library in a folder on this computer, with a
//! fake transcoder, against a real catalog.

#![allow(clippy::unwrap_used)]

use crate::common;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use common::Fake;
use context::{Context, ManualClock, SeededRandom};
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
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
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
    assert_eq!(s.catalog.forget_probe_failure(broken).await.unwrap(), Some(s.location));
    assert_eq!(s.catalog.forget_probe_failure(broken).await.unwrap(), None, "it no longer waits on its failure");
    assert_eq!(prober.probe(Some(s.location), || false).await.unwrap().failed, 1);
    assert_eq!(fake.asked().iter().filter(|p| p.contains("broken")).count(), 3);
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
