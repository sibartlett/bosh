//! Seek previews made in the background (scanning.md#background-work): the
//! job against a fake transcoder, the sets kept by fingerprint, failures
//! and Try again, the play answer and the sheets' stream, and tidying.

#![allow(clippy::unwrap_used)]

use crate::common;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{BackgroundChange, Catalog, NewLibrary, NewLocation};
use common::Fake;
use context::{Context, ManualClock, SeededRandom};
use disks::{Disk, Disks, Source};
use jobs::{Claim, Handler, Jobs, Retried};
use playback::previews::CopyPreviews;
use playback::profile::{DeviceProfile, Hls, Segments, VideoDecoder};
use playback::{PlayRequest, Playback, Previews, Prober, StreamAnswer, SubtitlesAsked, Transcoder, Transcoders, Who};
use reqwest::Url;
use uuid::Uuid;

const TOKEN: &str = "a-token-long-enough-to-take";

struct Setup {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
    playback: Playback,
    previews: Arc<Previews>,
    jobs: Jobs,
    fake: Fake,
    library: Uuid,
    location: Uuid,
    /// The files, as named.
    files: Vec<(String, Uuid)>,
}

/// A library of films, one in each folder named after its file, scanned
/// and probed; previews made by the fake, the queue running.
async fn setup(names: &[&str]) -> Setup {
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
    for (n, name) in names.iter().enumerate() {
        let path = media.path().join(format!("Film {n} (199{n})")).join(format!("{name}.mkv"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Each its own, so each has its own fingerprint.
        let bytes: Vec<u8> = (0..200_000u32).map(|i| ((i + n as u32) % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(added.locations[0].id, || false).await.unwrap();

    let fake = Fake::new(TOKEN);
    let addr = fake.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let transcoders = Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap());
    let prober = Prober::new(catalog.clone(), connections.clone(), transcoders.clone());
    assert_eq!(prober.probe(None, || false).await.unwrap().probed, names.len());
    prober.recount_durations().await.unwrap();

    // The library's folder is on an array, as a NAS's are; a film's own
    // folder, were it looked at rather than the library's, elsewhere.
    let array = Disk { key: Arc::from("disk:md2"), width: 1 };
    let film = Disk { key: Arc::from("a film's folder"), width: 1 };
    let fixed = vec![("Film 0".to_owned(), film), (media.path().to_str().unwrap().to_owned(), array)];
    let disks = Disks::new(Source::Fixed(fixed), false);
    let previews = Previews::with_disks(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        transcoders.clone(),
        dir.path().join("generated"),
        disks,
    );
    let playback = Playback::new(context.clone(), db.clone(), catalog.clone(), connections.clone(), transcoders);
    playback.set_previews(previews.clone());
    let jobs = Jobs::builder(context, db.clone())
        .handler(previews.clone())
        .capacity(playback::previews::TRANSCODER_SLOT, playback::previews::TRANSCODER_SLOTS)
        .build();
    previews.set_jobs(jobs.clone());
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let mut files = Vec::new();
    for name in names {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM files WHERE path LIKE '%' || ? || '.mkv'")
            .bind(name)
            .fetch_one(db.read())
            .await
            .unwrap();
        files.push(((*name).to_owned(), id));
    }
    Setup {
        _dir: dir,
        _media: media,
        clock,
        db,
        catalog,
        playback,
        previews,
        jobs,
        fake,
        library: added.library.id,
        location: added.locations[0].id,
        files,
    }
}

impl Setup {
    fn file(&self, name: &str) -> Uuid {
        self.files.iter().find(|(n, _)| n == name).unwrap().1
    }

    async fn work_of(&self, file: Uuid) -> Uuid {
        sqlx::query_scalar("SELECT c.work_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE p.file_id = ?")
            .bind(file)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// Waits until `done` holds, for at most 5 seconds.
    async fn until<F: std::future::Future<Output = bool>>(&self, mut done: impl FnMut() -> F) {
        for _ in 0..500 {
            if done().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it didn't happen in time");
    }

    async fn made(&self, file: Uuid) -> bool {
        self.catalog.previews_of_file(file).await.unwrap().is_some()
    }

    /// Whether a location's backlog job kept where it stopped.
    async fn stopped_at(&self, location: Uuid) -> bool {
        let checkpoint: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT checkpoint FROM jobs WHERE kind = 'playback.previews' AND subject = ?1")
                .bind(location.to_string())
                .fetch_optional(self.db.read())
                .await
                .unwrap()
                .flatten();
        checkpoint.is_some_and(|c| !c.is_empty())
    }

    /// Waits until `file`'s own job has left the queue: till then, one that
    /// failed is still ending, its file still being made, and a try asked
    /// meanwhile is in line for the hourly look.
    async fn job_ended(&self, file: Uuid) {
        self.left_queue(playback::previews::file_subject(self.location, file)).await;
    }

    async fn left_queue(&self, subject: String) {
        self.until(|| async {
            self.jobs.queued(playback::previews::PREVIEWS, std::slice::from_ref(&subject)).await.unwrap().is_empty()
        })
        .await;
    }

    /// Makes `parts` one copy in several files, in that order, as a scan
    /// does for `cd1` and `cd2`: the first's.
    async fn stack(&self, parts: &[&str]) {
        let mut tx = self.db.write().await.unwrap();
        for (position, part) in parts.iter().enumerate().skip(1) {
            sqlx::query("DELETE FROM copies WHERE id = (SELECT copy_id FROM copy_parts WHERE file_id = ?1)")
                .bind(self.file(part))
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO copy_parts (copy_id, position, file_id)
                 SELECT copy_id, ?2, ?3 FROM copy_parts WHERE file_id = ?1",
            )
            .bind(self.file(parts[0]))
            .bind(i64::try_from(position).unwrap())
            .bind(self.file(part))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// Runs the backlog, till it's done.
    async fn run_backlog(&self) {
        self.previews.queue_locations(&self.jobs, &[self.location]).await.unwrap();
        self.left_queue(self.location.to_string()).await;
    }

    async fn failed(&self) -> u64 {
        self.catalog.failed_previews(10).await.unwrap().1
    }
}

fn plays_it_all() -> DeviceProfile {
    DeviceProfile {
        containers: vec!["mkv".into()],
        video: vec![VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() }],
        audio_decode: vec!["aac".into()],
        audio_channels: 2,
        hls: Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: false, ..Hls::default() }),
        ..DeviceProfile::default()
    }
}

fn request(work: Uuid) -> PlayRequest {
    PlayRequest {
        no_copy: playback::NoCopy::default(),
        work,
        copy: None,
        profile: plays_it_all(),
        start_ms: None,
        audio: None,
        asked: None,
        replaces: None,
        keep_previous: false,
        carries: None,
        quality: None,
        choose_quality: false,
        address: None,
        subtitles: SubtitlesAsked::Unasked,
        choose_subtitles: false,
        direct_only: false,
        client: playback::Client::default(),
        limits: playback::PlayLimits::default(),
        queued: Default::default(),
    }
}

#[tokio::test]
async fn a_title_opened_gets_its_previews_at_once_kept_and_measured() {
    let s = setup(&["Heat"]).await;
    let file = s.file("Heat");
    let work = s.work_of(file).await;
    let mut made = s.previews.made();
    s.previews.opened(work).await.unwrap();
    s.until(|| s.made(file)).await;
    assert_eq!(made.recv().await.unwrap(), vec![file]);
    // 320 pixels wide, as one width is made.
    assert_eq!(s.fake.trickplays.lock().unwrap()[0].width, Some(320));
    let set = s.catalog.previews_of_file(file).await.unwrap().unwrap();
    assert_eq!((set.width, set.columns, set.rows, set.count, set.sheets), (320, 10, 10, 360, 4));
    // Its size is the bytes kept, measured.
    let kept: usize = (0..4).map(|n| common::sheet(n).len()).sum();
    assert_eq!(set.bytes, kept as i64);
    assert_eq!(s.previews.sheet(&set, 3).await.unwrap(), common::sheet(3));
    assert_eq!(s.previews.sheet(&set, 4).await, None);
    let folder = s.previews.folder(&set.key);
    assert!(folder.join("0.jpg").is_file());
    assert!(folder.starts_with(s._dir.path().join("generated")));
    // Opened again, nothing's made again.
    s.previews.opened(work).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.fake.trickplays.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_play_answer_carries_the_previews_and_streams_their_sheets() {
    let s = setup(&["Heat"]).await;
    let file = s.file("Heat");
    let work = s.work_of(file).await;
    let who = Who { profile: Uuid::from_u128(1), device: Uuid::from_u128(10) };
    // None yet: none in the answer.
    let played = s.playback.play(who, request(work)).await.unwrap();
    assert!(played.previews.is_none());
    s.previews.opened(work).await.unwrap();
    s.until(|| s.made(file)).await;
    // A session playing it is found, to be told.
    assert_eq!(s.playback.sessions_playing(&[file]).len(), 1);
    let played = s.playback.play(who, request(work)).await.unwrap();
    let set = played.previews.clone().unwrap();
    assert_eq!(set.sheets, 4);
    match s.playback.stream(&played.key, &playback::preview_sheet(2)).await.unwrap() {
        StreamAnswer::Picture { body } => assert_eq!(body.to_vec(), common::sheet(2)),
        _ => panic!("not a picture"),
    }
    assert!(s.playback.stream(&played.key, &playback::preview_sheet(4)).await.is_err());
    assert!(s.playback.stream("not-a-session-key", &playback::preview_sheet(0)).await.is_err());
}

/// A set a dropping share cuts short isn't the file's failure: it's asked
/// for again, and one the transcoder keeps short is kept as it is, its count
/// the whole file's, so that no time past its sheets is shown a thumbnail.
#[tokio::test]
async fn a_file_that_cannot_be_read_to_its_end_is_asked_for_again() {
    let s = setup(&["dropped"]).await;
    let file = s.file("dropped");
    let work = s.work_of(file).await;
    s.previews.opened(work).await.unwrap();
    s.until(|| async { !s.fake.trickplays.lock().unwrap().is_empty() }).await;
    s.job_ended(file).await;
    assert_eq!((s.failed().await, s.made(file).await), (0, false));
    s.previews.opened(work).await.unwrap();
    s.until(|| s.made(file)).await;
    let set = s.catalog.previews_of_file(file).await.unwrap().unwrap();
    assert_eq!((set.count, set.sheets, set.held()), (360, 2, 200));
    assert!(s.previews.sheet(&set, 1).await.is_some());
    assert_eq!(s.previews.sheet(&set, 2).await, None);
}

#[tokio::test]
async fn a_file_that_fails_says_why_until_tried_again() {
    let s = setup(&["damaged", "silent", "gone"]).await;
    for name in ["damaged", "silent", "gone"] {
        let work = s.work_of(s.file(name)).await;
        s.previews.opened(work).await.unwrap();
    }
    s.until(|| async { s.failed().await == 2 && s.fake.trickplays.lock().unwrap().len() == 3 }).await;
    let (failed, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!(total, 2);
    let damaged = failed.iter().find(|f| f.file == s.file("damaged")).unwrap();
    assert_eq!(damaged.code, "unreadable");
    assert_eq!(damaged.said, "Invalid data found when processing input");
    assert_eq!(damaged.library, s.library);
    let silent = failed.iter().find(|f| f.file == s.file("silent")).unwrap();
    assert_eq!(silent.code, "refused");
    // One gone for now isn't a failure: it waits for the next pass.
    assert!(!failed.iter().any(|f| f.file == s.file("gone")));
    let version = s.previews.version().unwrap();
    assert_eq!(s.catalog.locations_to_preview(version).await.unwrap().len(), 1);
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.failed, counts.to_go), (3, 0, 2, 1));

    // Tried again, it's asked for at once, and stays listed, as being
    // tried, at the time it first failed...
    let first = damaged.failed;
    s.clock.advance(Duration::from_secs(60));
    assert_eq!(s.previews.try_again(&s.jobs, s.file("damaged")).await.unwrap(), Retried::Queued);
    let row = |list: Vec<catalog::FailedPreview>| list.into_iter().find(|f| f.file == s.file("damaged")).unwrap();
    // ...until it fails again, the same way, which its row then says.
    s.until(|| async { row(s.catalog.failed_previews(10).await.unwrap().0).retry.is_some_and(|r| r.ended.is_some()) })
        .await;
    s.job_ended(s.file("damaged")).await;
    let again = row(s.catalog.failed_previews(10).await.unwrap().0);
    assert_eq!((again.failed, again.code.as_str()), (first, "unreadable"));
    let retry = again.retry.unwrap();
    assert!(!retry.made && retry.same_way, "{retry:?}");
    assert_eq!(s.failed().await, 2);
    assert_eq!(s.fake.trickplays.lock().unwrap().iter().filter(|r| r.path.contains("damaged")).count(), 2);
    // The run that tried it again isn't a row of its own in Past runs.
    let runs = s.jobs.runs(&jobs::RunFilter::default(), 50).await.unwrap();
    let damaged_runs = runs.iter().filter(|r| r.subject.ends_with(&s.file("damaged").to_string())).count();
    assert_eq!(damaged_runs, 1, "{runs:?}");
    // Its copy says it failed again, the same way.
    let copies = s.previews.copies(&[s.file("damaged")]).await.unwrap();
    assert!(matches!(&copies[&s.file("damaged")], CopyPreviews::Failed { again: Some((_, true)), .. }), "{copies:?}");
    // A file that hadn't failed isn't tried.
    assert_eq!(s.previews.try_again(&s.jobs, s.file("gone")).await.unwrap(), Retried::Settled);
}

/// One being tried is in line already, unless it can't be any more.
#[tokio::test]
async fn try_again_on_a_file_being_tried_says_if_it_cant_be_now() {
    let s = setup(&["damaged"]).await;
    let file = s.file("damaged");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.failed().await == 1 }).await;
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    let change = async |sql: &'static str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let again = async || s.previews.try_again(&s.jobs, file).await.unwrap();
    assert_eq!(again().await, Retried::Queued);
    change("UPDATE locations SET reachable = 0").await;
    assert_eq!(again().await, Retried::Offline);
    change("UPDATE libraries SET settings = json_set(settings, '$.background.previews', json('false'))").await;
    assert_eq!(again().await, Retried::Off);
    change("UPDATE files SET missing_since = 1").await;
    assert_eq!(again().await, Retried::Settled);
}

#[tokio::test]
async fn made_when_tried_again_its_failure_says_so_in_place() {
    let s = setup(&["flaky"]).await;
    let file = s.file("flaky");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.failed().await == 1 }).await;
    let first = s.catalog.failed_previews(10).await.unwrap().0[0].failed;
    s.clock.advance(Duration::from_secs(60));
    assert_eq!(s.previews.try_again(&s.jobs, file).await.unwrap(), Retried::Queued);
    s.until(|| s.made(file)).await;
    // The failure's row stays, at its time, saying they were made.
    // (Counted as a failure no more.)
    let (rows, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!((rows.len(), total), (1, 0));
    let retry = rows[0].retry.unwrap();
    assert!(retry.made && retry.ended.is_some(), "{retry:?}");
    assert_eq!(rows[0].failed, first);
    // They leave the count of failures; nothing is left to make.
    let version = s.previews.version().unwrap();
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.made, counts.failed, counts.to_go), (1, 0, 0));
    assert!(s.previews.retrying().await.unwrap().is_empty());
    // Its copy says they were made when tried again, once the making has let go of it.
    s.until(|| async { !matches!(s.previews.copies(&[file]).await.unwrap()[&file], CopyPreviews::Making(..)) }).await;
    let copies = s.previews.copies(&[file]).await.unwrap();
    assert!(matches!(copies[&file], CopyPreviews::Made { sheets: 4, tried_again: Some(_), .. }), "{copies:?}");

    // Made again later (a newer version, its sheets gone), and failing:
    // a new failure, listed once, not "failed again".
    let (fingerprint, size): (Vec<u8>, i64) = sqlx::query_as("SELECT fingerprint, size FROM files WHERE id = ?1")
        .bind(file)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let key = catalog::PreviewKey { fingerprint, size };
    s.catalog.previews_failed(&key, file, version, catalog::PreviewFailure::Unreadable, "no").await.unwrap();
    let (rows, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!((rows.len(), total), (1, 1), "{rows:?}");
    assert!(rows[0].retry.is_none(), "{rows:?}");
}

