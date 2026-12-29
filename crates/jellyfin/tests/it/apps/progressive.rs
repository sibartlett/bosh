//! The router with the queue stopped. Step the shared file through each
//! state while the HTTP bodies are open. The comparison runs real FFmpeg.

use super::*;

const MINE: &str = "/Moonfin/Transcodes/Mine";
const PLAY: &str = "8dd00a91-7882-4a39-b0f0-70f626b01d31";

async fn get(s: &Server, token: &str, path: &str) -> Response {
    s.send(Method::GET, path, None, &[("X-Emby-Token", token)]).await
}

async fn mine(s: &Server, token: &str) -> Value {
    let response = get(s, token, MINE).await;
    assert_eq!(response.status(), 200);
    json(response).await
}

async fn request(s: &Server, token: &str, device: &str) -> String {
    let item = json(get(s, token, &format!("/Items/{}", s.id())).await).await;
    let source = item["MediaSources"][0]["Id"].as_str().unwrap();
    format!(
        "/Videos/{}/stream?Static=false&DeviceId={device}&MediaSourceId={source}&PlaySessionId={PLAY}&videoCodec=hevc,h264&audioCodec=aac&audioChannels=2&container=mp4&videoBitRate=500000&audioBitRate=64000&maxWidth=640&AudioStreamIndex=1",
        s.id()
    )
}

async fn state(s: &Server, state: &str) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE downloads SET state=?").bind(state).execute(&mut *tx).await.unwrap();
    sqlx::query(
        "UPDATE download_files SET state=?, progress=0.25, started=1794999995000, started_progress=0.01,
      source=(SELECT hex(id) || ':' || size || ':' || IFNULL(modified, '') FROM files), bytes=300000",
    )
    .bind(state)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn ready(s: &Server, encoded: &[u8]) {
    let file: Uuid = sqlx::query_scalar("SELECT id FROM download_files").fetch_one(s.db.read()).await.unwrap();
    let dir = s._dir.path().join("conversions");
    tokio::fs::create_dir_all(&dir).await.unwrap();
    tokio::fs::write(dir.join(format!("{}.mp4", file.simple())), encoded).await.unwrap();
    state(s, "ready").await;
}

async fn released(s: &Server) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM downloads").fetch_one(s.db.read()).await.unwrap() != 0
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn released_presets_and_unsupported_conversions_never_fall_back_to_the_original() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    for (width, video, audio) in [(640, 500, 64), (854, 1000, 96), (1280, 2000, 128), (1920, 4000, 192)] {
        let path = url
            .replace("maxWidth=640", &format!("maxWidth={width}"))
            .replace("videoBitRate=500000", &format!("videoBitRate={video}000"))
            .replace("audioBitRate=64000", &format!("audioBitRate={audio}000"))
            .replace(
                "hevc,h264",
                "av1,hevc,h264&h264-profile=high,main&h264-level=41&h264-videobitdepth=8&h264-rangetype=SDR",
            )
            .replace("&AudioStreamIndex=1", "");
        let response = get(&s, &token, &path).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "video/mp4");
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(!response.headers().contains_key("content-length"));
        let plan: (String, i64) =
            sqlx::query_as("SELECT size,audio FROM downloads").fetch_one(s.db.read()).await.unwrap();
        assert_eq!(plan, (format!("mp4:{width}:{video}:{audio}"), 1));
        drop(response);
        released(&s).await;
    }
    for (from, to) in [
        ("hevc,h264", "hevc,av1"),
        ("aac", "opus"),
        ("mp4", "mkv"),
        ("500000", "100000"),
        ("500000", "500001"),
        ("64000", "193000"),
        ("maxWidth=640", "maxWidth=641"),
        ("maxWidth=640", "maxWidth=1922"),
        ("Channels=2", "Channels=1"),
        ("Index=1", "Index=0"),
        ("Index=1", "Index=bad"),
        ("Index=1", "Index=-1"),
        ("Index=1", "Index=99"),
        ("MediaSourceId=", "MediaSourceId=bad"),
        ("atv-1", "ATV-1"),
        (PLAY, ""),
        ("Static=false", "Static=false&Static=true"),
        ("atv-1", "atv-1&DeviceId=other"),
    ] {
        assert!(get(&s, &token, &url.replace(from, to)).await.status().is_client_error(), "{from} {to}");
    }
    for extra in [
        "h264-videobitdepth=6",
        "h264-profile=baseline",
        "h264-rangetype=HDR10",
        "h264-level=12",
        "maxHeight=100",
        "subtitleStreamIndex=2",
        "maxWidth=320",
        "videoBitRate=0",
    ] {
        assert_eq!(get(&s, &token, &format!("{url}&{extra}")).await.status(), 400, "{extra}");
    }
    assert_eq!(s.web(Method::GET, &url, None).await.status(), 401);
    assert_eq!(s.app(Method::HEAD, &url, None, &token).await.status(), 400);
    assert_eq!(s.send(Method::GET, &url, None, &[("X-Emby-Token", &token), ("range", "bytes=0-")]).await.status(), 400);
    assert_eq!(sessions(&s).await, 0);
}

