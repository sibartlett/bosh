//! Exercise the queue through both internal readers and ordinary collection.
use super::*;
use playback::downloads::progressive::{Budget, Encoding, Manifest, Output, Reader, ReaderAccess};
use playback::downloads::{CHUNK_BYTES, Size};

const APP: Uuid = Uuid::from_u128(0xf1);

pub(super) async fn prefix(
    State(fake): State<Fake>,
    Path((_, attempt, start, end)): Path<(String, String, usize, usize)>,
) -> Response {
    if fake.prefix.lock().unwrap().as_ref().is_none_or(|(id, _)| id != &attempt) {
        return StatusCode::CONFLICT.into_response();
    }
    let file = fake.converted();
    let mut bytes = file[start..end].to_vec();
    if attempt == "short" {
        bytes.pop();
    } else if attempt == "second" {
        bytes.fill(17);
    }
    bytes.into_response()
}

fn access(s: &Server, device: Uuid) -> ReaderAccess {
    ReaderAccess {
        account: SAM.account,
        profile: SAM.profile,
        device,
        seer: s.api.seer().clone(),
        valid: Arc::new(|| Box::pin(async { true })),
    }
}

async fn app(s: &Server) -> ReaderAccess {
    s.downloads.app_device(s.db.write().await.unwrap(), SAM.account, APP, "Player", "Test", "one").await.unwrap();
    access(s, APP)
}

fn output(s: &Server) -> Output {
    Output { work: s.work, copy: s.copy, encoding: Encoding::Ladder(Size::P720), audio: Some(1) }
}

async fn until(reader: &Reader, ready: impl Fn(&Manifest) -> bool) -> Manifest {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let m = reader.manifest().await.unwrap();
            if ready(&m) {
                break m;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    })
    .await
    .unwrap()
}

async fn read(reader: &mut Reader) -> Vec<u8> {
    let mut result = Vec::new();
    while let Some(bytes) = reader.next().await.unwrap() {
        assert!(bytes.len() <= 256 * 1024);
        result.extend_from_slice(&bytes);
    }
    result
}

async fn growing(size: usize, bytes: usize) -> Server {
    let s = server_converting(size).await;
    s.fake.busy.store(true, Ordering::SeqCst);
    *s.fake.prefix.lock().unwrap() = Some(("first".into(), bytes));
    s
}

#[tokio::test]
async fn readers_share_bytes_but_never_credentials_or_cancellation() {
    let chunk = CHUNK_BYTES as usize;
    let s = growing(THREE_CHUNKS, chunk + 9).await;
    let grant = app(&s).await;
    let valid = Arc::new(AtomicBool::new(true));
    let mut temporary = grant.clone();
    temporary.valid = {
        let valid = valid.clone();
        Arc::new(move || Box::pin(std::future::ready(valid.load(Ordering::SeqCst))))
    };
    let mut live = s.downloads.progressive(temporary.clone(), output(&s)).await.unwrap();
    let slow = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    let mut other = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    let early = until(&live, |m| m.available == CHUNK_BYTES + 9).await;
    assert_eq!(early.size, None);
    let bytes = s.fake.converted();
    assert_eq!(early.hashes, [hex(&Sha256::digest(&bytes[..chunk]))]);
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 3);
    assert!(s.downloads.list(SAM.profile).await.unwrap().is_empty());
    assert_eq!(s.downloads.held_bytes().await.unwrap(), 0);
    assert!(bytes_in(&s.conversions) < CHUNK_BYTES + 1024, "only the prefix and pending subtitles");
    assert!(live.next().await.unwrap().is_some());
    valid.store(false, Ordering::SeqCst);
    assert!(live.next().await.is_err());
    assert!(s.downloads.progressive(temporary, output(&s)).await.is_err());
    drop(live);
    drop(slow);
    s.device("sam", SAMS_PHONE, "Phone").await;
    let id = Uuid::parse_str(&s.ask_size("720p").await).unwrap();
    let device = s.downloads.device_reader(access(&s, SAMS_PHONE), id).await.unwrap();
    assert!(s.downloads.device_reader(grant.clone(), id).await.is_err());
    let attempt = early.attempt.unwrap();
    assert_eq!(&device.read_at(attempt, CHUNK_BYTES, 10).await.unwrap()[..], &bytes[chunk..chunk + 9]);
    assert!(device.read_at(Uuid::nil(), 0, 1).await.is_err());
    assert!(device.read_at(attempt, CHUNK_BYTES + 9, 1).await.is_err());
    assert_eq!(s.check_in("sam", SAMS_PHONE).await["downloads"][0]["action"], "wait");
    s.fake.busy.store(false, Ordering::SeqCst);
    assert_eq!(read(&mut other).await, bytes);
    let done = device.manifest().await.unwrap();
    assert_eq!(done.attempt, Some(attempt));
    assert_eq!(done.size, Some(bytes.len() as u64));
    assert_eq!(done.hashes, bytes.chunks(chunk).map(|b| hex(&Sha256::digest(b))).collect::<Vec<_>>());
    let check = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(s.collect(&check["downloads"][0]["file"]).await, bytes);
    let mut cached = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    assert_eq!(cached.manifest().await.unwrap().attempt, Some(attempt));
    assert_eq!(read(&mut cached).await, bytes);
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1);
    s.execute("UPDATE files SET size = size + 1").await;
    assert!(s.downloads.progressive(grant, output(&s)).await.is_err());
    assert!(device.read_at(attempt, 0, 1).await.is_err());
}