#[tokio::test]
async fn a_try_again_that_comes_to_nothing_puts_the_failure_back() {
    let s = setup(&["flaky"]).await;
    let file = s.file("flaky");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.failed().await == 1 }).await;
    let first = s.catalog.failed_previews(10).await.unwrap().0[0].clone();
    s.job_ended(file).await;
    // Tried again, it's still a failure, not the backlog's.
    assert_eq!(s.catalog.still_without_previews(&[file]).await.unwrap(), [file].into());
    // Not while the file's gone: there's nothing to make them from.
    let missing = async |since: Option<i64>| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE files SET missing_since = ?2 WHERE id = ?1")
            .bind(file)
            .bind(since)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    missing(Some(1)).await;
    assert!(s.catalog.still_without_previews(&[file]).await.unwrap().is_empty());
    assert!(!s.catalog.forget_preview_failure(file).await.unwrap());
    missing(None).await;
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    assert!(s.catalog.still_without_previews(&[file]).await.unwrap().is_empty());
    let version = s.previews.version().unwrap();
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.failed, counts.to_go), (0, 0));
    // Asked after the job that came to nothing began: not that job's to end.
    assert!(!s.catalog.abandon_preview_retry(file, version, 0).await.unwrap());
    // Skipped (offline, the transcoder away): back as it was, Try again too.
    assert!(s.catalog.abandon_preview_retry(file, version, i64::MAX).await.unwrap());
    let (rows, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!(total, 1);
    assert_eq!((rows[0].failed, rows[0].retry), (first.failed, None));
    assert_eq!(s.catalog.still_without_previews(&[file]).await.unwrap(), [file].into());
    assert!(s.previews.retrying().await.unwrap().is_empty());
    assert!(!s.catalog.abandon_preview_retry(file, version, i64::MAX).await.unwrap(), "nothing's being tried");
}

