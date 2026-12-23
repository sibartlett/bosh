//! Keeping files' probes, and what follows from them.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use catalog::{
    Catalog, FileFacts, Guess, MediaSummary, NewLibrary, NewLocation, NewPart, ProbeFailure, Probed, ToProbe, Track,
    TrackKind,
};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
    location: Uuid,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context, db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(9), root: "/media".into() }],
        })
        .await
        .unwrap();
    Setup { _dir: dir, clock, db, catalog, location: added.locations[0].id }
}

fn facts(path: &str) -> FileFacts {
    FileFacts { path: path.into(), size: 1000, modified: Some(1), version: Some("v1".into()), fingerprint: None }
}

fn guess(title: &str) -> Guess {
    Guess { kind: "movie", title: title.into(), year: Some(1995), ids: Vec::new(), edition: None, episode: None }
}

fn probed(duration: Option<i64>, version: u32) -> Probed {
    Probed {
        probe: r#"{"container":"mkv"}"#.into(),
        version,
        media: MediaSummary {
            duration,
            container: Some("mkv".into()),
            video_codec: Some("hevc".into()),
            width: Some(3840),
            height: Some(2160),
            dynamic_range: Some("dolby_vision".into()),
            dovi_profile: Some(8),
            bitrate: Some(40_000_000),
            tracks: vec![
                Track {
                    stream: 1,
                    kind: TrackKind::Audio,
                    codec: Some("eac3".into()),
                    language: Some("eng".into()),
                    channels: Some(6),
                    forced: false,
                    hearing_impaired: false,
                },
                Track {
                    stream: 2,
                    kind: TrackKind::Subtitle,
                    codec: Some("subrip".into()),
                    language: Some("fre".into()),
                    channels: None,
                    forced: true,
                    hearing_impaired: false,
                },
            ],
        },
    }
}

impl Setup {
    async fn to_probe(&self, version: u32) -> Vec<ToProbe> {
        self.catalog.files_to_probe(self.location, version, None, 100).await.unwrap()
    }

    async fn copy_duration(&self, title: &str) -> Option<i64> {
        sqlx::query_scalar("SELECT c.duration FROM copies c JOIN works w ON w.id = c.work_id WHERE w.title = ?1")
            .bind(title)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_probe_fills_in_the_file_its_tracks_and_its_copy() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    assert_eq!(s.catalog.locations_to_probe(1).await.unwrap(), vec![s.location]);
    let files = s.to_probe(1).await;
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].path.as_str(), files[0].root.as_str()), ("Heat (1995).mkv", "/media"));

    assert!(s.catalog.probed(&files[0], &probed(Some(10_200_000), 1)).await.unwrap());
    let row: (String, i64, i64, String, String, i64, String, i64) = sqlx::query_as(
        "SELECT probe, probe_version, duration, container, video_codec, height, dynamic_range, dovi_profile FROM files",
    )
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(
        row,
        (r#"{"container":"mkv"}"#.into(), 1, 10_200_000, "mkv".into(), "hevc".into(), 2160, "dolby_vision".into(), 8)
    );
    let tracks: Vec<(i64, String, Option<String>, bool)> =
        sqlx::query_as("SELECT stream, kind, language, forced FROM file_tracks ORDER BY stream")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(
        tracks,
        vec![(1, "audio".into(), Some("eng".into()), false), (2, "subtitle".into(), Some("fre".into()), true)]
    );
    assert_eq!(s.copy_duration("Heat").await, Some(10_200_000));

    assert!(s.to_probe(1).await.is_empty(), "it's probed");
    assert!(s.catalog.locations_to_probe(1).await.unwrap().is_empty());
    assert_eq!(s.to_probe(2).await.len(), 1, "a newer prober probes it again");
    assert!(!s.catalog.probed(&files[0], &probed(Some(1), 1)).await.unwrap(), "an equal prober's isn't written again");
}