#[tokio::test]
async fn progress_is_private_even_when_two_devices_reuse_an_id_and_share_the_file() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let peer = json(s.home_assistant_signs_in(PASSWORD).await).await;
    let peer = peer["AccessToken"].as_str().unwrap();
    let other = request(&s, peer, "5f0c2c1e9a7d4b6f").await;
    let first = get(&s, &token, &url).await;
    assert_eq!(first.status(), 200);
    assert_eq!(mine(&s, &token).await, json!([]), "queued");
    assert_eq!(get(&s, &token, &url).await.status(), 400, "duplicate live id");
    assert_eq!(get(&s, peer, &url.replace("atv-1", "5f0c2c1e9a7d4b6f")).await.status(), 404, "wrong source");
    state(&s, "converting").await;
    let progress = json!([{"PlaySessionId":PLAY,"CompletionPercentage":25.0,"PositionTicks":15000000000_i64,
        "RuntimeTicks":60000000000_i64,"StartTime":context::time::rfc3339_ticks(1794999995000)}]);
    assert_eq!(mine(&s, &token).await, progress);
    assert_eq!(mine(&s, peer).await, json!([]));
    assert_eq!(json(get(&s, &token, &format!("{MINE}?DeviceId=other")).await).await, json!([]));
    let second = get(&s, peer, &other).await;
    assert_eq!(second.status(), 200);
    assert_eq!(mine(&s, peer).await, progress);
    drop(first);
    assert_eq!(mine(&s, &token).await, json!([]));
    assert_eq!(mine(&s, peer).await, progress);
    ready(&s, &vec![17; 300_000]).await;
    assert_eq!(mine(&s, peer).await, json!([]), "finished encoding");
    assert_eq!(bytes(second).await, vec![17; 300_000]);
    released(&s).await;
    assert_eq!(bytes(get(&s, &token, &url).await).await, vec![17; 300_000], "retry from cache");
    assert_eq!(sessions(&s).await, 0);
}

#[tokio::test]
async fn unknown_duration_and_failure_do_not_claim_progress_or_success() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration=NULL").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let url = request(&s, &token, "atv-1").await;
    let response = get(&s, &token, &url).await;
    assert_eq!(response.status(), 200);
    state(&s, "converting").await;
    assert_eq!(mine(&s, &token).await, json!([{"PlaySessionId":PLAY}]));
    state(&s, "failed").await;
    assert_eq!(mine(&s, &token).await, json!([]));
    assert!(response.into_body().collect().await.is_err());
    released(&s).await;
}