#[tokio::test]
async fn a_try_that_comes_to_nothing_after_one_failed_again_says_failed_again_still() {
    let s = setup(&["flaky"]).await;
    let file = s.file("flaky");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.failed().await == 1 }).await;
    let first = s.catalog.failed_previews(10).await.unwrap().0[0].failed;
    let version = s.previews.version().unwrap();
    let (fingerprint, size): (Vec<u8>, i64) = sqlx::query_as("SELECT fingerprint, size FROM files WHERE id = ?1")
        .bind(file)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let key = catalog::PreviewKey { fingerprint, size };
    // Tried again, and failed again the same way.
    s.clock.advance(Duration::from_secs(60));
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    s.catalog.previews_failed(&key, file, version, catalog::PreviewFailure::Unreadable, "again").await.unwrap();
    let before = s.catalog.failed_previews(10).await.unwrap().0[0].retry.unwrap();
    // Tried again, and it came to nothing: failed again, as before.
    s.clock.advance(Duration::from_secs(60));
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    // Another file's job (a copy with the same fingerprint) doesn't end it.
    assert!(!s.catalog.abandon_preview_retry(s.work_of(file).await, version, i64::MAX).await.unwrap());
    assert!(s.catalog.abandon_preview_retry(file, version, i64::MAX).await.unwrap());
    let (rows, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!((rows.len(), total), (1, 1));
    assert_eq!((rows[0].file, rows[0].failed), (file, first));
    assert_eq!(rows[0].retry, Some(before));
}

