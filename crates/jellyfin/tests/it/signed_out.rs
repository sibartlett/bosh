//! What a device plays ends when its sign-in does (accounts.md#what-ends-with-a-sign-in):
//! a film sent as a file, a channel's raw stream, and both in a browser
//! and in a Jellyfin app, however the sign-in ends: signed out, replaced by
//! another in its browser, ended in Sessions or Apps and devices, signed
//! out everywhere, a new password, its account disabled or deleted, its
//! profile deleted. What others play goes on, and so does what a sign-in
//! only renewed or moved to another profile plays.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use accounts::household::AccountChange;
use accounts::{Accounts, SessionViewer};
use api::{Api, SessionAuth};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SystemRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, SecretKey};
use live::tuning::{Timings, Tuning};
use live::{Live, ProviderChange};
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::live_tv::feed;
use crate::swiftfin::json;

const PASSWORD: &str = "correct horse battery";
const NEW_PASSWORD: &str = "another horse battery";
/// Far more than is read of it here before an end reaches its stream, at
/// [`Playing::stops_short`]'s pace.
const FILM_BYTES: u64 = 256 * 1024 * 1024;
/// How long an end may take to reach a stream before a test gives up.
const AT_MOST: Duration = Duration::from_secs(5);

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    router: Router,
    db: db::Db,
    accounts: Accounts,
    playback: playback::Playback,
    tuning: Tuning,
    film: Uuid,
    /// Sam's cookie: the owner's.
    sam: String,
    /// Robin's, a member's.
    robin: String,
    /// Robin's account.
    account: Uuid,
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let list = format!(
        "#EXTM3U\n#EXTINF:-1 tvg-id=\"news\",News 24\n{base}/s/1.ts\n#EXTINF:-1 tvg-id=\"kids\",Kids TV\n{base}/s/2.ts\n"
    );
    let feeds =
        Router::new().route("/list.m3u", get(move || std::future::ready(list.clone()))).route("/s/{name}", get(feed));
    tokio::spawn(async move { axum::serve(listener, feeds).await });

    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_800_000_000)), Arc::new(SystemRandom));
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));

    // A provider of one connection.
    let live = Live::with(context.clone(), db.clone(), connections.clone(), None, Vec::new());
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let roles = [integrations::Role::LiveProvider];
    let provider = connections.store().create(m3u.as_ref(), "IPTV", &roles, settings).await.unwrap();
    connections.open(provider.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(provider.id).await.unwrap();
    live.change_provider(provider.id, ProviderChange { connection_limit: Some(1), ..ProviderChange::default() })
        .await
        .unwrap();
    let timings = Timings {
        tune_wait: Duration::from_secs(3),
        first_bytes: Duration::from_secs(3),
        sweep_every: Duration::from_secs(3600),
        retry_every: Duration::from_secs(3600),
        ..Timings::default()
    };
    let tuning = Tuning::new(live.clone(), dir.path().join("cache/live"), None, timings);

    // A film any player plays as it is.
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    std::fs::File::create(media.path().join("Heat (1995).mp4")).unwrap().set_len(FILM_BYTES).unwrap();
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = library.locations[0].id;
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone()).scan(location, || false).await.unwrap();
    let stream = |index, kind, codec: &str| MediaStream { index, kind, codec: codec.into(), ..MediaStream::default() };
    let info = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(6_000_000),
        streams: vec![
            MediaStream { width: Some(1280), height: Some(720), ..stream(0, StreamKind::Video, "h264") },
            MediaStream { channels: Some(2), ..stream(1, StreamKind::Audio, "aac") },
        ],
        ..MediaInfo::default()
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let film: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();

    let accounts = Accounts::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback.clone())
    .with_live(live)
    .with_tuning(tuning.clone());
    let jellyfin = jellyfin::Jellyfin::new(
        context.clone(),
        accounts.clone(),
        catalog,
        playback.clone(),
        None,
        limits::Seer::new(limits::ProfileLimits::new(context, db.clone()), Arc::new(accounts.clone())),
        &[5; 32],
        api.server_language(),
    )
    .with_live(tuning.clone());
    tokio::spawn(api.clone().end_with_sign_ins());
    let api = api.with_front(Arc::new(move |router| jellyfin.in_front_of(router)));

    let mut s = Server {
        _dir: dir,
        _media: media,
        router: api.router(),
        db,
        accounts,
        playback,
        tuning,
        film,
        sam: String::new(),
        robin: String::new(),
        account: Uuid::nil(),
    };
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "sam", "password": PASSWORD });
    s.sam = cookie(&s.web(Method::POST, "/api/v1/auth/setup", None, Some(body)).await);
    let account = json!({ "name": "robin", "password": PASSWORD });
    let made = s.web(Method::POST, "/api/v1/accounts", Some(&s.sam), Some(account)).await;
    assert_eq!(made.status(), StatusCode::CREATED);
    s.account = json(made).await["id"].as_str().unwrap().parse().unwrap();
    // Their own already, not one an administrator set.
    s.sql("UPDATE accounts SET password_change_needed = 0").await;
    s.robin = s.browser("robin").await;
    s
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// What a player plays, its first bytes read already.
struct Playing(Body);