#[tokio::test]
async fn a_file_that_changed_since_it_was_read_keeps_no_probe() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    let changed = FileFacts { size: 2000, version: Some("v2".into()), ..facts("Heat (1995).mkv") };
    s.catalog.file_changed(files[0].id, &changed, false).await.unwrap();

    assert!(!s.catalog.probed(&files[0], &probed(Some(5), 1)).await.unwrap());
    assert!(!s.catalog.probe_failed(&files[0], 1, ProbeFailure::Rejected, "no").await.unwrap());
    let probe: Option<String> = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(probe, None);
    let again = s.to_probe(1).await;
    assert_eq!((again.len(), again[0].size), (1, 2000), "it's probed as it is now");
}

#[tokio::test]
async fn a_stacks_duration_is_its_parts_once_each_is_known() {
    let s = setup().await;
    let parts = vec![
        NewPart { file: facts("Heat (1995)/Heat cd1.mkv"), position: 1 },
        NewPart { file: facts("Heat (1995)/Heat cd2.mkv"), position: 2 },
    ];
    s.catalog.add_copy(s.location, parts, &guess("Heat")).await.unwrap();
    let files = s.to_probe(1).await;
    assert_eq!(files.len(), 2);
    s.catalog.probed(&files[0], &probed(Some(3_000_000), 1)).await.unwrap();
    assert_eq!(s.copy_duration("Heat").await, None, "one part's isn't known yet");
    s.catalog.probed(&files[1], &probed(Some(4_000_000), 1)).await.unwrap();
    assert_eq!(s.copy_duration("Heat").await, Some(7_000_000));
}

#[tokio::test]
async fn a_failed_probe_waits_for_a_change_or_a_newer_prober() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    let long = "é".repeat(1000);
    assert!(s.catalog.probe_failed(&files[0], 1, ProbeFailure::Rejected, &long).await.unwrap());
    let (error, code): (String, String) =
        sqlx::query_as("SELECT probe_error, probe_error_code FROM files").fetch_one(s.db.read()).await.unwrap();
    assert!(error.len() <= catalog::PROBE_ERROR_AT_MOST && error.starts_with('é'));
    assert_eq!(code, "ffprobe");
    assert!(s.to_probe(1).await.is_empty());
    assert_eq!(s.to_probe(2).await.len(), 1);

    // A change brings it back, and a probe that works clears the reason.
    let changed = FileFacts { size: 2000, ..facts("Heat (1995).mkv") };
    s.catalog.file_changed(files[0].id, &changed, false).await.unwrap();
    let again = s.to_probe(1).await;
    assert_eq!(again.len(), 1);
    assert!(s.catalog.probed(&again[0], &probed(Some(5), 1)).await.unwrap());
    let (error, code): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT probe_error, probe_error_code FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!((error, code), (None, None));
}

#[tokio::test]
async fn files_to_probe_come_in_pages_and_leave_out_missing_and_offline_ones() {
    let s = setup().await;
    for title in ["A", "B", "C"] {
        let part = NewPart { file: facts(&format!("{title} (1995).mkv")), position: 0 };
        s.catalog.add_copy(s.location, vec![part], &guess(title)).await.unwrap();
    }
    let first = s.catalog.files_to_probe(s.location, 1, None, 2).await.unwrap();
    assert_eq!(first.len(), 2);
    let rest = s.catalog.files_to_probe(s.location, 1, Some(first[1].id), 2).await.unwrap();
    assert_eq!(rest.len(), 1);
    assert!(rest[0].id > first[1].id);

    s.catalog.files_missing(&[rest[0].id]).await.unwrap();
    assert_eq!(s.to_probe(1).await.len(), 2);
    s.catalog.set_reachable(s.location, false).await.unwrap();
    assert!(s.to_probe(1).await.is_empty());
    assert!(s.catalog.locations_to_probe(1).await.unwrap().is_empty());
}