#[tokio::test]
async fn the_hourly_look_puts_back_a_try_whose_job_is_gone() {
    let s = setup(&["flaky"]).await;
    let file = s.file("flaky");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.failed().await == 1 }).await;
    s.job_ended(file).await;
    // Asked, but no job of its own: the queue gave up on it.
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    s.previews.tidy().await.unwrap();
    assert_eq!(s.previews.retrying().await.unwrap().len(), 1, "a moment's no job is the queueing's race");
    s.clock.advance(Duration::from_secs(11 * 60));
    s.previews.tidy().await.unwrap();
    assert!(s.previews.retrying().await.unwrap().is_empty());
    let (rows, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!((rows.len(), total, rows[0].retry), (1, 1, None));
}

#[tokio::test]
async fn how_far_the_video_being_made_has_got_is_said_and_only_its() {
    let s = setup(&["held", "Heat"]).await;
    let file = s.file("held");
    s.previews.opened(s.work_of(file).await).await.unwrap();
    s.until(|| async { s.previews.making().iter().any(|m| m.file == file && m.progress == Some(38)) }).await;
    let copies = s.previews.copies(&[file, s.file("Heat")]).await.unwrap();
    assert!(matches!(copies[&file], CopyPreviews::Making(m, false) if m.progress == Some(38)), "{copies:?}");
    // The other isn't asked for: it isn't in line, but waits for the
    // backlog, until its title is opened.
    assert!(matches!(copies[&s.file("Heat")], CopyPreviews::Later), "{copies:?}");
    s.fake.released.send_replace(true);
    s.until(|| s.made(file)).await;
    s.until(|| async { s.previews.making().is_empty() }).await;
    let copies = s.previews.copies(&[file]).await.unwrap();
    assert!(matches!(copies[&file], CopyPreviews::Made { sheets: 4, tried_again: None, .. }), "{copies:?}");
}

