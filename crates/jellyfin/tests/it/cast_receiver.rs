//! The Jellyfin-compatible API as a Google Cast receiver uses it: a web
//! page on another origin, whose browser asks first (a preflight) for what
//! carries a header of the app's, and hands the page only what the answer
//! lets another origin read. The calls are those of Jellyfin's own receiver
//! (`jellyfin-chromecast`), and the default receiver's of an address alone.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::shapes;
use crate::swiftfin::{PASSWORD, Server, TICKS_PER_MS, bytes, hex, json, server, work};

const ORIGIN: &str = "https://receiver.example";
const RECEIVER: &str =
    r#"MediaBrowser Client="Chromecast", Device="Living Room TV", DeviceId="TGl2aW5nIFJvb20gVFY", Version="3.0.0""#;

/// The names in a header that lists some, in lowercase.
fn listed(headers: &HeaderMap, name: header::HeaderName) -> Vec<String> {
    let value = headers.get(name).map(|v| v.to_str().unwrap()).unwrap_or_default();
    value.split(',').map(|name| name.trim().to_ascii_lowercase()).collect()
}

impl Server {
    async fn answer(&self, method: Method, uri: &str, headers: &[(&str, &str)], body: Body) -> Response {
        self.answer_from(Some(ORIGIN), method, uri, headers, body).await
    }

    /// As [`Server::answer`], asked from `origin`, or naming none.
    pub(crate) async fn answer_from(
        &self,
        origin: Option<&str>,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        body: Body,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in origin.iter().map(|origin| ("origin", *origin)).chain(headers.iter().copied()) {
            request = request.header(name, value);
        }
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// What a browser is answered when it asks whether a page may send
    /// `method` with the headers named.
    async fn preflight(&self, method: &Method, uri: &str, headers: &str) -> Response {
        let asked = [("access-control-request-method", method.as_str()), ("access-control-request-headers", headers)];
        self.answer(Method::OPTIONS, uri, &asked, Body::empty()).await
    }

    /// A page's request as its browser makes it: asked first, without the
    /// token, where a header needs it, then sent; both answers must let any
    /// origin read them, and never with its cookies.
    async fn page(&self, method: Method, uri: &str, headers: &[(&str, &str)], body: Option<Value>) -> Response {
        let mut headers = headers.to_vec();
        if body.is_some() {
            headers.push(("content-type", "application/json"));
        }
        if !headers.is_empty() {
            let names: Vec<&str> = headers.iter().map(|(name, _)| *name).collect();
            let asked = self.preflight(&method, uri, &names.join(",")).await;
            assert_eq!(asked.status(), StatusCode::NO_CONTENT, "asking for {method} {uri}");
            any_origin_reads(uri, asked.headers());
            let allowed = listed(asked.headers(), header::ACCESS_CONTROL_ALLOW_HEADERS);
            assert!(names.iter().all(|name| allowed.iter().any(|a| a == name)), "{names:?} of {allowed:?}");
            let methods = listed(asked.headers(), header::ACCESS_CONTROL_ALLOW_METHODS);
            assert!(methods.contains(&method.as_str().to_ascii_lowercase()), "{method} of {methods:?}");
            assert!(bytes(asked).await.is_empty());
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let answer = self.answer(method, uri, &headers, body).await;
        any_origin_reads(uri, answer.headers());
        let exposed = listed(answer.headers(), header::ACCESS_CONTROL_EXPOSE_HEADERS);
        assert_eq!(exposed, ["content-length", "content-range", "accept-ranges"], "{uri}");
        answer
    }
}

pub(crate) fn any_origin_reads(uri: &str, headers: &HeaderMap) {
    assert_eq!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), "*", "{uri}");
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS), "{uri}");
}

pub(crate) fn closed_to_others(uri: &str, headers: &HeaderMap) {
    let opened = headers.keys().find(|name| name.as_str().starts_with("access-control-"));
    assert!(opened.is_none(), "{uri}: {opened:?}");
}

async fn text(response: Response) -> String {
    String::from_utf8(bytes(response).await).unwrap()
}