#[tokio::test]
async fn files_to_probe_by_rank_come_in_the_order_home_shows_them() {
    let s = setup().await;
    // Added out of their names' order: new files rank by their paths
    // until ranked, so the order isn't the ids'.
    let mut works = Vec::new();
    for title in ["Cat", "Ant", "Bee"] {
        let part = NewPart { file: facts(&format!("{title} (1995).mkv")), position: 0 };
        works.push(s.catalog.add_copy(s.location, vec![part], &guess(title)).await.unwrap());
    }
    let path = |page: &[(ToProbe, catalog::RankCursor)]| page.iter().map(|(f, _)| f.path.clone()).collect::<Vec<_>>();
    let first = s.catalog.files_to_probe_by_rank(s.location, 1, None, 2).await.unwrap();
    assert_eq!(path(&first), ["Ant (1995).mkv", "Bee (1995).mkv"]);
    let rest = s.catalog.files_to_probe_by_rank(s.location, 1, Some(&first[1].1), 2).await.unwrap();
    assert_eq!(path(&rest), ["Cat (1995).mkv"], "past the last page's last");
    assert_eq!(s.to_probe(1).await[0].path, "Cat (1995).mkv", "while the ids' order is when they came");

    // One probed leaves; one put off waits, unless asked for on its own.
    assert!(s.catalog.probed(&first[0].0, &probed(Some(1), 1)).await.unwrap());
    s.catalog.probe_later(&first[1].0).await.unwrap();
    assert_eq!(path(&s.catalog.files_to_probe_by_rank(s.location, 1, None, 10).await.unwrap()), ["Cat (1995).mkv"]);
    let bee = s.catalog.file_to_probe(first[1].0.id, 1).await.unwrap();
    assert_eq!(bee.as_ref(), Some(&first[1].0), "asked for, it's probed now");
    assert_eq!(s.catalog.file_to_probe(first[0].0.id, 1).await.unwrap(), None, "probed already");
    assert!(s.catalog.file_to_probe(first[0].0.id, 2).await.unwrap().is_some(), "by an older prober");

    // A work's own files yet to be probed, for its title opened.
    assert_eq!(s.catalog.work_files_to_probe(works[2]).await.unwrap(), [(s.location, first[1].0.id)]);
    assert!(s.catalog.work_files_to_probe(works[1]).await.unwrap().is_empty(), "Ant is probed");
}

#[tokio::test]
async fn probing_is_behind_while_a_first_scan_runs_or_many_files_wait() {
    let s = setup().await;
    let library: Uuid = sqlx::query_scalar("SELECT library_id FROM locations").fetch_one(s.db.read()).await.unwrap();
    assert!(s.catalog.probing_behind(library, 2).await.unwrap(), "its first scan isn't done");
    s.catalog.set_scanned(s.location, 1).await.unwrap();
    assert!(!s.catalog.probing_behind(library, 2).await.unwrap());
    for title in ["A", "B"] {
        let part = NewPart { file: facts(&format!("{title} (1995).mkv")), position: 0 };
        s.catalog.add_copy(s.location, vec![part], &guess(title)).await.unwrap();
    }
    assert!(s.catalog.probing_behind(library, 2).await.unwrap(), "two never probed");
    assert!(!s.catalog.probing_behind(library, 3).await.unwrap());
    let files = s.to_probe(1).await;
    assert!(s.catalog.probed(&files[0], &probed(Some(1), 1)).await.unwrap());
    assert!(!s.catalog.probing_behind(library, 2).await.unwrap());
}

#[tokio::test]
async fn a_probe_too_long_is_refused() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    let big = Probed { probe: "x".repeat(catalog::PROBE_AT_MOST + 1), ..probed(None, 1) };
    assert!(s.catalog.probed(&files[0], &big).await.is_err());
}

#[tokio::test]
async fn a_failed_probe_takes_what_an_earlier_one_said_with_it() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    s.catalog.probed(&files[0], &probed(Some(10_200_000), 1)).await.unwrap();
    // A newer prober can't read it.
    let again = s.to_probe(2).await;
    assert!(s.catalog.probe_failed(&again[0], 2, ProbeFailure::Rejected, "no").await.unwrap());
    let row: (Option<String>, Option<i64>, Option<String>, i64) =
        sqlx::query_as("SELECT probe, duration, video_codec, probe_version FROM files")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(row, (None, None, None, 2));
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM file_tracks").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(tracks, 0);
    assert_eq!(s.copy_duration("Heat").await, None);
}

#[tokio::test]
async fn failed_probes_are_tried_again_when_asked() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    s.catalog.probe_failed(&files[0], 1, ProbeFailure::Rejected, "no").await.unwrap();
    assert!(s.to_probe(1).await.is_empty());
    s.catalog.retry_failed_probes(&[s.location]).await.unwrap();
    assert_eq!(s.to_probe(1).await.len(), 1);
}