#[tokio::test]
async fn a_librarys_previews_off_and_a_folder_away_say_so() {
    let s = setup(&["Heat", "Ronin"]).await;
    s.catalog
        .set_library_background(s.library, BackgroundChange { previews: Some(false), ..Default::default() })
        .await
        .unwrap();
    let copies = s.previews.copies(&[s.file("Heat")]).await.unwrap();
    assert!(matches!(&copies[&s.file("Heat")], CopyPreviews::Off { name, .. } if name == "Movies"), "{copies:?}");
    s.catalog
        .set_library_background(s.library, BackgroundChange { previews: Some(true), ..Default::default() })
        .await
        .unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE locations SET reachable = 0").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let copies = s.previews.copies(&[s.file("Heat")]).await.unwrap();
    assert!(matches!(copies[&s.file("Heat")], CopyPreviews::Offline), "{copies:?}");
}

#[tokio::test]
async fn a_strm_copy_gets_none_whatever_its_librarys_switch() {
    let s = setup(&["Heat"]).await;
    let file = s.file("Heat");
    s.catalog
        .set_library_background(s.library, BackgroundChange { strm: Some(true), ..Default::default() })
        .await
        .unwrap();
    // A `.strm` copy: its file names an address (scanning.md#strm-files).
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET strm_address = 'http://media.example/heat.mkv' WHERE id = ?1")
        .bind(file)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let copies = s.previews.copies(&[file]).await.unwrap();
    assert_eq!(copies[&file], CopyPreviews::None { strm: true });
    // Nor is it counted in what's left, nor its location queued.
    let version = s.previews.version().unwrap();
    assert_eq!(s.catalog.preview_counts(version, &[]).await.unwrap().files, 0);
    assert!(s.catalog.locations_to_preview(version).await.unwrap().is_empty());
    // Every location here is a folder the transcoder reads.
    assert!(s.previews.without_previews().await.unwrap().is_empty());
}