/// The receiver's device profile, cut to what these files need: HLS of
/// MPEG-TS with WebVTT beside it, as a device that takes no MP4 file.
pub(crate) fn profile() -> Value {
    json!({
        "MaxStreamingBitrate": 120_000_000,
        "DirectPlayProfiles": [{ "Type": "Video", "Container": "webm", "VideoCodec": "vp8,vp9", "AudioCodec": "vorbis,opus" }],
        "TranscodingProfiles": [{
            "Type": "Video", "Protocol": "hls", "Container": "ts", "Context": "Streaming",
            "VideoCodec": "h264", "AudioCodec": "aac", "MaxAudioChannels": "2",
            "MinSegments": 1, "BreakOnNonKeyFrames": false
        }],
        "SubtitleProfiles": [{ "Format": "vtt", "Method": "External" }]
    })
}

#[tokio::test]
async fn a_receiver_plays_an_episode_from_another_origin() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let authorization = format!(r#"{RECEIVER}, Token="{token}""#);
    let signed_in = [("authorization", authorization.as_str())];

    // The sender's app is told which receiver to open.
    let me = json(s.page(Method::GET, "/Users/Me", &signed_in, None).await).await;
    shapes::check("UserConfiguration", &me["Configuration"]);
    assert_eq!(me["Configuration"]["CastReceiverId"], "F007D354");
    let info = json(s.page(Method::GET, "/System/Info", &signed_in, None).await).await;
    let receivers = info["CastReceiverApplications"].as_array().unwrap();
    receivers.iter().for_each(|receiver| shapes::check("CastReceiverApplication", receiver));
    assert_eq!(receivers, &[json!({ "Id": "F007D354", "Name": "Stable" })]);

    // The receiver says what it can do with the app's token: what the app
    // itself said, and its name, stay.
    let said = "SELECT capabilities FROM jellyfin_tokens";
    let before: Option<String> = sqlx::query_scalar(said).fetch_one(s.db.read()).await.unwrap();
    assert!(before.as_ref().unwrap().contains("DisplayContent"), "the app's own");
    let capabilities = json!({ "PlayableMediaTypes": ["Audio", "Video"], "SupportsMediaControl": true });
    let taken = s.page(Method::POST, "/Sessions/Capabilities/Full", &signed_in, Some(capabilities)).await;
    assert_eq!(taken.status(), StatusCode::NO_CONTENT);
    let after: Option<String> = sqlx::query_scalar(said).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(after, before);
    // Asked by the token alone, which names no one.
    let sessions = s.page(Method::GET, "/Sessions?DeviceId=atv-1", &[("x-emby-token", &token)], None).await;
    assert_eq!(json(sessions).await[0]["DeviceName"], "Apple TV", "not the receiver's");

    // It measures its bitrate, opens the episode and asks how to
    // play it, with the English subtitles.
    let test = s.page(Method::GET, "/Playback/BitrateTest?size=500000", &signed_in, None).await;
    assert_eq!(test.headers()["content-length"], "500000");
    let item = json(s.page(Method::GET, &format!("/Items/{}", hex(first)), &signed_in, None).await).await;
    let ask = json!({
        "DeviceProfile": profile(), "MaxStreamingBitrate": 120_000_000, "StartTimeTicks": 0,
        "MediaSourceId": item["MediaSources"][0]["Id"], "AudioStreamIndex": 1, "SubtitleStreamIndex": 2,
    });
    let uri = format!("/Items/{}/PlaybackInfo", hex(first));
    let info = s.page(Method::POST, &uri, &signed_in, Some(ask)).await;
    assert_eq!(info.status(), StatusCode::OK);
    let info = json(info).await;
    shapes::check("PlaybackInfoResponse", &info);
    let (source, play) = (&info["MediaSources"][0], &info["PlaySessionId"]);

    // Its stream, by its addresses alone: the player asks the playlists
    // and the segment without a token, and a part of one with a range.
    assert_eq!(source["TranscodingContainer"], "ts");
    let master = source["TranscodingUrl"].as_str().unwrap();
    let at = &master[..=master.rfind('/').unwrap()];
    let list = text(s.page(Method::GET, master, &[], None).await).await;
    let index = list.lines().find(|line| !line.starts_with('#')).unwrap();
    let list = text(s.page(Method::GET, &format!("{at}{index}"), &[], None).await).await;
    let segment = format!("{at}{}", list.lines().find(|line| !line.starts_with('#')).unwrap());
    for headers in [&[][..], &[("range", "bytes=0-3")]] {
        let sent = s.page(Method::GET, &segment, headers, None).await;
        assert_eq!(sent.status(), StatusCode::OK, "{segment}");
        assert_eq!(text(sent).await, "segment 0.ts");
    }
    let streams = source["MediaStreams"].as_array().unwrap();
    let subtitles = streams.iter().find(|stream| stream["Index"] == 2).unwrap()["DeliveryUrl"].as_str().unwrap();
    assert!(text(s.page(Method::GET, subtitles, &[], None).await).await.starts_with("WEBVTT"));

    let shifted = format!("{subtitles}?startPositionTicks=15000000");
    let text = text(s.page(Method::GET, &shifted, &[], None).await).await;
    assert!(!text.contains("Hello") && text.contains("00:00:00.500") && text.contains("Goodbye"), "{text}");

    // It reports as it plays, keeps the stream alive while paused, stops,
    // and ends its stream.
    let report = |ms: i64| {
        json!({
            "ItemId": hex(first), "MediaSourceId": source["Id"], "PlaySessionId": play,
            "PositionTicks": ms * TICKS_PER_MS, "IsPaused": false, "PlayMethod": "Transcode", "CanSeek": true
        })
    };
    let play = play.as_str().unwrap();
    let (ping, end) = (
        format!("/Sessions/Playing/Ping?playSessionId={play}"),
        format!("/Videos/ActiveEncodings?deviceId=TGl2aW5nIFJvb20gVFY&playSessionId={play}"),
    );
    for (method, uri, body) in [
        (Method::POST, "/Sessions/Playing", Some(report(0))),
        (Method::POST, "/Sessions/Playing/Progress", Some(report(300_000))),
        (Method::POST, &ping, None),
        (Method::POST, "/Sessions/Playing/Stopped", Some(report(600_000))),
        (Method::DELETE, &end, None),
    ] {
        let taken = s.page(method, uri, &signed_in, body).await;
        assert_eq!(taken.status(), StatusCode::NO_CONTENT, "{uri}");
    }
    let item = json(s.page(Method::GET, &format!("/Items/{}", hex(first)), &signed_in, None).await).await;
    assert_eq!(item["UserData"]["PlaybackPositionTicks"], 600_000 * TICKS_PER_MS);
}