#[tokio::test]
async fn the_libraries_of_files_probed_since_are_found_once() {
    let s = setup().await;
    let start = s.catalog.changes_seen().await.unwrap();
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let (none, seen) = s.catalog.libraries_probed_since(start).await.unwrap();
    assert!(none.is_empty(), "found, not probed yet");
    let library: Uuid = sqlx::query_scalar("SELECT library_id FROM locations WHERE id = ?1")
        .bind(s.location)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    s.catalog.probed(&files[0], &probed(Some(10_200_000), 1)).await.unwrap();
    let (told, seen) = s.catalog.libraries_probed_since(seen).await.unwrap();
    assert_eq!(told, [library]);
    let (none, seen) = s.catalog.libraries_probed_since(seen).await.unwrap();
    assert!(none.is_empty(), "told already");
    // One that can't be read says so on its title's page.
    s.catalog.probe_failed(&files[0], 2, ProbeFailure::Rejected, "no").await.unwrap();
    assert_eq!(s.catalog.libraries_probed_since(seen).await.unwrap().0, [library]);
}

#[tokio::test]
async fn copies_durations_are_recounted_from_their_parts() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    s.catalog.probed(&files[0], &probed(Some(10_200_000), 1)).await.unwrap();
    assert_eq!(s.catalog.recount_copy_durations(None).await.unwrap(), 0);
    let before = s.catalog.changes_seen().await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = 5").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.catalog.recount_copy_durations(None).await.unwrap(), 1);
    assert_eq!(s.copy_duration("Heat").await, Some(10_200_000));
    assert!(s.catalog.changes_seen().await.unwrap() > before, "a change moves the counter on");
}

#[tokio::test]
async fn a_file_that_cant_be_probed_now_waits_longer_each_time_until_it_changes() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    assert_eq!(s.catalog.probe_later(&files[0]).await.unwrap(), 1);
    assert!(s.to_probe(1).await.is_empty(), "it waits");
    s.clock.advance(catalog::PROBE_AGAIN_FIRST);
    assert_eq!(s.to_probe(1).await.len(), 1);
    assert_eq!(s.catalog.probe_later(&files[0]).await.unwrap(), 2);
    s.clock.advance(catalog::PROBE_AGAIN_FIRST);
    assert!(s.to_probe(1).await.is_empty(), "twice as long the second time");

    // A change tries it at once; a scan asked for, too.
    let changed = FileFacts { size: 2000, ..facts("Heat (1995).mkv") };
    s.catalog.file_changed(files[0].id, &changed, false).await.unwrap();
    let again = s.to_probe(1).await;
    assert_eq!(again.len(), 1);
    assert_eq!(s.catalog.probe_later(&files[0]).await.unwrap(), 0, "not as it was read");
    assert_eq!(s.catalog.probe_later(&again[0]).await.unwrap(), 1, "counted afresh once it changed");
    assert!(s.to_probe(1).await.is_empty());
    s.catalog.retry_failed_probes(&[s.location]).await.unwrap();
    assert_eq!(s.to_probe(1).await.len(), 1);
    // A probe that works starts the count again.
    s.catalog.probed(&again[0], &probed(Some(5), 1)).await.unwrap();
    let tries: i64 = sqlx::query_scalar("SELECT probe_tries FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(tries, 0);
}

#[tokio::test]
async fn a_wait_longer_than_a_day_from_now_is_over() {
    let s = setup().await;
    s.catalog
        .add_copy(s.location, vec![NewPart { file: facts("Heat (1995).mkv"), position: 0 }], &guess("Heat"))
        .await
        .unwrap();
    let files = s.to_probe(1).await;
    s.catalog.probe_later(&files[0]).await.unwrap();
    assert!(s.to_probe(1).await.is_empty(), "it waits");
    // The clock goes back two days (a Pi without its clock's battery).
    let now = context::Clock::now(s.clock.as_ref());
    s.clock.set(now - std::time::Duration::from_secs(2 * 24 * 60 * 60));
    assert_eq!(s.to_probe(1).await.len(), 1, "not held past the longest wait");
}