/// Nothing shows previews for a copy in several files, so none are made for
/// its files, and none are to go.
#[tokio::test]
async fn a_copy_in_several_files_is_left_out_of_the_backlog_until_its_in_one() {
    let s = setup(&["cd1", "cd2", "Heat"]).await;
    let version = s.previews.version().unwrap();
    s.stack(&["cd1", "cd2"]).await;
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go, counts.failed), (1, 0, 1, 0));
    assert!(s.catalog.file_to_preview(s.file("cd1"), version).await.unwrap().is_none());
    s.run_backlog().await;
    let asked: Vec<String> = s.fake.trickplays.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(s.made(s.file("Heat")).await);
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go, counts.failed), (1, 1, 0, 0));
    assert!(s.catalog.locations_to_preview(version).await.unwrap().is_empty());

    // The second part gone from it, it's a copy in one file: it gets them.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM files WHERE id = ?1").bind(s.file("cd2")).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.catalog.preview_counts(version, &[]).await.unwrap().to_go, 1);
    assert_eq!(s.catalog.locations_to_preview(version).await.unwrap(), [s.location]);
    s.run_backlog().await;
    assert!(s.made(s.file("cd1")).await);
}

/// A file that's a part of one copy and the whole of another gets them.
#[tokio::test]
async fn a_part_that_is_a_copy_of_its_own_too_gets_its_previews() {
    let s = setup(&["cd1", "cd2"]).await;
    let version = s.previews.version().unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO copy_parts (copy_id, position, file_id) SELECT copy_id, 1, ?2 FROM copy_parts WHERE file_id = ?1",
    )
    .bind(s.file("cd1"))
    .bind(s.file("cd2"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.to_go), (1, 1), "cd2 alone");
    s.run_backlog().await;
    assert!(s.made(s.file("cd2")).await);
    assert!(!s.made(s.file("cd1")).await);
}

/// What was made, or failed, before a copy was in several files is kept, but
/// isn't counted or listed; a copy in one file with the same contents is.
#[tokio::test]
async fn what_a_part_had_before_is_kept_but_not_counted() {
    let s = setup(&["damaged", "Heat", "Ronin"]).await;
    let version = s.previews.version().unwrap();
    // Ronin isn't there till it's needed below.
    let ronin = async |sql: &'static str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(sql).bind(s.file("Ronin")).bind(s.file("damaged")).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    ronin("UPDATE files SET missing_since = 1 WHERE id = ?1 AND ?2 IS NOT NULL").await;
    s.run_backlog().await;
    let set = s.catalog.previews_of_file(s.file("Heat")).await.unwrap().unwrap();
    assert_eq!(s.failed().await, 1);
    s.stack(&["damaged", "Heat"]).await;
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go, counts.failed), (0, 0, 0, 0));
    assert_eq!(counts.bytes, set.bytes, "its sheets are still there");
    assert_eq!(s.catalog.failed_previews(10).await.unwrap(), (vec![], 0));
    s.previews.tidy().await.unwrap();
    assert!(s.previews.folder(&set.key).join("0.jpg").is_file());
    // Asked for again, as an earlier run's list may, it says it isn't.
    assert_eq!(s.previews.try_again(&s.jobs, s.file("damaged")).await.unwrap(), Retried::Settled);
    assert!(s.previews.retrying().await.unwrap().is_empty());

    // The same contents as a copy in one file: the failure is that one's.
    ronin(
        "UPDATE files SET missing_since = NULL,
             (fingerprint, size) = (SELECT fingerprint, size FROM files WHERE id = ?2) WHERE id = ?1",
    )
    .await;
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go, counts.failed), (1, 0, 0, 1));
    let (failed, total) = s.catalog.failed_previews(10).await.unwrap();
    assert_eq!((failed[0].file, total), (s.file("Ronin"), 1));
    ronin("UPDATE files SET missing_since = 1 WHERE id = ?1 AND ?2 IS NOT NULL").await;

    // In one file again, it's as it was: nothing's made twice.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM copy_parts WHERE file_id = ?1").bind(s.file("Heat")).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go, counts.failed), (2, 1, 0, 1));
    assert_eq!(s.catalog.failed_previews(10).await.unwrap().0[0].file, s.file("damaged"));
}

