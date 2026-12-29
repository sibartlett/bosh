use super::*;
use crate::swiftfin::{self, hex, hiding, work};

const MINE: &str = "/Moonfin/Transcodes/Mine";

async fn read(s: &Server, token: &str, path: &str) -> Value {
    let answer = s.app(Method::GET, path, None, token).await;
    assert_eq!(answer.status(), 200, "{path}");
    json(answer).await
}

#[tokio::test]
async fn both_reads_require_the_current_sign_in_and_its_own_user() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let similar = format!("/Moonfin/Items/{}/Similar", s.id());
    let paths = [MINE, &similar];
    for path in paths {
        assert_eq!(s.web(Method::GET, path, None).await.status(), 401);
        let wrong = format!("{path}?userId={user}&UserId={}", Uuid::nil());
        assert_eq!(s.app(Method::GET, &wrong, None, &token).await.status(), 404);
    }
    assert_eq!(read(&s, &token, &similar).await, json!({"Items":[],"TotalRecordCount":0}));
    assert_eq!(read(&s, &token, MINE).await, json!([]));
    assert_eq!(s.app(Method::POST, "/Sessions/Logout", None, &token).await.status(), 204);
    for path in paths {
        assert_eq!(s.app(Method::GET, path, None, &token).await.status(), 401);
    }
}

#[tokio::test]
async fn movie_limits_exclusions_and_visibility_apply_before_the_count() {
    // The fixture writes identical bytes. Distinct IDs keep them from being copies of one film.
    let s = server_of(&["Alpha (2024) {tmdb-1}.mp4", "Beta (2024) {tmdb-2}.mp4", "Gamma (2024) {tmdb-3}.mp4"]).await;
    let (token, user) = s.sign_in().await;
    let alpha = work(&s.db, "movie", "Alpha").await;
    let beta = work(&s.db, "movie", "Beta").await;
    let gamma = work(&s.db, "movie", "Gamma").await;
    let group = format!("/Collections?name=Films&ids={alpha},{beta},{gamma}");
    assert_eq!(s.app(Method::POST, &group, None, &token).await.status(), 200);
    let path = format!("/Moonfin/Items/{alpha}/Similar?userId={user}");
    for limit in ["", "&limit=0", "&limit=-1", "&limit=2147483647"] {
        let result = read(&s, &token, &format!("{path}{limit}&Fields=Path,MediaSources")).await;
        assert_eq!(result["TotalRecordCount"], 2);
        let items = result["Items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        for (item, id) in items.iter().zip([beta, gamma]) {
            assert_eq!(item["Id"], hex(id));
            assert_eq!(item["Type"], "Movie");
            assert!(item.get("Path").is_none() && item.get("MediaSources").is_none());
        }
    }
    for invalid in ["limit=no", "limit=2147483648", "excludeItemIds=no"] {
        assert_eq!(s.app(Method::GET, &format!("{path}&{invalid}"), None, &token).await.status(), 400);
    }
    let one = format!("{path}&limit=1");
    assert_eq!(read(&s, &token, &one).await["Items"][0]["Id"], hex(beta));
    let next = read(&s, &token, &format!("{one}&excludeItemIds={beta}")).await;
    assert_eq!(next["TotalRecordCount"], 1);
    assert_eq!(next["Items"][0]["Id"], hex(gamma));

    s.catalog.set_work_labels(beta, &["private".into()]).await.unwrap();
    s.limit(&user, hiding("private")).await;
    assert_eq!(read(&s, &token, &one).await, next);
    s.catalog.set_work_labels(gamma, &["private".into()]).await.unwrap();
    assert_eq!(read(&s, &token, &path).await, json!({"Items":[],"TotalRecordCount":0}));
    for id in [beta, Uuid::nil()] {
        let hidden = format!("/Moonfin/Items/{id}/Similar");
        assert_eq!(s.app(Method::GET, &hidden, None, &token).await.status(), 404);
    }
    s.limit(&user, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await;
    assert_eq!(s.app(Method::GET, &path, None, &token).await.status(), 404);
}

#[tokio::test]
async fn default_and_maximum_are_bounded_by_the_catalog_ranking() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    let mut films = Vec::new();
    for n in 1..=catalog::LIKE_AT_MOST + 2 {
        films.push(swiftfin::film(&s, n.into(), &format!("Film {n}"), 1900 + i64::from(n)).await);
    }
    swiftfin::box_set_of(&s, 1000, &films).await;
    for (limit, count) in [
        ("", 20),
        ("0", 20),
        ("-1", 20),
        ("1", 1),
        ("20", 20),
        ("100", catalog::LIKE_AT_MOST),
        ("200", catalog::LIKE_AT_MOST),
    ] {
        let path = format!("/Moonfin/Items/{}/Similar?limit={limit}&userId={user}", films[0]);
        let result = s.get(&token, &path).await;
        assert_eq!(result["TotalRecordCount"], count);
        assert_eq!(result["Items"].as_array().unwrap().len(), count as usize);
        assert_eq!(result["Items"][0]["Id"], hex(films[1]));
    }
}

