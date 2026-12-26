//! An Original of HEVC (playback.md#converted-downloads): offered to, and
//! made for, only a device that says it plays it.

use super::*;

const PLAYS_HEVC: [&str; 2] = ["hevc", "hevc10"];

/// Sam's `device` says what it is, and that it plays `decodes`.
async fn says(s: &Server, device: Uuid, decodes: &[&str]) {
    let body = json!({ "name": "iPad, Safari", "keeps_downloads": true, "decodes": decodes });
    let answer = s.send("sam", Method::PUT, &format!("/api/v1/devices/{device}"), Some(body), None).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
}

/// Has the film's copy be replaced by one whose video is as `video` says.
async fn film_becomes(s: &Server, video: Value) {
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let mut media: Value = serde_json::from_str(&probe).unwrap();
    let stream = media["streams"][0].as_object_mut().unwrap();
    stream.extend(video.as_object().unwrap().clone());
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1, size = size + 1")
        .bind(media.to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// 10-bit HEVC in SDR, as most encodes are.
async fn film_becomes_hevc(s: &Server) {
    film_becomes(s, json!({ "codec": "hevc", "profile": "Main 10", "pix_fmt": "yuv420p10le", "level": 120 })).await;
}

async fn film_becomes_h264(s: &Server) {
    film_becomes(s, json!({ "codec": "h264", "profile": "High", "pix_fmt": "yuv420p", "level": 41 })).await;
}

/// The sizes offered `who` for `device`, asked from Sam's phone; or why not.
async fn offered(s: &Server, who: &str, device: Uuid) -> (StatusCode, Vec<String>) {
    let uri = format!("/api/v1/conversions/sizes?work={}&device={device}&from={SAMS_PHONE}", s.work);
    let answer = s.send(who, Method::GET, &uri, None, None).await;
    let status = answer.status();
    let sizes = json(answer).await["downloads"].as_array().cloned().unwrap_or_default();
    (status, sizes.iter().map(|d| d["size"].as_str().unwrap().to_owned()).collect())
}

const LADDER: [&str; 4] = ["1080p", "720p", "540p", "360p"];
const WITH_ORIGINAL: [&str; 5] = ["original", "1080p", "720p", "540p", "360p"];

fn size_of(list: &Value, id: &str) -> String {
    let downloads = list["downloads"].as_array().unwrap();
    downloads.iter().find(|d| d["id"] == id).unwrap()["size"].as_str().unwrap().to_owned()
}

/// The last conversion asked of the transcoder: whether it copies the video.
fn copied_last(s: &Server) -> bool {
    let asked = s.fake.conversions.lock().unwrap();
    asked.last().unwrap().video.as_ref().unwrap().mode == transcoder_api::VideoMode::Copy
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_of_hevc_is_offered_and_made_only_for_a_device_that_says_it_plays_it() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    // One that hasn't said, which leaves it out.
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    assert_eq!(offered(&s, "sam", SAMS_PHONE).await, (StatusCode::OK, WITH_ORIGINAL.map(str::to_owned).to_vec()));
    assert_eq!(offered(&s, "sam", SAMS_LAPTOP).await, (StatusCode::OK, LADDER.map(str::to_owned).to_vec()));
    // The work's page, for any device, says what every one plays.
    let work = json(s.send("sam", Method::GET, &format!("/api/v1/works/{}", s.work), None, None).await).await;
    assert_eq!(work["downloads"][0]["size"], "1080p");

    // Asked for all the same, it's a size there.
    let laptops = s.ask_size_for(SAMS_LAPTOP, "original").await;
    assert_eq!(laptops["size"], "1080p");
    s.until(laptops["id"].as_str().unwrap(), "ready").await;
    assert!(!copied_last(&s));
    let phones = s.ask_size_for(SAMS_PHONE, "original").await;
    assert_eq!(phones["size"], "original");
    s.until(phones["id"].as_str().unwrap(), "ready").await;
    assert!(copied_last(&s), "the HEVC as it is");

    // It plays only 8 bits, and says no more.
    says(&s, SAMS_LAPTOP, &["hevc"]).await;
    assert_eq!(offered(&s, "sam", SAMS_LAPTOP).await.1, LADDER);
    film_becomes(&s, json!({ "profile": "Main", "pix_fmt": "yuv420p" })).await;
    assert_eq!(offered(&s, "sam", SAMS_LAPTOP).await.1, WITH_ORIGINAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_stops_saying_it_plays_hevc_keeps_its_original_and_is_given_no_more() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    let first = s.ask_size("original").await;
    s.until(&first, "ready").await;
    s.collect_all("sam", SAMS_PHONE).await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let list = s.list("sam").await;
    assert_eq!(s.state_of(&list, &first), "on_device");
    assert_eq!(list["downloads"][0]["size"], "original");
    let second = s.ask_size_for(SAMS_PHONE, "original").await;
    assert_eq!(second["size"], "1080p");

    // Try again asks as a new one does.
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    let failed = s.ask_size("original").await;
    s.until(&failed, "ready").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE downloads SET state = 'failed', error = 'device' WHERE id = ?1")
        .bind(Uuid::parse_str(&failed).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let answer = json(super::again(&s, "sam", &failed, SAMS_PHONE).await).await;
    assert_eq!(answer["downloads"][0]["size"], "1080p", "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_waiting_its_turn_is_made_at_a_size_once_its_device_stops_saying_it_plays_hevc() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    let (_, download) = original_cut_short(&s).await;
    s.downloads.resume().await.unwrap();
    let list = s.until(&download.to_string(), "ready").await;
    assert_eq!(list["downloads"][0]["size"], "1080p");
    assert!(!copied_last(&s));

    // For one that says so, it's the original.
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    let (_, download) = original_cut_short(&s).await;
    s.downloads.resume().await.unwrap();
    let list = s.until(&download.to_string(), "ready").await;
    assert_eq!(list["downloads"][0]["size"], "original");
    assert!(copied_last(&s));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_device_that_stops_saying_it_plays_hevc_leaves_the_original_to_another_waiting_for_it() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    // Asked for when it said so, and no more.
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let (_, phones) = original_cut_short(&s).await;
    let laptops = Uuid::from_u128(0xd2);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO downloads (id, account_id, profile_id, device_id, work_id, copy_id, size, audio, burned,
             file_id, state, asked, ask_size)
         SELECT ?1, account_id, profile_id, ?2, work_id, copy_id, size, audio, burned, file_id, state, 2, ask_size
         FROM downloads WHERE id = ?3",
    )
    .bind(laptops)
    .bind(SAMS_LAPTOP)
    .bind(phones)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.downloads.resume().await.unwrap();
    let (phones, laptops) = (phones.to_string(), laptops.to_string());
    s.until(&phones, "ready").await;
    let list = s.until(&laptops, "ready").await;
    assert_eq!((size_of(&list, &laptops), size_of(&list, &phones)), ("1080p".into(), "original".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_never_takes_the_hevc_made_for_another_whatever_the_copy_is_now() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let phones = s.ask_size("original").await;
    s.until(&phones, "ready").await;
    // The copy's file is H.264 since, which the laptop plays: but there's
    // one file of each kind, and the phone has still to collect this one.
    film_becomes_h264(&s).await;
    assert_eq!(offered(&s, "sam", SAMS_LAPTOP).await.1, WITH_ORIGINAL);
    assert_eq!(s.ask_size_for(SAMS_LAPTOP, "original").await["size"], "1080p");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_never_joins_the_hevc_whose_turn_has_come_whatever_the_copy_is_now() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    download_left(&s, 1, "original", "queued").await;
    // Its video looked at and its subtitles being read, it isn't converting yet.
    s.execute("UPDATE download_files SET video = 'hevc10' WHERE state = 'queued'").await;
    film_becomes_h264(&s).await;
    assert_eq!(s.ask_size_for(SAMS_LAPTOP, "original").await["size"], "1080p");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_waiting_for_room_is_joined_by_a_device_that_plays_what_the_copy_is_now() {
    let s = server().await;
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    s.downloads.set_disk_space(low_disk::disk(2, 1_000));
    let phones = s.ask_size("original").await;
    assert!(low_disk::waits(&s, &phones).await);
    film_becomes_h264(&s).await;
    assert_eq!(s.ask_size_for(SAMS_LAPTOP, "original").await["size"], "original");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_made_again_for_a_device_thats_back_is_one_it_plays() {
    let s = server().await;
    s.device("sam", SAMS_LAPTOP, "Mac, Safari").await;
    let laptops = s.ask_size_for(SAMS_LAPTOP, "original").await["id"].as_str().unwrap().to_owned();
    s.until(&laptops, "ready").await;
    // Not collected for a week: its file went.
    s.clock.advance(Duration::from_secs(8 * 86_400));
    s.downloads.clear_up().await.unwrap();
    assert_eq!(s.state_of(&s.list("sam").await, &laptops), "waiting");
    // Its copy's file is HEVC now, made for the phone.
    film_becomes_hevc(&s).await;
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    let phones = s.ask_size("original").await;
    s.until(&phones, "ready").await;
    s.check_in("sam", SAMS_LAPTOP).await;
    let list = s.until(&laptops, "ready").await;
    assert_eq!((size_of(&list, &laptops), size_of(&list, &phones)), ("1080p".into(), "original".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_device_plays_is_known_names_alone_and_shown_nowhere() {
    let s = server().await;
    let uri = format!("/api/v1/devices/{SAMS_PHONE}");
    for decodes in [json!(["vvc"]), json!(["hevc", "hevc", "hevc10"]), json!("hevc"), json!([1])] {
        let body = json!({ "name": "iPhone, Safari", "keeps_downloads": true, "decodes": decodes });
        let answer = s.send("sam", Method::PUT, &uri, Some(body), None).await;
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST, "{decodes}");
    }
    says(&s, SAMS_PHONE, &PLAYS_HEVC).await;
    for uri in ["/api/v1/devices".to_owned(), uri] {
        let answer = json(s.send("sam", Method::GET, &uri, None, None).await).await;
        assert!(!answer.to_string().contains("hevc"), "{answer}");
    }

    // The offer goes to those that may download there: not another account's…
    film_becomes_hevc(&s).await;
    assert_eq!(offered(&s, "alex", SAMS_PHONE).await, (StatusCode::NOT_FOUND, vec![]));
    // …nor one of its own that may not download, or send there.
    s.add_kid().await;
    says(&s, SAMS_LAPTOP, &PLAYS_HEVC).await;
    let limits = limits::Limits { downloads: true, send_downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    assert_eq!(offered(&s, "kid", SAMS_LAPTOP).await.0, StatusCode::FORBIDDEN);
    assert_eq!(offered(&s, "kid", SAMS_PHONE).await.0, StatusCode::OK);
    let limits = limits::Limits { downloads: false, ..limits::Limits::default() };
    s.api.seer().limits().set(SAMS_KID.profile, limits).await.unwrap();
    assert_eq!(offered(&s, "kid", SAMS_PHONE).await.0, StatusCode::NOT_FOUND);
}