#[tokio::test]
async fn make_them_now_makes_the_backlog_outside_quiet_hours_but_not_while_anyone_watches() {
    let s = setup(&["Heat", "Ronin"]).await;
    s.jobs.quiet_hours(false);
    s.jobs.playing(true);
    s.previews.make_now(&s.jobs).await.unwrap();
    assert!(s.previews.asked_now());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(s.fake.trickplays.lock().unwrap().is_empty());
    s.jobs.playing(false);
    // A minute after the last stream ends, it goes on.
    s.clock.advance(Duration::from_secs(61));
    s.jobs.wake();
    s.until(|| async { s.made(s.file("Heat")).await && s.made(s.file("Ronin")).await }).await;
    s.previews.back_to_quiet_hours(&s.jobs).await.unwrap();
    assert!(!s.previews.asked_now());
}

#[tokio::test]
async fn the_backlog_is_made_in_quiet_hours_in_the_shared_order() {
    // Found in one scan, Skyfall last: the newest file, which the backlog
    // once made first, so a big import went backwards by title.
    let s = setup(&["Heat", "Ronin", "Skyfall"]).await;
    s.jobs.quiet_hours(false);
    let version = s.previews.version().unwrap();
    let locations = s.catalog.locations_to_preview(version).await.unwrap();
    s.previews.queue_locations(&s.jobs, &locations).await.unwrap();
    // Outside quiet hours, it waits.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(s.fake.trickplays.lock().unwrap().is_empty());
    // Ronin in someone's My List goes first; the rest by title.
    let ronin = s.work_of(s.file("Ronin")).await;
    s.catalog.set_listed(Uuid::from_u128(1), ronin, true).await.unwrap();
    // As the ranking job does, every quarter hour.
    s.catalog.rank_changed(&catalog::SeesEverything, &|| false).await.unwrap();
    s.jobs.quiet_hours(true);
    s.until(|| async { s.fake.trickplays.lock().unwrap().len() == 3 }).await;
    let asked: Vec<String> = s.fake.trickplays.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    for (at, name) in ["Ronin", "Heat", "Skyfall"].iter().enumerate() {
        assert!(asked[at].contains(name), "{asked:?}");
    }
    s.until(|| async { s.made(s.file("Skyfall")).await }).await;
    let counts = s.catalog.preview_counts(version, &[]).await.unwrap();
    assert_eq!((counts.files, counts.made, counts.to_go), (3, 3, 0));
    assert!(s.catalog.locations_to_preview(version).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_backlog_stopped_as_quiet_hours_end_goes_on_from_where_it_was() {
    let s = setup(&["Heat", "slow", "Skyfall"]).await;
    let version = s.previews.version().unwrap();
    let locations = s.catalog.locations_to_preview(version).await.unwrap();
    s.previews.queue_locations(&s.jobs, &locations).await.unwrap();
    // Quiet hours end while the second is being made.
    s.until(|| async { s.fake.trickplays.lock().unwrap().len() == 2 }).await;
    s.jobs.quiet_hours(false);
    s.until(|| s.stopped_at(locations[0])).await;
    assert!(s.made(s.file("Heat")).await);
    assert!(!s.made(s.file("slow")).await);
    // The next night, it goes on with the one it stopped at.
    s.jobs.quiet_hours(true);
    s.until(|| async { s.made(s.file("Skyfall")).await }).await;
    assert!(s.made(s.file("slow")).await);
    let asked: Vec<String> = s.fake.trickplays.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked.len(), 4, "{asked:?}");
    for (at, name) in ["Heat", "slow", "slow", "Skyfall"].iter().enumerate() {
        assert!(asked[at].contains(name), "{asked:?}");
    }
}

#[tokio::test]
async fn a_title_ranked_ahead_of_where_the_backlog_stopped_goes_first_when_it_goes_on() {
    let s = setup(&["Heat", "slow", "Skyfall"]).await;
    let version = s.previews.version().unwrap();
    let locations = s.catalog.locations_to_preview(version).await.unwrap();
    s.previews.queue_locations(&s.jobs, &locations).await.unwrap();
    s.until(|| async { s.fake.trickplays.lock().unwrap().len() == 2 }).await;
    s.jobs.quiet_hours(false);
    s.until(|| s.stopped_at(locations[0])).await;
    // Skyfall put in My List meanwhile: past where it stopped, but in a
    // better tier.
    let skyfall = s.work_of(s.file("Skyfall")).await;
    s.catalog.set_listed(Uuid::from_u128(1), skyfall, true).await.unwrap();
    s.catalog.rank_changed(&catalog::SeesEverything, &|| false).await.unwrap();
    s.jobs.quiet_hours(true);
    s.until(|| async { s.made(s.file("slow")).await && s.made(s.file("Skyfall")).await }).await;
    let asked: Vec<String> = s.fake.trickplays.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    for (at, name) in ["Heat", "slow", "Skyfall", "slow"].iter().enumerate() {
        assert!(asked[at].contains(name), "{asked:?}");
    }
}

#[tokio::test]
async fn sets_whose_sheets_went_are_made_again_and_a_librarys_are_removed() {
    let s = setup(&["Heat"]).await;
    let file = s.file("Heat");
    let work = s.work_of(file).await;
    s.previews.opened(work).await.unwrap();
    s.until(|| s.made(file)).await;
    let set = s.catalog.previews_of_file(file).await.unwrap().unwrap();
    let folder = s.previews.folder(&set.key);

    // Restored without `generated/`: forgotten, so made again.
    std::fs::remove_dir_all(&folder).unwrap();
    s.previews.tidy().await.unwrap();
    assert!(!s.made(file).await);
    s.previews.opened(work).await.unwrap();
    s.until(|| s.made(file)).await;
    assert!(folder.join("0.jpg").is_file());

    // Removing what was made for a library, with its switch off.
    s.catalog
        .set_library_background(s.library, BackgroundChange { previews: Some(false), ..Default::default() })
        .await
        .unwrap();
    let freed = s.previews.remove_for_library(s.library).await.unwrap();
    assert_eq!(freed, set.bytes);
    assert!(!folder.exists());
    assert!(!s.made(file).await);
    // And with it off, opening the title makes none.
    s.previews.opened(work).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!s.made(file).await);
}