#[tokio::test]
async fn a_conversion_for_playback_is_never_a_download() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    let episode = work(&s.db, "episode", "Good News About Hell").await;
    let path = format!("/Items/{episode}/PlaybackInfo?AllowVideoStreamCopy=false");
    let body = json!({"DeviceProfile":{"TranscodingProfiles":[
        {"Protocol":"hls","Type":"Video","Container":"ts","VideoCodec":"h264","AudioCodec":"aac"}
    ]}});
    let info = swiftfin::json(s.send(Method::POST, &path, Some(body), Some(&token)).await).await;
    assert!(info["MediaSources"][0]["TranscodingUrl"].is_string());
    let id = info["PlaySessionId"].as_str().unwrap();
    assert_eq!(s.get(&token, &format!("{MINE}?PlaySessionId={id}&includePlayback=true")).await, json!([]));
}

#[tokio::test]
async fn series_and_their_peers_follow_age_limits() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    let drama = work(&s.db, "show", "Severance").await;
    let cartoon = work(&s.db, "show", "Bluey").await;
    let path = format!("/Moonfin/Items/{cartoon}/Similar");
    let page = s.get(&token, &path).await;
    assert_eq!(page["TotalRecordCount"], 1);
    assert_eq!(page["Items"][0]["Id"], hex(drama));
    assert_eq!(page["Items"][0]["Type"], "Series");
    let season = swiftfin::season(&s.db, drama, 1).await;
    let empty = json!({"Items":[],"TotalRecordCount":0});
    assert_eq!(s.get(&token, &format!("/Moonfin/Items/{season}/Similar")).await, empty);
    swiftfin::limit(&s, &user, limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..Default::default() })
        .await;
    assert_eq!(s.get(&token, &path).await, empty);
    let hidden = format!("/Moonfin/Items/{drama}/Similar");
    assert_eq!(s.send(Method::GET, &hidden, None, Some(&token)).await.status(), 404);
}

#[tokio::test]
async fn an_app_cannot_claim_a_browser_conversion_or_control_jobs() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    assert_eq!(read(&s, &token, MINE).await, json!([]));
    let devices = json(s.web(Method::GET, "/api/v1/devices", None).await).await;
    let device = devices["devices"][0]["id"].as_str().unwrap();
    let ask = |id: &str| json!({"works":[s.work],"device":id,"from":id,"size":"360p"});
    let jobs = "/api/v1/conversions";
    assert_eq!(s.web(Method::POST, jobs, Some(ask(device))).await.status(), 404);

    let browser = Uuid::from_u128(49).to_string();
    let body = json!({"name":"Apple TV","keeps_downloads":true});
    assert_eq!(s.web(Method::PUT, &format!("/api/v1/devices/{browser}"), Some(body)).await.status(), 204);
    let made = s.web(Method::POST, jobs, Some(ask(&browser))).await;
    assert_eq!(made.status(), 201);
    let made = json(made).await;
    let job = made["downloads"][0]["id"].as_str().unwrap();
    assert_eq!(made["downloads"][0]["state"], "queued");
    let path = format!("{MINE}?DeviceId={browser}&PlaySessionId={job}&includePlayback=true");
    let (same_device, _) = s.sign_in().await;
    let other = json(s.home_assistant_signs_in(PASSWORD).await).await;
    let other = other["AccessToken"].as_str().unwrap();
    // The fixture has no worker. Exercise a running conversion of unknown duration and a failure.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = NULL").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE files SET duration = NULL, probe = json_remove(probe, '$.duration_ms')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for state in ["queued", "converting", "failed"] {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE downloads SET state = ?").bind(state).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE download_files SET state = ?, progress = 0.5").bind(state).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        for caller in [token.as_str(), &same_device, other] {
            assert_eq!(read(&s, caller, &path).await, json!([]));
        }
    }
    assert_eq!(s.app(Method::GET, "/Moonfin/Transcodes/Active", None, &token).await.status(), 404);
    let cancel = format!("/Moonfin/Transcodes/Active/{job}");
    assert_eq!(s.app(Method::DELETE, &cancel, None, &token).await.status(), 404);
    s.limit(&user, limits::Limits { downloads: false, libraries: Some(vec![]), ..Default::default() }).await;
    assert_eq!(read(&s, &token, &path).await, json!([]));
}