#[tokio::test]
async fn sign_out_and_access_changes_end_a_body_after_it_has_delivered_bytes() {
    for revoke in ["logout", "library", "device", "downloads", "conversion"] {
        let s = server().await;
        let (token, _) = s.sign_in().await;
        // A main profile always allows every device while downloads are on.
        let profile = sign_apps_in_as_robin(&s).await;
        let url = request(&s, &token, "atv-1").await;
        let response = get(&s, &token, &url).await;
        assert_eq!(response.status(), 200);
        ready(&s, &vec![17; 300_000]).await;
        let mut body = response.into_body();
        assert_eq!(body.frame().await.unwrap().unwrap().into_data().unwrap().len(), 256 * 1024);
        if revoke == "logout" {
            assert_eq!(s.app(Method::POST, "/Sessions/Logout", None, &token).await.status(), 204);
        } else {
            s.limits
                .set(
                    profile,
                    limits::Limits {
                        libraries: (revoke == "library").then(Vec::new),
                        download_devices: (revoke == "device").then(|| vec![Uuid::from_u128(99)]),
                        downloads: revoke != "downloads",
                        conversion: revoke != "conversion",
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }
        assert!(body.collect().await.is_err(), "{revoke}");
        assert!(get(&s, &token, &url).await.status().is_client_error(), "{revoke}");
        released(&s).await;
    }
}

#[tokio::test]
async fn optional_activity_heartbeats_and_a_late_stop_cannot_overwrite_watch_history() {
    let s = server().await;
    s.play_on_the_web(120_000).await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let response = get(&s, &token, &url).await;
    assert_eq!(response.status(), 200);
    let report = json!({"ItemId":s.id(),"PlaySessionId":PLAY,"PositionTicks":5000000000_i64});
    assert_eq!(s.app(Method::POST, "/Sessions/Playing/Progress", Some(report.clone()), &token).await.status(), 204);
    drop(response);
    assert_eq!(s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await.status(), 204);
    let item = json(get(&s, &token, &format!("/Items/{}", s.id())).await).await;
    assert_eq!(item["UserData"]["PlaybackPositionTicks"], 120_000 * TICKS_PER_MS);
}

#[tokio::test]
async fn an_app_only_profile_can_convert_on_just_the_listed_device_until_revoked() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let _ = get(&s, &token, MINE).await;
    let tv: Uuid = sqlx::query_scalar("SELECT id FROM account_devices WHERE app IS NOT NULL")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let peer = json(s.home_assistant_signs_in(PASSWORD).await).await;
    let peer = peer["AccessToken"].as_str().unwrap();
    let profile = sign_apps_in_as_robin(&s).await;
    let limits = |conversion| limits::Limits { download_devices: Some(vec![tv]), conversion, ..Default::default() };
    s.limits.set(profile, limits(true)).await.unwrap();
    let url = request(&s, &token, "atv-1").await;
    let other = request(&s, peer, "5f0c2c1e9a7d4b6f").await;
    assert_eq!(get(&s, peer, &other).await.status(), 404);
    assert_eq!(get(&s, peer, &other.replace("5f0c2c1e9a7d4b6f", "atv-1")).await.status(), 404);
    let response = get(&s, &token, &url).await;
    assert_eq!(response.status(), 200);
    state(&s, "converting").await;
    assert_eq!(mine(&s, &token).await[0]["PlaySessionId"], PLAY);
    s.limits.set(profile, limits(false)).await.unwrap();
    assert_eq!(mine(&s, &token).await, json!([]));
    assert!(response.into_body().collect().await.is_err());
    assert_eq!(get(&s, &token, &url).await.status(), 404);
    assert_eq!(get(&s, &token, &format!("/Items/{}/Download", s.id())).await.status(), 200);
}

#[tokio::test]
async fn rotating_a_bearer_invalidates_a_reader_even_if_the_sign_in_id_survives() {
    let s = server().await;
    let made = json(s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name":"Player"}))).await).await;
    let password = made["password"].as_str().unwrap();
    let first = json(s.home_assistant_signs_in(password).await).await;
    let token = first["AccessToken"].as_str().unwrap();
    let before = s.accounts.jellyfin_token(token).await.unwrap().unwrap();
    let url = request(&s, token, &before.device_id).await;
    let response = get(&s, token, &url).await;
    assert_eq!(response.status(), 200);
    state(&s, "converting").await;
    let second = json(s.home_assistant_signs_in(password).await).await;
    let new = second["AccessToken"].as_str().unwrap();
    assert_eq!(before.id, s.accounts.jellyfin_token(new).await.unwrap().unwrap().id);
    assert_eq!(mine(&s, new).await, json!([]));
    assert_eq!(get(&s, token, MINE).await.status(), 401);
    assert!(response.into_body().collect().await.is_err());
    released(&s).await;
    assert_eq!(get(&s, new, &url).await.status(), 200);
}

#[tokio::test]
async fn a_native_home_preview_with_static_false_is_still_playback() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let preview = url
        .replace(PLAY, "1794999995000123")
        .replace("hevc,h264", "h264")
        .replace("container=mp4", "maxHeight=720&maxVideoBitDepth=8&subtitleMethod=Drop")
        .replace("maxWidth=640", "maxWidth=1280")
        .replace("500000", "4000000")
        .replace("64000", "96000");
    let direct = format!("/Videos/{}/stream?Static=false&container=mp4", s.id());
    for path in [direct, preview] {
        let response = s.send(Method::GET, &path, None, &[("X-Emby-Token", &token), ("range", "bytes=0-9")]).await;
        assert_eq!(response.status(), 206);
        assert_eq!(bytes(response).await, s.bytes[..10]);
    }
    assert_eq!(mine(&s, &token).await, json!([]));
    assert_eq!(sessions(&s).await, 1);
    assert_eq!(get(&s, &token, &url.replace("&container=mp4", "")).await.status(), 400);
}

#[tokio::test]
async fn a_preempted_attempt_cannot_finish_with_replacement_bytes() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let mut body = get(&s, &token, &url).await.into_body();
    ready(&s, &vec![17; 300_000]).await;
    assert!(body.frame().await.unwrap().unwrap().is_data());
    state(&s, "queued").await;
    assert!(body.collect().await.is_err());
    assert_eq!(mine(&s, &token).await, json!([]));
    released(&s).await;
}

