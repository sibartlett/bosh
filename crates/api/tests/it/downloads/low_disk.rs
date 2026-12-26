//! When a disk counts as low, as Settings → Playback has it
//! (ops.md#disk-space).

use super::*;

/// Changes the playback settings: the answer.
async fn change(s: &Server, body: Value) -> (StatusCode, Value) {
    let answer = s.send("sams-admin", Method::PATCH, "/api/v1/playback/settings", Some(body), None).await;
    (answer.status(), json(answer).await)
}

/// A disk of `total` with `free` left, in GB.
pub(super) fn disk(free: u64, total: u64) -> playback::downloads::DiskSpace {
    Arc::new(move |_: &std::path::Path| Some((free * 1_000_000_000, total * 1_000_000_000)))
}

/// Whether the conversion of `download` is held for room, else made.
pub(super) async fn waits(s: &Server, download: &str) -> bool {
    for _ in 0..2_000 {
        let held: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs j JOIN downloads d ON d.id = ?1
             WHERE j.kind = 'playback.downloads' AND j.running = 0 AND j.not_before > 0",
        )
        .bind(Uuid::parse_str(download).unwrap())
        .fetch_one(s.db.read())
        .await
        .unwrap();
        if held > 0 {
            return true;
        }
        if s.state_of(&s.list("sam").await, download) == "ready" {
            return false;
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
    panic!("neither held nor made");
}

/// One stopped by a disk nearly full is kept as a run, which says by a key
/// what it waits for, not in the server's own words as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversion_stopped_by_a_nearly_full_disk_says_it_waits_for_room() {
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    // The disk fills once the transcoder has been asked for it.
    let asked = s.fake.conversions.clone();
    s.downloads.set_disk_space(Arc::new(move |folder: &std::path::Path| {
        let free = if asked.lock().unwrap().is_empty() { 900 } else { 1 };
        disk(free, 1_000)(folder)
    }));
    let download = s.ask_size("720p").await;
    let run = s.until_runs(&jobs::RunFilter::default(), 1).await.remove(0);
    assert_eq!((run.outcome, run.waiting_for.as_deref()), (jobs::Outcome::Waiting, Some("disk_space")), "{run:?}");
    assert_eq!((run.summary.as_deref(), run.done, run.failed), (Some("Stopped partway"), 0, 0));
    assert_eq!(s.state_of(&s.list("sam").await, &download), "queued");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_download_waits_with_less_free_than_is_set() {
    // 20 GB of 1 TB: past the 5 GB unless set.
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.downloads.set_disk_space(disk(20, 1_000));
    let first = s.ask_size("360p").await;
    assert!(!waits(&s, &first).await);
    let (status, saved) = change(&s, json!({ "low_disk_gb": 30 })).await;
    assert_eq!((status, &saved["low_disk_gb"], &saved["low_disk_percent"]), (StatusCode::OK, &json!(30), &json!(5)));
    let second = s.ask_size("540p").await;
    assert!(waits(&s, &second).await, "20 GB free, under 30");

    // 1 % of it is 10 GB, which is less than the 30.
    let s = server().await;
    s.device("sam", SAMS_PHONE, "iPhone, Safari").await;
    s.downloads.set_disk_space(disk(20, 1_000));
    assert_eq!(change(&s, json!({ "low_disk_gb": 30, "low_disk_percent": 1 })).await.0, StatusCode::OK);
    let made = s.ask_size("360p").await;
    assert!(!waits(&s, &made).await);
}

#[tokio::test]
async fn what_counts_as_low_is_kept_within_bounds_and_goes_back_to_what_it_is_unless_set() {
    let s = server().await;
    let read = async || json(s.send("sams-admin", Method::GET, "/api/v1/playback/settings", None, None).await).await;
    let unset = read().await;
    assert_eq!((&unset["low_disk_gb"], &unset["low_disk_percent"]), (&json!(5), &json!(5)));
    assert_eq!((&unset["low_disk_at_most_gb"], &unset["low_disk_at_most_percent"]), (&json!(1000), &json!(50)));
    for (field, wrong) in [("low_disk_gb", 0), ("low_disk_gb", 1001), ("low_disk_percent", 0), ("low_disk_percent", 51)]
    {
        let (status, refused) = change(&s, json!({ field: wrong })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {wrong}");
        assert!(refused["details"]["fields"][field].is_string(), "{refused}");
    }
    assert_eq!(change(&s, json!({ "low_disk_gb": -1 })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(read().await, unset, "nothing wrong is kept");
    let (_, set) = change(&s, json!({ "low_disk_gb": 100, "low_disk_percent": 10 })).await;
    assert_eq!((&set["low_disk_gb"], &set["low_disk_percent"]), (&json!(100), &json!(10)));
    assert_eq!(playback::Settings::read(&s.db).await.unwrap(), s.playback.settings(), "as saved");
    assert_eq!(change(&s, json!({ "low_disk_gb": null, "low_disk_percent": null })).await.1, unset);
    // An administrator's alone.
    let refused = s.send("sam", Method::PATCH, "/api/v1/playback/settings", Some(json!({ "low_disk_gb": 9 })), None);
    assert_eq!(refused.await.status(), StatusCode::FORBIDDEN);
}