#[tokio::test]
async fn a_backlog_holds_its_folders_storage_once_found() {
    let s = setup(&["Alpha"]).await;
    let subject = s.location.to_string();
    let slot = Claim::new(playback::previews::TRANSCODER_SLOT, 1);
    let backlog = Claim::new(playback::previews::READ_ALONE, 1);
    // Until it's found, the location's own.
    let own = Claim::new(format!("disk.{}", s.location), 1);
    assert_eq!(s.previews.claims(&subject), [own, slot.clone(), backlog.clone()]);
    s.previews.find_storages().await;
    let array = Disk { key: Arc::from("disk:md2"), width: 1 };
    assert_eq!(s.previews.storage(s.location), Some(vec![array]), "the library's folder, not a film's");
    // The backlog and a file of the folder hold the array: another
    // library's folder on it waits for them.
    assert_eq!(s.previews.claims(&subject), [Claim::new("disk.disk:md2", 1), slot.clone(), backlog]);
    let file = playback::previews::file_subject(s.location, s.file("Alpha"));
    assert_eq!(s.previews.claims(&file), [Claim::new("disk.disk:md2", 1), slot]);
}

/// Plays brought from Plex's history (moving-in.md#watch-state-and-history)
/// count for quiet hours learned from when things play, as any play does,
/// and are on a device of their own kind.
#[tokio::test]
async fn plays_brought_from_plex_count_for_learned_quiet_hours() {
    let s = setup(&["Heat"]).await;
    let work = s.work_of(s.file("Heat")).await;
    let (account, profile) = (Uuid::from_u128(801), Uuid::from_u128(901));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'Alex', 0)")
        .bind(account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Alex', 1, 1, 0)")
        .bind(profile)
        .bind(account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let zone = context::Zone::utc();
    let now = 1_795_000_000_000;
    assert_eq!(s.previews.learned_quiet_hours(now, &zone).await.unwrap(), (2, 6), "nothing has played");

    // Plays two days ago at every hour but four in the afternoon.
    const HOUR: i64 = 3_600_000;
    let day = (now / (24 * HOUR) - 2) * 24 * HOUR;
    let plays: Vec<catalog::BroughtPlay> = (0..24)
        .filter(|hour| !(12..16).contains(hour))
        .map(|hour| catalog::BroughtPlay {
            plex_play: format!("machine:{hour}"),
            work,
            copy: None,
            library: Some(s.library),
            at: day + hour * HOUR + HOUR / 2,
            device: "Living Room TV".into(),
        })
        .collect();
    assert_eq!(s.catalog.bring_plays(profile, &plays).await.unwrap(), 20);
    let started: Vec<i64> = sqlx::query_scalar("SELECT started FROM history").fetch_all(s.db.read()).await.unwrap();
    let mut by_hour = [0u64; 24];
    for at in started {
        by_hour[usize::try_from(at.rem_euclid(24 * HOUR) / HOUR).unwrap()] += 1;
    }
    let learned = s.previews.learned_quiet_hours(now, &zone).await.unwrap();
    assert_eq!(learned, playback::previews::quietest(&by_hour));
    assert_ne!(learned, (2, 6), "the plays brought moved them");

    let page = s.playback.history(profile, &playback::HistoryFilter::default()).await.unwrap();
    assert_eq!(page.plays.len(), 20);
    assert!(page.plays.iter().all(|p| playback::DeviceKind::of(&p.device_kind) == Some(playback::DeviceKind::Plex)));
}