#[tokio::test]
async fn a_new_encode_replaces_the_prefix_even_with_the_same_conversion_id() {
    let s = growing(CONVERTED, 1000).await;
    let grant = app(&s).await;
    let mut first = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    assert_eq!(first.next().await.unwrap().unwrap().len(), 1000);
    let old = first.manifest().await.unwrap().attempt.unwrap();
    *s.fake.prefix.lock().unwrap() = Some(("second".into(), 2000));
    let mut second = s.downloads.progressive(grant, output(&s)).await.unwrap();
    let new = until(&second, |m| m.available == 2000).await;
    assert!(first.observer().manifest().await.is_err());
    assert_ne!(new.attempt, Some(old));
    assert!(first.next().await.is_err());
    assert!(first.read_at(old, 0, 1).await.is_err());
    s.fake.busy.store(false, Ordering::SeqCst);
    assert_eq!(read(&mut second).await, vec![17; CONVERTED]);
}

#[tokio::test]
async fn a_cut_or_failed_response_has_no_successful_eof() {
    for wrong in [Some(Wrong::FilmCut), Some(Wrong::Film), None] {
        let s = growing(CONVERTED, 1000).await;
        let mut reader = s.downloads.progressive(app(&s).await, output(&s)).await.unwrap();
        assert_eq!(reader.next().await.unwrap().unwrap().len(), 1000);
        if let Some(wrong) = wrong {
            s.fake.wrong.lock().unwrap().push(wrong);
        } else {
            *s.fake.prefix.lock().unwrap() = Some(("short".into(), 2000));
        }
        assert!(tokio::time::timeout(Duration::from_secs(5), reader.next()).await.unwrap().is_err());
        assert_eq!(s.downloads.held_bytes().await.unwrap(), 0);
        drop(reader);
        s.holds(&[]).await;
    }
}

#[tokio::test]
async fn access_and_exact_output_are_checked_on_a_live_download() {
    let s = growing(CONVERTED, 500).await;
    let grant = app(&s).await;
    for bad in [
        Output { audio: Some(3), ..output(&s) },
        Output { encoding: Encoding::Budget(Budget { max_width: 640, video_kbps: 100, audio_kbps: 64 }), ..output(&s) },
        Output { audio: None, ..output(&s) },
        Output { copy: Uuid::nil(), ..output(&s) },
        Output { encoding: Encoding::Ladder(Size::Original), ..output(&s) },
    ] {
        assert!(s.downloads.progressive(grant.clone(), bad).await.is_err());
    }
    assert!(s.fake.conversions.lock().unwrap().is_empty());
    let mut reader = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    assert!(reader.next().await.unwrap().is_some());
    s.api.seer().limits().set(SAM.profile, limits::Limits { downloads: false, ..Default::default() }).await.unwrap();
    assert!(reader.next().await.is_err());
    assert!(s.downloads.progressive(grant, output(&s)).await.is_err());
    s.holds(&[]).await;
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 0);
}