impl Playing {
    async fn next(&mut self) -> Option<Result<Bytes, axum::Error>> {
        let next = tokio::time::timeout(AT_MOST, self.0.frame()).await;
        let next = next.unwrap_or_else(|_| panic!("nothing came, and it didn't end"));
        next.map(|frame| frame.map(|f| f.into_data().unwrap_or_default()))
    }

    /// It ends within [`AT_MOST`] for a stream with no end of its own.
    async fn ends(mut self) -> bool {
        tokio::time::timeout(AT_MOST, async { while let Some(Ok(_)) = self.next().await {} }).await.is_ok()
    }

    /// It stops before its whole file came, to a player that reads no faster
    /// than one does: at full speed it could be sent whole before its end is
    /// seen to.
    async fn stops_short(mut self) -> bool {
        loop {
            match self.next().await {
                Some(Ok(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
                Some(Err(_)) => return true,
                None => return false,
            }
        }
    }

    async fn goes_on(&mut self) -> bool {
        matches!(self.next().await, Some(Ok(_)))
    }
}

impl Server {
    async fn sql(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn send(&self, method: Method, uri: &str, headers: &[(&str, &str)], body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// The web client's call, signed in with `cookie`.
    async fn web(&self, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
        let mut headers = vec![("x-requested-with", "web")];
        headers.extend(cookie.map(|c| ("cookie", c)));
        self.send(method, uri, &headers, body).await
    }

    /// The app on `device`'s call, signed in with `token`.
    async fn app(&self, device: &str, token: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let token = if token.is_empty() { String::new() } else { format!(r#", Token="{token}""#) };
        let app = format!(
            r#"MediaBrowser Client="Jellyfin Web", Device="{device}", DeviceId="{device}", Version="10.11.0"{token}"#
        );
        self.send(method, uri, &[("authorization", &app)], body).await
    }

    /// `name` signs in in another browser: its cookie.
    async fn browser(&self, name: &str) -> String {
        let body = json!({ "name": name, "password": PASSWORD });
        let answer = self.web(Method::POST, "/api/v1/auth/sign-in", None, Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        cookie(&answer)
    }

    async fn viewer(&self, cookie: &str) -> SessionViewer {
        let token = cookie.split_once('=').unwrap().1;
        self.accounts.session(token).await.unwrap().unwrap()
    }

    /// The app on `device` signs in as Robin with `password`: its token.
    async fn app_signs_in(&self, device: &str, password: &str) -> String {
        let body = json!({ "Username": "robin", "Pw": password });
        let answer = self.app(device, "", Method::POST, "/Users/AuthenticateByName", Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        json(answer).await["AccessToken"].as_str().unwrap().to_owned()
    }

    async fn reads(&self, uri: &str) -> Playing {
        let answer = self.send(Method::GET, uri, &[], None).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        let mut playing = Playing(answer.into_body());
        assert!(playing.goes_on().await);
        playing
    }

    async fn channel(&self, name: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM live_channels WHERE name = ?1")
            .bind(name)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    fn plays_on(device: u128) -> Value {
        json!({
            "device": Uuid::from_u128(device),
            "profile": {
                "containers": ["mp4", "ts"], "video": [{ "codec": "h264" }], "audio_decode": ["aac"],
                "hls": { "segments": ["ts", "fmp4"], "variants": true }, "seamless_switch": false,
            }
        })
    }

    /// The browser signed in with `cookie` watches `channel` on `device`.
    async fn watches(&self, cookie: &str, channel: &str, device: u128) -> Playing {
        let uri = format!("/api/v1/live/channels/{}/watch", self.channel(channel).await);
        let answer = self.web(Method::POST, &uri, Some(cookie), Some(Self::plays_on(device))).await;
        assert_eq!(answer.status(), StatusCode::CREATED);
        let watching = json(answer).await;
        assert_eq!(watching["delivery"], "ts");
        self.reads(watching["stream"].as_str().unwrap()).await
    }

    /// The browser signed in with `cookie` plays the film on `device`.
    async fn plays(&self, cookie: &str, device: u128) -> Playing {
        let mut body = Self::plays_on(device);
        body["work"] = self.film.to_string().into();
        let answer = self.web(Method::POST, "/api/v1/play", Some(cookie), Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        self.reads(json(answer).await["url"].as_str().unwrap()).await
    }

    /// The app signed in with `token` plays the item, a film or a channel.
    async fn app_plays(&self, device: &str, token: &str, item: Uuid) -> Playing {
        let item = item.simple();
        let profile = json!({
            "DirectPlayProfiles": [
                { "Container": "mp4,ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac" }
            ],
            "TranscodingProfiles": [], "CodecProfiles": []
        });
        let body = json!({ "DeviceProfile": profile, "AutoOpenLiveStream": true, "IsPlayback": true });
        let uri = format!("/Items/{item}/PlaybackInfo?AutoOpenLiveStream=true&IsPlayback=true");
        let answer = self.app(device, token, Method::POST, &uri, Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let info = json(answer).await;
        let source = &info["MediaSources"][0];
        let uri = match source["LiveStreamId"].as_str() {
            Some(live) => format!("/Videos/{item}/stream.ts?Static=true&LiveStreamId={live}&api_key={token}"),
            None => format!(
                "/Videos/{item}/stream.mp4?Static=true&MediaSourceId={}&PlaySessionId={}&api_key={token}",
                source["Id"].as_str().unwrap(),
                info["PlaySessionId"].as_str().unwrap()
            ),
        };
        self.reads(&uri).await
    }

    /// What's counted as playing now, and the provider's connection let go
    /// once no one watches.
    async fn left(&self, plays: usize, watching: usize) {
        assert_eq!(self.playback.sessions(), plays);
        assert_eq!(self.tuning.activity_profiles().len(), watching);
        if watching == 0 {
            // The one connection is free for another channel at once.
            self.watches(&self.sam, "Kids TV", 90).await;
        }
    }
}

/// How a browser's sign-in ends.
#[derive(Debug, Clone, Copy)]
enum Ends {
    SignsOut,
    /// Someone else signs in in its browser.
    Replaced,
    EndedInSessions,
    SignedOutEverywhere,
    NewPassword,
    PasswordSet,
    Disabled,
    Deleted,
    ProfileDeleted,
}

#[tokio::test]
async fn what_a_browser_plays_ends_with_its_sign_in() {
    use Ends::*;
    for way in [
        SignsOut,
        Replaced,
        EndedInSessions,
        SignedOutEverywhere,
        NewPassword,
        PasswordSet,
        Disabled,
        Deleted,
        ProfileDeleted,
    ] {
        let s = server().await;
        let (sam, robin) = (s.viewer(&s.sam).await, s.viewer(&s.robin).await);
        // Another of the account's browsers, the one that ends it from there.
        let other = s.browser("robin").await;
        let elsewhere = s.viewer(&other).await;
        if matches!(way, ProfileDeleted) {
            let kid = s.accounts.add_profile(&robin, s.account, "Kid").await.unwrap().id;
            s.accounts.switch_profile(&robin, kid, None).await.unwrap();
        }
        let mut channel = s.watches(&s.robin, "News 24", 1).await;
        let mut film = s.plays(&s.robin, 2).await;
        let mut sams = s.plays(&s.sam, 3).await;
        assert!(channel.goes_on().await && film.goes_on().await);
        match way {
            SignsOut => {
                let out = s.web(Method::POST, "/api/v1/auth/sign-out", Some(&s.robin), None).await;
                assert_eq!(out.status(), StatusCode::NO_CONTENT);
            }
            Replaced => {
                let body = json!({ "name": "sam", "password": PASSWORD });
                let signed_in = s.web(Method::POST, "/api/v1/auth/sign-in", Some(&s.robin), Some(body)).await;
                assert_eq!(signed_in.status(), StatusCode::OK);
            }
            EndedInSessions => s.accounts.end_session(&elsewhere, s.account, robin.session).await.unwrap(),
            SignedOutEverywhere => s.accounts.sign_out_everywhere(&elsewhere, s.account).await.unwrap(),
            NewPassword => {
                let body = json!({ "current": PASSWORD, "new": NEW_PASSWORD, "sign_out_elsewhere": true });
                let changed = s.web(Method::POST, "/api/v1/account/password", Some(&other), Some(body)).await;
                assert_eq!(changed.status(), StatusCode::NO_CONTENT);
            }
            PasswordSet => s.accounts.set_password(&sam, s.account, NEW_PASSWORD).await.unwrap(),
            Disabled => {
                let change = AccountChange { disabled: Some(true), ..AccountChange::default() };
                s.accounts.change_account(&sam, s.account, change).await.unwrap();
            }
            Deleted => s.accounts.delete_account(&sam, s.account).await.unwrap(),
            ProfileDeleted => {
                let kid = s.viewer(&s.robin).await.profile;
                s.accounts.delete_profile(&elsewhere, kid).await.unwrap();
            }
        }
        assert!(channel.ends().await, "{way:?}: the channel ends");
        assert!(film.stops_short().await, "{way:?}: the film stops");
        assert!(sams.goes_on().await, "{way:?}: what someone else plays goes on");
        s.left(1, 0).await;
    }
}

/// How an app's sign-in ends.
#[derive(Debug, Clone, Copy)]
enum AppEnds {
    SignsOut,
    EndedInApps,
    AppPasswordEnded,
    SignedOutEverywhere,
    Disabled,
    Deleted,
}

#[tokio::test]
async fn what_an_app_plays_ends_with_its_sign_in() {
    use AppEnds::*;
    let ways = [SignsOut, EndedInApps, AppPasswordEnded, SignedOutEverywhere, Disabled, Deleted];
    // One at a time: what a device plays gives way to its next.
    for (way, live) in ways.into_iter().flat_map(|way| [(way, true), (way, false)]) {
        let s = server().await;
        let (sam, robin) = (s.viewer(&s.sam).await, s.viewer(&s.robin).await);
        let made = s.accounts.make_app_password(&robin, "TV").await.unwrap();
        let token = s.app_signs_in("tv", made.password.expose()).await;
        let phone = s.app_signs_in("phone", PASSWORD).await;
        let mut playing = if live {
            s.app_plays("tv", &token, s.channel("News 24").await).await
        } else {
            s.reads(&format!("/Items/{}/Download?api_key={token}", s.film.simple())).await
        };
        // Another of Robin's apps, and Sam's browser on the same channel.
        let mut phones = s.app_plays("phone", &phone, s.film).await;
        let mut sams = s.watches(&s.sam, "News 24", 3).await;
        assert!(playing.goes_on().await);
        match way {
            SignsOut => {
                let out = s.app("tv", &token, Method::POST, "/Sessions/Logout", None).await;
                assert_eq!(out.status(), StatusCode::NO_CONTENT);
            }
            EndedInApps => {
                let apps = s.accounts.apps(&robin).await.unwrap().jellyfin;
                let tv = apps.iter().find(|app| app.device == "tv").unwrap().id;
                s.accounts.end_jellyfin_app(&robin, tv).await.unwrap();
            }
            AppPasswordEnded => {
                let id = s.accounts.apps(&robin).await.unwrap().app_passwords[0].id;
                s.accounts.end_app_password(&robin, id).await.unwrap();
            }
            SignedOutEverywhere => s.accounts.sign_out_everywhere(&robin, s.account).await.unwrap(),
            Disabled => {
                let change = AccountChange { disabled: Some(true), ..AccountChange::default() };
                s.accounts.change_account(&sam, s.account, change).await.unwrap();
            }
            Deleted => s.accounts.delete_account(&sam, s.account).await.unwrap(),
        }
        if live {
            assert!(playing.ends().await, "{way:?}: the channel ends");
        } else {
            assert!(playing.stops_short().await, "{way:?}: the download stops");
        }
        assert!(sams.goes_on().await, "{way:?}: someone else on the channel watches on");
        if matches!(way, SignsOut | EndedInApps | AppPasswordEnded) {
            assert!(phones.goes_on().await, "{way:?}: the account's other app plays on");
            s.left(1, 1).await;
        } else {
            assert!(phones.stops_short().await, "{way:?}: every app of the account's stops");
            s.left(0, 1).await;
        }
    }
}

#[tokio::test]
async fn a_sign_in_that_goes_on_plays_on() {
    let s = server().await;
    let robin = s.viewer(&s.robin).await;
    let kid = s.accounts.add_profile(&robin, s.account, "Kid").await.unwrap().id;
    let mut film = s.plays(&s.robin, 1).await;
    let mut channel = s.watches(&s.robin, "News 24", 2).await;

    // Another profile chosen, and the browser signed in to again.
    s.accounts.switch_profile(&robin, kid, None).await.unwrap();
    let again = s.browser("robin").await;
    // The rest signed out from the browser itself.
    let robin = s.viewer(&s.robin).await;
    s.accounts.switch_profile(&robin, robin_main(&s).await, None).await.unwrap();
    let robin = s.viewer(&s.robin).await;
    let others = s.plays(&again, 3).await;
    s.accounts.sign_out_everywhere(&robin, s.account).await.unwrap();
    assert!(others.stops_short().await, "the other browser's stops");
    assert!(film.goes_on().await && channel.goes_on().await, "its own plays on");
    s.left(1, 1).await;
}

async fn robin_main(s: &Server) -> Uuid {
    sqlx::query_scalar("SELECT id FROM profiles WHERE account_id = ?1 AND main = 1")
        .bind(s.account)
        .fetch_one(s.db.read())
        .await
        .unwrap()
}

/// An app that signs in again with its app password (as some do at each
/// start) goes on with its sign-in, by a new token: what it plays goes on,
/// until that sign-in ends.
#[tokio::test]
async fn an_app_that_signs_in_again_plays_on() {
    let s = server().await;
    let robin = s.viewer(&s.robin).await;
    let made = s.accounts.make_app_password(&robin, "TV").await.unwrap();
    let password = made.password.expose();
    let first = s.app_signs_in("tv", password).await;
    let mut channel = s.app_plays("tv", &first, s.channel("News 24").await).await;
    let others = {
        let phone = s.app_signs_in("phone", PASSWORD).await;
        let playing = s.app_plays("phone", &phone, s.film).await;
        (phone, playing)
    };
    // Twice.
    s.app_signs_in("tv", password).await;
    let last = s.app_signs_in("tv", password).await;
    // One that ends for good after them, so the check for it is one that
    // saw the new token.
    s.app("phone", &others.0, Method::POST, "/Sessions/Logout", None).await;
    assert!(others.1.stops_short().await);
    assert!(channel.goes_on().await, "its channel plays on");
    s.app("tv", &last, Method::POST, "/Sessions/Logout", None).await;
    assert!(channel.ends().await, "it ends with its sign-in");
    s.left(0, 0).await;
}
