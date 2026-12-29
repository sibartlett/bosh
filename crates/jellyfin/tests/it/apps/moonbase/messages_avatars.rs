//! Neither a private notification nor a profile picture belongs in a Moonbase feed.
use super::*;

#[tokio::test]
async fn messages_stay_absent_across_profile_changes_and_stream_reconnects() {
    let s = server().await;
    let (owner, user) = s.sign_in().await;
    let (guest, viewer) = guest_sign_in(&s, &user).await;
    let messages = "/Moonfin/Messages";
    assert_eq!(s.send(Method::GET, messages, None, &[]).await.status(), 404);
    for (token, other, id) in [(&owner, &viewer, guest.simple().to_string()), (&viewer, &owner, user)] {
        let mut events = stream(&s, token).await;
        let mut unrelated = stream(&s, other).await;
        for path in [messages, &format!("{messages}?userId={id}"), "/Moonfin/Admin/Messages"] {
            let answer = s.app(Method::GET, path, None, token).await;
            assert_eq!(answer.status(), 404);
            assert!(bytes(answer).await.is_empty());
        }
        let body = json!({"settings":{"global":{"use24HourClock":true},"messages":[{"title":"private"}]}});
        save(&s, token, body).await;
        assert_eq!(event(&mut events).await.unwrap(), EVENT);
        for body in [&mut events, &mut unrelated] {
            assert!(timeout(Duration::from_millis(50), body.frame()).await.is_err());
        }
        drop(events);
        let mut reopened = stream(&s, token).await;
        assert_eq!(s.app(Method::GET, messages, None, token).await.status(), 404);
        assert!(timeout(Duration::from_millis(50), reopened.frame()).await.is_err());
    }
}

#[tokio::test]
async fn a_profile_picture_is_neither_a_public_avatar_nor_writable_by_an_app() {
    let s = server().await;
    let (owner, user) = s.sign_in().await;
    let png = |size| {
        let mut image = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(size, size).write_to(&mut image, image::ImageFormat::Png).unwrap();
        image.into_inner()
    };
    let picture = png(8);
    let put = Request::put(format!("/api/v1/profiles/{user}/picture"))
        .header(header::COOKIE, &s.cookie)
        .header("x-requested-with", "web")
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(picture.clone()))
        .unwrap();
    assert_eq!(s.router.clone().oneshot(put).await.unwrap().status(), 200);
    let (_, viewer) = guest_sign_in(&s, &user).await;
    let path = format!("/Users/{user}/Images/Primary");
    let me = json(s.app(Method::GET, "/Users/Me", None, &owner).await).await;
    let tag = me["PrimaryImageTag"].as_str().unwrap();
    assert_eq!(s.send(Method::GET, &path, None, &[]).await.status(), 404);
    let tagged = s.send(Method::GET, &format!("{path}?tag={tag}"), None, &[]).await;
    assert_eq!(tagged.headers()[header::CACHE_CONTROL], "private, max-age=31536000, immutable");
    assert_eq!(bytes(tagged).await, picture);

    let replacement = bytes::Bytes::from(png(16));
    for token in [None, Some(&owner), Some(&viewer)] {
        let headers = token.map(|token| ("x-emby-token", token.as_str()));
        let pack = "/Moonfin/Avatars";
        assert_eq!(s.send(Method::GET, pack, None, headers.as_slice()).await.status(), 404);
        for id in ["missing", &user, tag] {
            for suffix in ["", "/Thumb", "/Base64"] {
                let uri = format!("{pack}/{id}{suffix}?v=1");
                let answer = s.send(Method::GET, &uri, None, headers.as_slice()).await;
                assert_eq!(answer.status(), 404);
                assert!(!answer.headers().contains_key(header::ETAG));
                assert!(bytes(answer).await.is_empty());
            }
        }
        let mut post = Request::post(&path).header(header::CONTENT_TYPE, "image/png");
        if let Some((name, value)) = headers {
            post = post.header(name, value);
        }
        let request = post.body(Body::from(replacement.clone())).unwrap();
        assert_eq!(s.router.clone().oneshot(request).await.unwrap().status(), 405);
    }
    assert_eq!(bytes(s.app(Method::GET, &path, None, &owner).await).await, picture);
}