/// A receiver heard from before its app is, as after a restart: what it
/// plays goes by the name the app signed in with.
#[tokio::test]
async fn a_receiver_heard_first_leaves_the_apps_name() {
    let s = server().await;
    let app = r#"MediaBrowser Client="Streamyfin", Device="Pixel", DeviceId="phone-1", Version="1.0""#;
    let body = json!({ "Username": "sam", "Pw": PASSWORD }).to_string();
    let named = [("authorization", app), ("content-type", "application/json")];
    let signed_in = s.answer(Method::POST, "/Users/AuthenticateByName", &named, Body::from(body)).await;
    let token = json(signed_in).await["AccessToken"].as_str().unwrap().to_owned();
    let receiver = format!(r#"{RECEIVER}, Token="{token}""#);
    let said = json!({ "PlayableMediaTypes": ["Video"], "SupportsMediaControl": true });
    s.page(Method::POST, "/Sessions/Capabilities/Full", &[("authorization", &receiver)], Some(said)).await;
    let kept: Option<String> =
        sqlx::query_scalar("SELECT capabilities FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(kept, None, "what the receiver can do isn't the app's");
    let sessions = json(s.page(Method::GET, "/Sessions", &[("x-emby-token", &token)], None).await).await;
    let own = &sessions.as_array().unwrap()[0];
    assert_eq!((&own["DeviceName"], &own["Client"]), (&json!("Pixel"), &json!("Streamyfin")), "{sessions}");
}

#[tokio::test]
async fn files_pictures_and_refusals_are_read_from_another_origin() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let emby = [("x-emby-token", token.as_str())];

    // A file played as it is, by parts: the page reads how long it is.
    let info = s.page(Method::POST, &format!("/Items/{}/PlaybackInfo", hex(first)), &emby, Some(json!({}))).await;
    let info = json(info).await;
    let (source, play) = (info["MediaSources"][0]["Id"].as_str().unwrap(), info["PlaySessionId"].as_str().unwrap());
    let file = format!("/Videos/{}/stream?Static=true&MediaSourceId={source}&PlaySessionId={play}", hex(first));
    let part = s.page(Method::GET, &file, &[("range", "Bytes=0-99")], None).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()["content-range"], "bytes 0-99/10000");
    assert_eq!(bytes(part).await, s.bytes[..100]);
    for method in [Method::GET, Method::HEAD] {
        let past = s.page(method, &file, &[("range", "bytes=20000-")], None).await;
        assert_eq!(past.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(past.headers()["content-range"], "bytes */10000");
        assert_eq!(past.headers()["content-length"], "0");
        assert_eq!(past.headers()["accept-ranges"], "bytes");
        assert_eq!(past.headers()["content-type"], "video/mp4");
        assert!(bytes(past).await.is_empty());
    }
    assert_eq!(s.page(Method::HEAD, &file, &[], None).await.status(), StatusCode::OK);

    let item = json(s.page(Method::GET, &format!("/Users/{user}/Items/{}", hex(first)), &emby, None).await).await;
    let tag = item["ImageTags"]["Primary"].as_str().unwrap();
    let picture = s.page(Method::GET, &format!("/Items/{}/Images/Primary/0?tag={tag}", hex(first)), &[], None).await;
    assert_eq!(picture.status(), StatusCode::OK);
    // By a name, refused or not (`page` checks who may read the answer).
    for name in ["Persons/Adam%20Scott", "Persons/Nobody", "Genres/Drama", "Studios/None"] {
        let picture = s.page(Method::GET, &format!("/{name}/Images/Primary"), &emby, None).await;
        assert_eq!(picture.status(), StatusCode::NOT_FOUND, "{name}: no photo of them here");
    }

    // What's refused says so to the page, rather than failing unread.
    let anonymous = s.page(Method::GET, "/Users/Me", &[], None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let unknown = s.page(Method::GET, "/Items/nothing/here/at/all", &emby, None).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    // A path the web client has pages at too: asked first by its header.
    let playlist = s.page(Method::GET, "/Playlists/nothing/Items", &emby, None).await;
    assert_eq!(playlist.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_page_may_send_only_an_apps_headers() {
    let s = server().await;
    let asked = "X-Emby-Device-Id,x-forwarded-for,range,cookie,accept,x-requested-with";
    let asked = s.preflight(&Method::GET, "/Users/Me", asked).await;
    assert_eq!(asked.status(), StatusCode::NO_CONTENT);
    assert_eq!(listed(asked.headers(), header::ACCESS_CONTROL_ALLOW_HEADERS), ["x-emby-device-id", "range", "accept"]);
    // Not a browser asking first: a request like any other.
    let plain = s.answer(Method::OPTIONS, "/Users/Me", &[], Body::empty()).await;
    assert_eq!(plain.status(), StatusCode::METHOD_NOT_ALLOWED);
}

/// The server's own API and pages, and signing in to this one, answer no
/// other origin, whatever a page asks with.
#[tokio::test]
async fn the_servers_own_api_and_signing_in_stay_closed_to_other_origins() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let app = format!(r#"{RECEIVER}, Token="{token}""#);
    for (method, uri) in [
        (Method::GET, "/api/v1/server"),
        (Method::GET, "/api/v1/auth/session"),
        (Method::POST, "/api/v1/play"),
        (Method::GET, "/API/v1/server"),
        (Method::GET, "/"),
        (Method::GET, "/health/ready"),
        (Method::POST, "/Users/AuthenticateByName"),
        (Method::POST, "/users/authenticatebyname/"),
        (Method::POST, "/Users/Password"),
        (Method::POST, "/Users/00000000000000000000000000000000/Password"),
        (Method::POST, "/Users/AuthenticateWithQuickConnect"),
        (Method::POST, "/QuickConnect/Initiate"),
        (Method::GET, "/QuickConnect/Connect?Secret=x"),
        (Method::GET, "/QuickConnect/Enabled"),
    ] {
        let asked = s.preflight(&method, uri, "authorization,content-type,x-emby-token").await;
        closed_to_others(uri, asked.headers());
        for headers in [&[][..], &[("authorization", app.as_str()), ("cookie", "bosh_session=x")]] {
            let answer = s.answer(method.clone(), uri, headers, Body::empty()).await;
            closed_to_others(uri, answer.headers());
        }
    }
    // The web client's pages under names both have, too.
    for uri in ["/playlists", "/libraries/abc", "/search"] {
        let asked = s.preflight(&Method::GET, uri, "content-type,x-requested-with").await;
        closed_to_others(uri, asked.headers());
        let bearer = [("authorization", "Bearer x")];
        closed_to_others(uri, s.answer(Method::GET, uri, &bearer, Body::empty()).await.headers());
    }
}

#[tokio::test]
async fn a_retry_can_override_the_source_tracks_and_delivery_in_the_body() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let item = hex(work(&s.db, "episode", "Good News About Hell").await);
    let path = format!("/Items/{item}/PlaybackInfo");
    let source = s.get(&token, &path).await["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
    let direct = json!({"DirectPlayProfiles": [{"Type": "Video", "Container": "mp4"}]});
    let body = json!({"DeviceProfile": direct, "MediaSourceId": source});
    let answer = json(s.send(Method::POST, &path, Some(body), Some(&token)).await).await;
    assert_eq!(answer["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(answer["MediaSources"][0]["SupportsTranscoding"], false);

    let mut device = profile();
    device["DirectPlayProfiles"] = direct["DirectPlayProfiles"].clone();
    device["TranscodingProfiles"][0]["Container"] = json!("mp4");
    let body = json!({
        "DeviceProfile": device, "MediaSourceId": "f".repeat(32),
        "SubtitleStreamIndex": -1, "EnableDirectPlay": true
    });
    let retry = format!("{path}?MediaSourceId={source}&SubtitleStreamIndex=2&EnableDirectPlay=false");
    let answer = json(s.send(Method::POST, &retry, Some(body.clone()), Some(&token)).await).await;
    let selected = &answer["MediaSources"][0];
    assert_eq!(selected["Id"], source);
    assert_eq!(selected["DefaultSubtitleStreamIndex"], 2);
    assert_eq!(selected["SupportsDirectPlay"], false);
    assert_eq!(selected["TranscodingContainer"], "mp4");
    let master = selected["TranscodingUrl"].as_str().unwrap();

    let missing = json(s.send(Method::POST, &path, Some(body), Some(&token)).await).await;
    assert_eq!(missing["ErrorCode"], "NoCompatibleStream");
    assert_eq!(missing["MediaSources"], json!([]));
    assert!(missing.get("PlaySessionId").is_none());
    assert_eq!(s.send(Method::GET, master, None, None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn stopping_an_encoding_requires_both_ids_in_the_query() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let path = "/Videos/ActiveEncodings";
    assert_eq!(s.send(Method::DELETE, path, None, None).await.status(), StatusCode::UNAUTHORIZED);
    for query in ["", "deviceId=d", "playSessionId=p", "DeviceId=&PlaySessionId=p", "DeviceId=d&PlaySessionId=%20"] {
        let uri = format!("{path}?{query}");
        assert_eq!(s.send(Method::DELETE, &uri, None, Some(&token)).await.status(), StatusCode::BAD_REQUEST);
    }
    for _ in 0..2 {
        let uri = format!("{path}?DeviceId=d&playSessionId=missing");
        assert_eq!(s.send(Method::DELETE, &uri, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    }
}

fn cancel(device: &str, info: &Value) -> String {
    assert!(info["ErrorCode"].is_null(), "PlaybackInfo failed: {}", info["ErrorCode"]);
    let play = info["PlaySessionId"].as_str().unwrap();
    format!("/Videos/ActiveEncodings?deviceId={device}&playSessionId={play}")
}

#[tokio::test]
async fn only_the_player_that_asked_for_the_stream_can_cancel_it() {
    let s = server().await;
    // Both players convert video at once, even on a host whose default allows only one.
    s.playback.change_settings(|settings| settings.video_conversions = Some(2)).await.unwrap();
    let (token, _) = s.sign_in().await;
    // Another sign-in on the same device and profile.
    let (other, _) = s.sign_in().await;
    let item = hex(work(&s.db, "episode", "Good News About Hell").await);
    let path = format!("/Items/{item}/PlaybackInfo");
    let ask = json!({
        "DeviceProfile": profile(), "AllowVideoStreamCopy": false, "StartTimeTicks": 600_000 * TICKS_PER_MS
    });
    let first = json(s.send(Method::POST, &path, Some(ask.clone()), Some(&token)).await).await;
    let second = json(s.send(Method::POST, &path, Some(ask.clone()), Some(&other)).await).await;
    let get = async |info: &Value| {
        let url = info["MediaSources"][0]["TranscodingUrl"].as_str().unwrap();
        s.send(Method::GET, url, None, None).await.status()
    };
    let delete = async |who: &str, uri: &str| {
        assert_eq!(s.send(Method::DELETE, uri, None, Some(who)).await.status(), StatusCode::NO_CONTENT);
    };
    let end = cancel("atv-1", &first);
    delete(&other, &end).await;
    delete(&token, &cancel("wrong", &first)).await;
    delete(&token, &cancel("atv-1", &second)).await;
    assert_eq!(s.playback.sessions(), 2);
    assert_eq!(get(&first).await, StatusCode::OK);
    assert_eq!(get(&second).await, StatusCode::OK);
    let running = s.transcoder.running.lock().unwrap().clone();
    assert_eq!(running.len(), 2);

    delete(&token, &end).await;
    assert_eq!(*s.transcoder.running.lock().unwrap(), running[1..]);
    assert_eq!(s.playback.sessions(), 1);
    assert_eq!(get(&first).await, StatusCode::NOT_FOUND);
    assert_eq!(get(&second).await, StatusCode::OK);
    s.playback.tick().await;
    let data = async || s.get(&token, &format!("/UserItems/{item}/UserData")).await;
    let canceled = data().await;
    assert_eq!(canceled["PlayCount"], 0);
    assert_eq!(canceled["PlaybackPositionTicks"], 0);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(rows, 0);

    // A retry and a late report still name the first play, even after a replacement.
    let next = json(s.send(Method::POST, &path, Some(ask), Some(&token)).await).await;
    delete(&token, &end).await;
    let report =
        json!({"ItemId": item, "PlaySessionId": first["PlaySessionId"], "PositionTicks": 120_000 * TICKS_PER_MS});
    s.send(Method::POST, "/Sessions/Playing/Progress", Some(report), Some(&token)).await;
    assert_eq!(data().await["PlaybackPositionTicks"], 120_000 * TICKS_PER_MS);
    assert_eq!(get(&next).await, StatusCode::OK);
    assert_eq!(get(&second).await, StatusCode::OK);

    // Hold the stop between ending the session and saving the position.
    // A DELETE in that window must leave the pending write intact.
    let start = json!({"ItemId": item, "PlaySessionId": next["PlaySessionId"]});
    s.send(Method::POST, "/Sessions/Playing", Some(start.clone()), Some(&token)).await;
    let mut stop = start;
    stop["PositionTicks"] = json!(240_000 * TICKS_PER_MS);
    let mut changes = s.playback.changes();
    let writing = s.db.write().await.unwrap();
    let during_stop = async {
        assert!(matches!(changes.recv().await.unwrap(), playback::LiveChange::Ended { .. }));
        delete(&token, &cancel("atv-1", &next)).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while *s.transcoder.running.lock().unwrap() != running[1..] {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the worker stops while the database is busy");
        drop(writing);
    };
    let (_, stopped) =
        tokio::join!(during_stop, s.send(Method::POST, "/Sessions/Playing/Stopped", Some(stop), Some(&token)));
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    assert_eq!(data().await["PlaybackPositionTicks"], 240_000 * TICKS_PER_MS);
    assert_eq!(*s.transcoder.running.lock().unwrap(), running[1..]);
    assert_eq!(get(&second).await, StatusCode::OK);
}

#[tokio::test]
async fn a_receiver_cancels_its_own_stream_and_leaves_direct_play_alone() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let item = hex(work(&s.db, "episode", "Good News About Hell").await);
    let path = format!("/Items/{item}/PlaybackInfo");
    let receiver = format!(r#"{RECEIVER}, Token="{token}""#);
    let signed_in = [("authorization", receiver.as_str())];
    let info = json(s.page(Method::POST, &path, &signed_in, Some(json!({"DeviceProfile": profile()}))).await).await;
    let end = cancel("TGl2aW5nIFJvb20gVFY", &info);
    for uri in [cancel("atv-1", &info), end.clone()] {
        assert_eq!(s.send(Method::DELETE, &uri, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
        assert_eq!(s.transcoder.running.lock().unwrap().len(), 1);
    }
    assert_eq!(s.page(Method::DELETE, &end, &signed_in, None).await.status(), StatusCode::NO_CONTENT);
    assert!(s.transcoder.running.lock().unwrap().is_empty());
    let direct = s.get(&token, &path).await;
    assert_eq!(direct["MediaSources"][0]["SupportsDirectPlay"], true);
    let before = s.playback.live()[0].id;
    s.send(Method::DELETE, &cancel("atv-1", &direct), None, Some(&token)).await;
    assert_eq!(s.playback.live()[0].id, before);
}