#[tokio::test]
async fn a_stalled_queue_breaks_the_body_and_releases_the_request() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let mut body = get(&s, &token, &url).await.into_body();
    tokio::time::pause();
    let mut frame = Box::pin(body.frame());
    assert!(futures_util::poll!(&mut frame).is_pending());
    // Queued behind another, or a slow server's next bytes.
    tokio::time::advance(Duration::from_secs(300)).await;
    assert!(futures_util::poll!(&mut frame).is_pending());
    tokio::time::advance(Duration::from_secs(301)).await;
    assert!(frame.await.unwrap().is_err());
    tokio::time::resume();
    released(&s).await;
}

#[tokio::test]
async fn download_activity_can_precede_the_request_even_if_the_request_fails() {
    let s = server().await;
    s.play_on_the_web(120_000).await;
    let login = json!({"Username":"sam", "Pw":PASSWORD});
    let app = APP.replace("Infuse", "Moonfin for iOS");
    let response = s.send(Method::POST, "/Users/AuthenticateByName", Some(login), &[("authorization", &app)]).await;
    let viewer = json(response).await;
    let token = viewer["AccessToken"].as_str().unwrap();
    let url = request(&s, token, "atv-1").await;
    let mut report =
        json!({"ItemId":s.id(),"PlaySessionId":PLAY,"PositionTicks":5000000000_i64,"PlayMethod":"Transcode"});
    assert_eq!(s.app(Method::POST, "/Sessions/Playing", Some(report.clone()), token).await.status(), 204);
    assert_eq!(get(&s, token, &url.replace("500000", "100000")).await.status(), 400);
    report.as_object_mut().unwrap().remove("PlayMethod");
    assert_eq!(s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), token).await.status(), 204);
    let item = json(get(&s, token, &format!("/Items/{}", s.id())).await).await;
    assert_eq!(item["UserData"]["PlaybackPositionTicks"], 120_000 * TICKS_PER_MS);
}

#[tokio::test]
async fn the_clients_avc_level_ceiling_applies_to_a_cached_file_too() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let url = request(&s, &token, "atv-1").await;
    let first = get(&s, &token, &format!("{url}&h264-level=41")).await;
    let mut encoded = vec![17; 300_000];
    encoded[24..32].copy_from_slice(b"avcC\x01\x64\x00\x2a");
    ready(&s, &encoded).await;
    assert!(first.into_body().collect().await.is_err());
    released(&s).await;
    assert_eq!(bytes(get(&s, &token, &format!("{url}&h264-level=42")).await).await, encoded);
}

#[tokio::test]
async fn the_selected_version_and_absolute_audio_stream_both_reach_the_queue() {
    let s = server_of(VERSIONS).await;
    let (token, _) = s.sign_in().await;
    let mut tx = s.db.write().await.unwrap();
    let probe: String = sqlx::query_scalar("SELECT probe FROM files LIMIT 1").fetch_one(&mut *tx).await.unwrap();
    let mut media: MediaInfo = serde_json::from_str(&probe).unwrap();
    media.streams.push(MediaStream { index: 4, language: Some("fra".into()), ..media.streams[1].clone() });
    sqlx::query("UPDATE files SET probe=?")
        .bind(serde_json::to_string(&media).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let url = request(&s, &token, "atv-1").await;
    let (version, copy) = two_versions(&s, &token).await;
    let first = url.split("MediaSourceId=").nth(1).unwrap().split('&').next().unwrap();
    assert_ne!(version, first);
    assert_eq!(get(&s, &token, &url.replace(&s.id(), &version)).await.status(), 404);
    let url = url.replace(first, &version).replace("Index=1", "Index=4");
    let body = get(&s, &token, &url).await;
    assert_eq!(body.status(), 200);
    let queued: (Uuid, i64) =
        sqlx::query_as("SELECT copy_id,audio FROM downloads").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(queued, (copy, 4));
}
