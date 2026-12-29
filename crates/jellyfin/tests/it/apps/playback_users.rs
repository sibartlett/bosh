use super::*;

#[tokio::test]
async fn playback_user_binding_checks_the_first_query_and_every_posted_id() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    s.limit(&user, limits::Limits::default()).await;
    let other = Uuid::from_u128(42);
    let path = format!("/Items/{}/PlaybackInfo", s.id());
    for method in [Method::GET, Method::POST] {
        for (query, expected) in [
            (format!("UserId={user}&userid=bad"), StatusCode::OK),
            (format!("UserId={other}&userid={user}"), StatusCode::FORBIDDEN),
            (format!("UserId=&userId={other}"), StatusCode::OK),
            (format!("userId=-{user}"), StatusCode::BAD_REQUEST),
            (format!("userId=bad&UserId={user}"), StatusCode::BAD_REQUEST),
        ] {
            let answer = s.app(method.clone(), &format!("{path}?{query}"), None, &token).await;
            assert_eq!(answer.status(), expected, "{query}");
        }
    }
    let own = format!("{path}?UserId={user}");
    for invalid in [json!(""), json!("bad"), json!(7), json!([]), json!(false), json!({})] {
        let body = json!({"uSeRiD":invalid});
        let answer = s.app(Method::POST, &own, Some(body), &token).await;
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
    }
    let conflict = Some(json!({"userId":other}));
    for uri in [&own, &format!("{path}?UserId={}", Uuid::nil())] {
        let answer = s.app(Method::POST, uri, conflict.clone(), &token).await;
        assert!(json(answer).await["PlaySessionId"].is_string());
    }
    let blank = format!("{path}?userId=%20");
    assert_eq!(s.app(Method::POST, &blank, conflict.clone(), &token).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.app(Method::GET, &path, conflict, &token).await.status(), StatusCode::OK);
    assert_eq!(s.app(Method::GET, &format!("/Users/Me?userId={other}"), None, &token).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_refused_play_keeps_the_members_session_and_progress() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let admin = s.accounts.profile_by_id(profile).await.unwrap().unwrap();
    let other = Uuid::from_u128(42);
    s.accounts.add_moved_profile(other, admin.account, "Guest").await.unwrap();
    s.limit(&user, limits::Limits::default()).await;
    let path = format!("/Items/{}/PlaybackInfo", s.id());
    let opened = json(s.app(Method::GET, &path, None, &token).await).await;
    let session = s.playback.live()[0].id;
    let report = json!({"ItemId":s.id(),"PlaySessionId":opened["PlaySessionId"],"PositionTicks":300_000*TICKS_PER_MS});
    let started = s.app(Method::POST, "/Sessions/Playing", Some(report.clone()), &token).await;
    assert_eq!(started.status(), StatusCode::NO_CONTENT);
    let data = format!("/UserItems/{}/UserData", s.id());
    let before = json(s.app(Method::GET, &data, None, &token).await).await;
    let rejected = s.app(Method::POST, &path, Some(json!({"UserId":other})), &token).await;
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    for (query, status) in [(other.to_string(), StatusCode::FORBIDDEN), ("bad".into(), StatusCode::BAD_REQUEST)] {
        let uri = format!("{path}?userId={query}");
        assert_eq!(s.app(Method::GET, &uri, None, &token).await.status(), status);
    }
    assert_eq!(s.playback.live().len(), 1);
    assert_eq!(s.playback.live()[0].id, session);
    assert_eq!(json(s.app(Method::GET, &data, None, &token).await).await, before);
    let stopped = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    assert!(s.playback.live().is_empty());
    assert_eq!(
        json(s.app(Method::GET, &data, None, &token).await).await["PlaybackPositionTicks"],
        300_000 * TICKS_PER_MS
    );
}

#[tokio::test]
async fn an_admin_uses_the_named_profiles_limits_but_keeps_the_play() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let admin = s.accounts.profile_by_id(profile).await.unwrap().unwrap();
    let guest = Uuid::from_u128(42);
    let path = format!("/Items/{}/PlaybackInfo", s.id());
    let target = format!("{path}?userId={guest}");
    assert_eq!(s.app(Method::GET, &target, None, &token).await.status(), StatusCode::NOT_FOUND);
    s.accounts.add_moved_profile(guest, admin.account, "Guest").await.unwrap();
    s.limits.set(guest, limits::Limits { conversion: false, ..Default::default() }).await.unwrap();
    let info = json(s.app(Method::POST, &path, Some(json!({"UserId":guest})), &token).await).await;
    assert_eq!(info["MediaSources"][0]["SupportsTranscoding"], false);
    assert_eq!(info["MediaSources"][0]["SupportsDirectStream"], false);
    let original = &s.playback.live()[0];
    assert_eq!(original.profile, profile);
    s.limits.set(guest, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    for method in [Method::GET, Method::POST] {
        assert_eq!(s.app(method, &target, None, &token).await.status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(s.playback.live()[0].id, original.id);
    let report = json!({"ItemId":s.id(),"PlaySessionId":info["PlaySessionId"],"PositionTicks":330_000*TICKS_PER_MS});
    let stopped = s.app(Method::POST, "/Sessions/Playing/Stopped", Some(report), &token).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    s.limits.set(guest, limits::Limits::default()).await.unwrap();
    for (id, ticks) in [(profile, 330_000 * TICKS_PER_MS), (guest, 0)] {
        let data = format!("/UserItems/{}/UserData?userId={id}", s.id());
        assert_eq!(json(s.app(Method::GET, &data, None, &token).await).await["PlaybackPositionTicks"], ticks);
    }
}