/// Run with BOSH_TEST_TRANSCODER pointing to a matching build. Both
/// processes are local. The second uses the external HTTP contract.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built transcoder and FFmpeg with libx264"]
async fn real_progressive_mp4() {
    use std::process::{Command, Stdio};
    use tokio::io::{AsyncBufReadExt, BufReader};

    let program = std::path::PathBuf::from(std::env::var_os("BOSH_TEST_TRANSCODER").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=48:size=1280x720:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=48",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-ac",
                "2",
                "-c:a",
                "aac"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );

    let context = Context::system();
    let transcoders = playback::Transcoders::new();
    let mut managed = playback::Managed::new(program.clone(), dir.path().join("managed"), Arc::new(|_| {}));
    managed.args = vec!["--max-hw-jobs".into(), "0".into()];
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut changes = transcoders.changes();
    let running = tokio::spawn(managed.run(context.clone(), transcoders.clone(), stopped));
    tokio::time::timeout(Duration::from_secs(120), changes.changed()).await.unwrap().unwrap();
    exercise(&source, transcoders, "managed").await;
    stop.send_replace(true);
    running.await.unwrap();

    let token = context.new_id().simple().to_string();
    let mut child = tokio::process::Command::new(program)
        .args(["--listen", "127.0.0.1:0", "--announce", "--max-hw-jobs", "0", "--work-dir"])
        .arg(dir.path().join("external"))
        .env(transcoder_api::TOKEN_ENV, &token)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let line = BufReader::new(child.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
    let addr = serde_json::from_str::<transcoder_api::Announce>(&line).unwrap().addr;
    let external = playback::Transcoder::connect(format!("http://{addr}/").parse().unwrap(), &token).await.unwrap();
    exercise(&source, playback::Transcoders::fixed(external), "external").await;
    child.kill().await.unwrap();
}

async fn exercise(source: &std::path::Path, transcoders: playback::Transcoders, mode: &str) {
    let s = server_with(0, Some((source, transcoders))).await;
    s.downloads.set_look_every(Duration::from_secs(2));
    let grant = app(&s).await;
    s.device("sam", SAMS_PHONE, "Phone").await;
    let clock = Context::system();
    let start = clock.clock().elapsed();
    let mut reader = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    let mut bytes =
        tokio::time::timeout(Duration::from_secs(30), reader.next()).await.unwrap().unwrap().unwrap().to_vec();
    let first = clock.clock().elapsed() - start;
    let initial = reader.manifest().await.unwrap();
    assert_eq!(initial.size, None);
    assert!(!bytes.is_empty());
    let attempt = initial.attempt.unwrap();
    let mut late = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    let id = Uuid::parse_str(&s.ask_size("720p").await).unwrap();
    let device = s.downloads.device_reader(access(&s, SAMS_PHONE), id).await.unwrap();
    let manifest = until(&device, |m| !m.hashes.is_empty()).await;
    let chunk = clock.clock().elapsed() - start;
    assert!(manifest.progress.is_some_and(|p| p > 0. && p < 1.));
    assert!(manifest.size.is_none(), "first whole chunk before completion");
    let mut collected = Vec::new();
    while collected.len() < CHUNK_BYTES as usize {
        collected.extend_from_slice(
            &device.read_at(attempt, collected.len() as u64, CHUNK_BYTES as usize - collected.len()).await.unwrap(),
        );
    }
    assert_eq!(hex(&Sha256::digest(&collected)), manifest.hashes[0]);
    bytes.extend_from_slice(&read(&mut reader).await);
    let elapsed = clock.clock().elapsed() - start;
    eprintln!("{mode}: first {first:?}, chunk {chunk:?}, EOF {elapsed:?}, {} bytes", bytes.len());
    assert!(bytes.starts_with(&collected));
    let final_manifest = reader.manifest().await.unwrap();
    assert_eq!(final_manifest.attempt, Some(attempt));
    assert_eq!(final_manifest.size, Some(bytes.len() as u64));
    assert_eq!(
        final_manifest.hashes,
        bytes.chunks(CHUNK_BYTES as usize).map(|b| hex(&Sha256::digest(b))).collect::<Vec<_>>()
    );
    assert_eq!(read(&mut late).await, bytes);
    let check = s.check_in("sam", SAMS_PHONE).await;
    assert_eq!(s.collect(&check["downloads"][0]["file"]).await, bytes);
    let cached = s.downloads.progressive(grant, output(&s)).await.unwrap();
    assert_eq!(cached.manifest().await.unwrap().attempt, Some(attempt));
    let smaller =
        Output { encoding: Encoding::Budget(Budget { max_width: 640, video_kbps: 500, audio_kbps: 64 }), ..output(&s) };
    let mut mobile = s.downloads.progressive(app(&s).await, smaller).await.unwrap();
    let progress = mobile.observer();
    let first = mobile.next().await.unwrap().unwrap();
    assert!(progress.manifest().await.unwrap().size.is_none());
    let mut mobile_bytes = first.to_vec();
    mobile_bytes.extend_from_slice(&read(&mut mobile).await);
    let mobile_file = s._dir.path().join("smaller.mp4");
    std::fs::write(&mobile_file, &mobile_bytes).unwrap();
    let (info, _) = s.playback.transcoder().unwrap().probe(mobile_file.to_str().unwrap()).await.unwrap();
    assert_eq!((info.video().unwrap().width, info.video().unwrap().height), (Some(640), Some(360)));
    assert_eq!(info.default_audio().unwrap().channels, Some(2));
    for kind in [b"moov", b"moof", b"tfhd", b"tfdt", b"trun"] {
        assert!(mobile_bytes.windows(4).any(|name| name == kind));
    }
    assert!(mobile_bytes.len() < bytes.len() / 2);
    let made = mobile.manifest().await.unwrap().attempt.unwrap();
    assert_ne!(made, attempt);
    assert_eq!(
        s.downloads.progressive(app(&s).await, smaller).await.unwrap().manifest().await.unwrap().attempt,
        Some(made)
    );
    if mode == "managed" {
        playback_takes_the_last_slot(&s).await;
    }
    let output = s._dir.path().join("assembled.mp4");
    std::fs::write(&output, &bytes).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(&output)
        .output()
        .unwrap();
    let media: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(media["streams"][0]["codec_name"], "h264");
    assert_eq!(media["streams"][1]["codec_name"], "aac");
    assert_eq!(media["streams"][1]["channels"], 2);
    assert!((media["format"]["duration"].as_str().unwrap().parse::<f64>().unwrap() - 48.).abs() < 0.5);
    for position in ["0", "36"] {
        let decoded = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-xerror", "-ss", position, "-i"])
            .arg(&output)
            .args(["-t", "1", "-f", "framemd5", "-"])
            .output()
            .unwrap();
        assert!(
            decoded.status.success() && decoded.stdout.len() > 1000,
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
    }
}

#[tokio::test]
async fn only_the_exact_output_reuses_a_file() {
    let s = server().await;
    let grant = app(&s).await;
    let mut attempts = std::collections::HashSet::new();
    for (width, video, audio, track) in [
        (640, 500, 64, 1),
        (854, 1000, 96, 1),
        (1280, 2000, 128, 1),
        (1920, 4000, 192, 1),
        (640, 500, 96, 1),
        (640, 1000, 64, 1),
        (854, 500, 64, 1),
        (640, 500, 64, 2),
    ] {
        let budget = Budget { max_width: width, video_kbps: video, audio_kbps: audio };
        let wanted = Output { encoding: Encoding::Budget(budget), audio: Some(track), ..output(&s) };
        let r = s.downloads.progressive(grant.clone(), wanted).await.unwrap();
        let attempt = until(&r, |m| m.size.is_some()).await.attempt.unwrap();
        assert!(attempts.insert(attempt));
        let cached = s.downloads.progressive(grant.clone(), wanted).await.unwrap();
        assert_eq!(cached.manifest().await.unwrap().attempt, Some(attempt));
        let requests = s.fake.conversions.lock().unwrap();
        assert_eq!(requests.len(), attempts.len());
        let req = requests.last().unwrap();
        let v = req.video.as_ref().unwrap();
        assert_eq!((v.max_width, v.max_height, v.max_bitrate_kbps), (Some(width), None, Some(video)));
        let a = req.audio.as_ref().unwrap();
        assert_eq!((a.stream_index, a.bitrate_kbps), (Some(track), Some(audio)));
    }
}

async fn playback_takes_the_last_slot(s: &Server) {
    s.playback.change_settings(|settings| settings.streams = Some(1)).await.unwrap();
    let wanted = Output { encoding: Encoding::Ladder(Size::P540), ..output(s) };
    let mut reader = s.downloads.progressive(app(s).await, wanted).await.unwrap();
    assert!(reader.next().await.unwrap().is_some());
    let attempt = reader.manifest().await.unwrap().attempt;
    let again = s.downloads.progressive(app(s).await, wanted).await.unwrap();
    let body = json!({"work": s.work, "device": SAMS_PHONE, "profile":{
        "containers":["mp4"],"video":[{"codec":"h264"}],"audio_decode":["aac"],
        "hls":{"segments":["ts","fmp4"],"variants":true},"seamless_switch":false
    }});
    let play = s.send("sam", Method::POST, "/api/v1/play", Some(body), None).await;
    let status = play.status();
    let decision = json(play).await;
    assert!(status.is_success(), "{decision}");
    assert_eq!(s.playback.conversions_now().0, 1);
    until(&again, |m| m.state == playback::downloads::State::Queued).await;
    assert!(reader.next().await.is_err());
    let id = Uuid::parse_str(decision["session"].as_str().unwrap()).unwrap();
    assert!(s.playback.stop(id, playback::StopNote { by: "Test".into(), message: None }).await);
    // GaveWay records its retry time after the queue row moves.
    tokio::time::timeout(Duration::from_secs(10), async {
        while s.jobs.list(10).await.unwrap().iter().any(|job| job.running) {
            tokio::time::sleep(LOOK_EVERY).await;
        }
    })
    .await
    .unwrap();
    s.clock.advance(Duration::from_secs(61));
    s.jobs.wake();
    let done = until(&again, |m| m.size.is_some()).await;
    assert_ne!(done.attempt, attempt);
}

#[tokio::test]
async fn a_transcoder_restart_interrupts_the_response_and_the_device_gets_a_fresh_attempt() {
    let s = growing(CONVERTED, 500).await;
    s.device("sam", SAMS_PHONE, "Phone").await;
    let id = Uuid::parse_str(&s.ask_size("720p").await).unwrap();
    let device = s.downloads.device_reader(access(&s, SAMS_PHONE), id).await.unwrap();
    let mut reader = s.downloads.progressive(app(&s).await, output(&s)).await.unwrap();
    assert!(reader.next().await.unwrap().is_some());
    let first = reader.manifest().await.unwrap().attempt.unwrap();
    s.fake.wrong.lock().unwrap().push(Wrong::Restart);
    let new = until(&device, |m| m.attempt.is_some_and(|a| a != first)).await;
    assert!(reader.next().await.is_err());
    assert!(device.read_at(first, 0, 1).await.is_err());
    s.fake.busy.store(false, Ordering::SeqCst);
    assert_eq!(until(&device, |m| m.size.is_some()).await.attempt, new.attempt);
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn startup_drops_disconnected_requests_and_partial_files_but_resumes_devices() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "Phone").await;
    let (file, id) = download_left(&s, 1, "720p", "converting").await;
    s.execute("INSERT INTO downloads (id,account_id,profile_id,work_id,copy_id,size,audio,burned,file_id,state,asked,ask_size,reader_device)
               SELECT randomblob(16),account_id,profile_id,work_id,copy_id,size,audio,burned,file_id,state,asked,ask_size,randomblob(16) FROM downloads").await;
    tokio::fs::create_dir_all(&s.conversions).await.unwrap();
    tokio::fs::write(s.conversions.join("abandoned.mp4.part"), b"broken").await.unwrap();
    s.downloads.resume().await.unwrap();
    s.until(&id.to_string(), "ready").await;
    s.holds(&made_of(file)).await;
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 1);
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn revocation_ends_an_idle_lease_even_when_the_socket_never_reads_again() {
    let s = growing(CONVERTED, 500).await;
    let grant = app(&s).await;
    let reader = s.downloads.progressive(grant, output(&s)).await.unwrap();
    let observer = reader.observer();
    until(&reader, |m| m.available > 0).await;
    s.execute("UPDATE accounts SET disabled = 1").await;
    s.holds(&[]).await;
    assert!(observer.manifest().await.is_err());
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 0);
}

#[tokio::test]
async fn an_apps_only_list_allows_just_that_apps_own_request_with_conversion() {
    let s = growing(CONVERTED, 500).await;
    s.add_kid().await;
    s.device("kid", SAMS_PHONE, "Phone").await;
    let allowed = ReaderAccess { profile: SAMS_KID.profile, ..app(&s).await };
    let other = Uuid::from_u128(0xf2);
    s.downloads.app_device(s.db.write().await.unwrap(), SAM.account, other, "Player", "Test", "two").await.unwrap();
    let denied = ReaderAccess { device: other, ..allowed.clone() };
    let limit = |conversion| limits::Limits {
        downloads: true,
        conversion,
        download_devices: Some(vec![APP]),
        ..Default::default()
    };
    s.api.seer().limits().set(SAMS_KID.profile, limit(true)).await.unwrap();
    assert_eq!(s.ask("kid", SAMS_PHONE).await.status(), StatusCode::NOT_FOUND);
    let mut active = s.downloads.progressive(allowed.clone(), output(&s)).await.unwrap();
    assert!(active.next().await.unwrap().is_some());
    assert!(s.downloads.progressive(denied, output(&s)).await.is_err());
    s.api.seer().limits().set(SAMS_KID.profile, limit(false)).await.unwrap();
    assert!(active.next().await.is_err());
    assert!(s.downloads.progressive(allowed, output(&s)).await.is_err());
    s.holds(&[]).await;
}

#[tokio::test]
async fn a_damaged_cached_file_fails_and_a_retry_rebuilds_it() {
    let s = server().await;
    let grant = app(&s).await;
    let mut reader = s.downloads.progressive(grant.clone(), output(&s)).await.unwrap();
    let made = until(&reader, |m| m.size.is_some()).await;
    let file = files_in(&s.conversions).into_iter().find(|p| p.ends_with(".mp4")).unwrap();
    tokio::fs::write(s.conversions.join(file), b"cut").await.unwrap();
    assert!(reader.next().await.is_err());
    assert!(reader.next().await.is_err());
    let mut again = s.downloads.progressive(grant, output(&s)).await.unwrap();
    assert_eq!(read(&mut again).await, s.fake.converted());
    assert_ne!(again.manifest().await.unwrap().attempt, made.attempt);
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn another_account_can_share_the_work_but_losing_the_library_ends_just_its_reader() {
    let s = growing(CONVERTED, 500).await;
    let mut sam = s.downloads.progressive(app(&s).await, output(&s)).await.unwrap();
    let first = sam.next().await.unwrap().unwrap();
    s.downloads
        .app_device(s.db.write().await.unwrap(), ALEX.account, ALEXS_TABLET, "Player", "Test", "two")
        .await
        .unwrap();
    let alex = ReaderAccess { account: ALEX.account, profile: ALEX.profile, ..access(&s, ALEXS_TABLET) };
    let mut other = s.downloads.progressive(alex.clone(), output(&s)).await.unwrap();
    assert_eq!(other.next().await.unwrap().unwrap(), first);
    assert_eq!(s.downloads.queue(&[SAM.profile, ALEX.profile]).await.unwrap().len(), 2);
    let blocked = limits::Limits { libraries: Some(vec![]), downloads: true, ..Default::default() };
    s.api.seer().limits().set(ALEX.profile, blocked).await.unwrap();
    assert!(other.next().await.is_err());
    assert!(s.downloads.progressive(alex.clone(), output(&s)).await.is_err());
    s.fake.busy.store(false, Ordering::SeqCst);
    assert_eq!([first.to_vec(), read(&mut sam).await].concat(), s.fake.converted());
    assert!(s.downloads.progressive(alex, output(&s)).await.is_err());
    assert_eq!(s.fake.conversions.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_connections_request_cannot_be_canceled_through_device_controls() {
    let s = growing(CONVERTED, 500).await;
    let grant = app(&s).await;
    let mut readers = Vec::new();
    for _ in 0..20 {
        readers.push(s.downloads.progressive(grant.clone(), output(&s)).await.unwrap());
    }
    assert!(matches!(
        s.downloads.progressive(grant, output(&s)).await,
        Err(playback::downloads::DownloadError::LimitReached)
    ));
    let queue = s.downloads.queue(&[SAM.profile]).await.unwrap();
    assert_eq!(queue.len(), 20);
    assert!(queue.iter().all(|q| q.device.is_none()));
    assert!(s.downloads.cancel(SAM.account, SAM.profile, true, queue[0].id, false).await.is_err());
    let observer = readers[0].observer();
    until(&readers[0], |m| m.available > 0).await;
    drop(readers);
    s.holds(&[]).await;
    assert!(observer.manifest().await.is_err());
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_stalled_response_cannot_hold_a_replacement_attempt() {
    let s = growing(CONVERTED, 1000).await;
    let mut first = s.downloads.progressive(app(&s).await, output(&s)).await.unwrap();
    assert!(first.next().await.unwrap().is_some());
    *s.fake.prefix.lock().unwrap() = Some(("second".into(), 2000));
    s.holds(&[]).await;
    assert!(first.next().await.is_err());
    assert_eq!(s.downloads.queue_count(&[SAM.profile]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_wrong_length_on_disk_never_becomes_a_ready_file() {
    let s = growing(CONVERTED, 1000).await;
    let mut reader = s.downloads.progressive(app(&s).await, output(&s)).await.unwrap();
    assert!(reader.next().await.unwrap().is_some());
    let file = files_in(&s.conversions).into_iter().find(|p| p.ends_with(".mp4.part")).unwrap();
    let part = tokio::fs::OpenOptions::new().write(true).open(s.conversions.join(file)).await.unwrap();
    part.set_len(CONVERTED as u64 + 1).await.unwrap();
    drop(part);
    s.fake.busy.store(false, Ordering::SeqCst);
    s.tried(1).await;
    assert!(reader.next().await.is_err());
    assert_eq!(s.downloads.held_bytes().await.unwrap(), 0);
    s.holds(&[]).await;
}

#[tokio::test]
async fn a_progress_check_in_flight_cannot_follow_a_replacement_after_the_first_read() {
    let s = growing(CONVERTED, 500).await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let hold = Arc::new(AtomicBool::new(false));
    let grant = app(&s).await;
    let mut access = grant.clone();
    access.valid = {
        let hold = hold.clone();
        let gate = gate.clone();
        Arc::new(move || {
            let wait = hold.swap(false, Ordering::SeqCst);
            let gate = gate.clone();
            Box::pin(async move {
                if wait {
                    gate.notified().await;
                }
                true
            })
        })
    };
    let mut first = s.downloads.progressive(access, output(&s)).await.unwrap();
    let second = s.downloads.progressive(grant, output(&s)).await.unwrap();
    until(&second, |m| m.available == 500).await;
    let observer = first.observer();
    hold.store(true, Ordering::SeqCst);
    let checking = observer.manifest();
    tokio::pin!(checking);
    assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(checking.as_mut().poll(cx).is_pending())).await);
    assert!(first.next().await.unwrap().is_some());
    *s.fake.prefix.lock().unwrap() = Some(("second".into(), 2000));
    until(&second, |m| m.available == 2000).await;
    gate.notify_one();
    assert!(checking.await.is_err());
}

#[tokio::test]
async fn check_in_offers_only_hash_covered_ranges_for_one_device_and_attempt() {
    let chunk = CHUNK_BYTES as usize;
    let s = growing(THREE_CHUNKS, chunk + 9).await;
    s.device("sam", SAMS_PHONE, "Phone").await;
    s.device("sam", SAMS_LAPTOP, "Laptop").await;
    s.add_kid().await;
    let id = s.ask_size("720p").await;
    let reader = s.downloads.device_reader(access(&s, SAMS_PHONE), id.parse().unwrap()).await.unwrap();
    let early = until(&reader, |m| !m.hashes.is_empty()).await;
    let entry = &s.check_in("sam", SAMS_PHONE).await["downloads"][0];
    assert_eq!(entry["action"], "wait");
    assert!(entry["file"].is_null());
    let prefix = &entry["prefix"];
    assert_eq!(prefix["attempt"], json!(early.attempt));
    assert_eq!(prefix["bytes"], CHUNK_BYTES);
    assert_eq!(prefix["chunks"], json!(early.hashes));
    assert_eq!(s.collect(prefix).await, s.fake.converted()[..chunk]);
    assert_eq!(s.check_in("sam", SAMS_LAPTOP).await["downloads"], json!([]));
    let other = &s.check_in("kid", SAMS_PHONE).await["others"][0];
    assert_eq!(other["prefix"]["attempt"], prefix["attempt"]);
    assert!(other.get("title").is_none());
    assert_eq!(s.report("sam", SAMS_PHONE, &id, "on_device").await, StatusCode::CONFLICT);

    let url = prefix["url"].as_str().unwrap();
    let get = async |url: &str, range: &str| s.send("nobody", Method::GET, url, None, Some(range)).await;
    assert_eq!(get(url, "bytes=8388608-").await.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(get(&url.replace(".8388608/", ".8388609/"), "bytes=0-1").await.status(), StatusCode::NOT_FOUND);
    let mut body = get(url, "bytes=0-").await.into_body();
    assert!(body.frame().await.unwrap().unwrap().into_data().unwrap().len() <= 256 * 1024);
    *s.fake.prefix.lock().unwrap() = Some(("second".into(), chunk + 10));
    let second = until(&reader, |m| m.available == CHUNK_BYTES + 10).await;
    assert_ne!(second.attempt, early.attempt);
    assert!(body.frame().await.unwrap().is_err());
    assert_eq!(get(url, "bytes=0-1").await.status(), StatusCode::NOT_FOUND);
    let fresh = s.check_in("sam", SAMS_PHONE).await;
    let new = fresh["downloads"][0]["prefix"]["url"].as_str().unwrap();
    assert_eq!(get(new, "bytes=0-1").await.status(), StatusCode::PARTIAL_CONTENT);
    s.clock.advance(DAY);
    assert_eq!(get(new, "bytes=0-1").await.status(), StatusCode::NOT_FOUND);

    s.fake.busy.store(false, Ordering::SeqCst);
    until(&reader, |m| m.size.is_some()).await;
    let check = s.check_in("sam", SAMS_PHONE).await;
    let file = &check["downloads"][0]["file"];
    assert_eq!(file["attempt"], json!(second.attempt));
    assert_eq!(s.collect(file).await, vec![17; THREE_CHUNKS]);
    let report = async |attempt| {
        let path = format!("/api/v1/devices/{SAMS_PHONE}/downloads/{id}");
        s.send("sam", Method::PUT, &path, Some(json!({"state":"on_device","attempt":attempt})), None).await.status()
    };
    assert_eq!(report(early.attempt).await, StatusCode::CONFLICT);
    assert_eq!(report(second.attempt).await, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_prefix_stops_when_access_is_revoked_or_the_device_removed() {
    for remove in [false, true] {
        let s = growing(THREE_CHUNKS, CHUNK_BYTES as usize).await;
        s.device("sam", SAMS_PHONE, "Phone").await;
        let id = s.ask_size("720p").await;
        let reader = s.downloads.device_reader(access(&s, SAMS_PHONE), id.parse().unwrap()).await.unwrap();
        until(&reader, |m| !m.hashes.is_empty()).await;
        let check = s.check_in("sam", SAMS_PHONE).await;
        let url = check["downloads"][0]["prefix"]["url"].as_str().unwrap();
        let mut body = s.send("nobody", Method::GET, url, None, None).await.into_body();
        assert!(body.frame().await.unwrap().is_ok());
        if remove {
            let mut tx = s.db.write().await.unwrap();
            let removed = s.downloads.remove_device(&mut tx, SAM.account, SAMS_PHONE).await.unwrap();
            tx.commit().await.unwrap();
            s.downloads.device_removed(removed).await;
        } else {
            s.api
                .seer()
                .limits()
                .set(SAM.profile, limits::Limits { downloads: false, ..Default::default() })
                .await
                .unwrap();
        }
        assert!(body.frame().await.unwrap().is_err());
        assert_eq!(s.send("nobody", Method::GET, url, None, None).await.status(), StatusCode::NOT_FOUND);
    }
}
