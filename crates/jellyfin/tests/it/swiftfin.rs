//! Shows as Swiftfin browses and plays them (jellyfin.md#shows), its calls
//! replayed as it makes them: a TV library's shows, a show's seasons and a
//! season's episodes, an episode's pictures, playing it and its place in
//! Continue Watching, Next up, marking it played, Latest grouped by show,
//! and a limited profile kept from a show its limits hide; a library's
//! filters, sorts, people, similar titles and search; the user's password,
//! picture and languages; and playing as its player does: the bitrate test
//! it makes first, subtitles of the file's and beside it (shown from the
//! file, beside the stream, or drawn in, by its two players' profiles), and
//! the intro and credits it skips.
//!
//! As of Swiftfin's `main` (its `SeasonLibrary`, `EpisodeLibrary`,
//! `NextUpLibrary`, `ResumeItemsLibrary`, `LatestInLibrary`,
//! `ItemLibrary` and `EpisodeMediaPlayerQueue`), with Jellyfin's SDK's
//! names for the parameters.

#![allow(clippy::unwrap_used)]

use crate::shapes;
use crate::transcoder;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::Api;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Registry, Role, SecretKey};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeSeason, FakeShow, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{AudioCodec, AudioMode, MediaInfo, MediaStream, StreamKind, VideoMode};
use uuid::Uuid;

pub(crate) const PASSWORD: &str = "correct horse battery";
const KEY: &str = "0123456789abcdef0123456789abcdef";
const APP: &str = r#"MediaBrowser Client="Swiftfin tvOS", Device="Apple TV", DeviceId="atv-1", Version="1.3.0""#;
/// Each episode's length.
const DURATION_MS: i64 = 1_500_000;
pub(crate) const TICKS_PER_MS: i64 = 10_000;
/// The fields Swiftfin asks for on posters (`PosterSubtitleField.itemFields`).
const FIELDS: &str = "MediaStreams,Genres,Studios";
/// What Swiftfin says it can do, as query parameters, repeated.
const CAPABILITIES: &str = "/Sessions/Capabilities?playableMediaTypes=Video&supportedCommands=DisplayContent\
    &supportedCommands=Play&supportedCommands=PlayMediaSource&supportedCommands=PlayState\
    &supportedCommands=SetAudioStreamIndex&supportedCommands=SetSubtitleStreamIndex&supportsMediaControl=true";
/// The files: two episodes of Severance, a file of its third and fourth,
/// a special, and Bluey's first episode.
const FILES: &[&str] = &[
    "Severance (2022)/Season 01/Severance S01E01.mp4",
    "Severance (2022)/Season 01/Severance S01E02.mp4",
    "Severance (2022)/Season 01/Severance S01E03-E04.mp4",
    "Severance (2022)/Specials/Severance S00E01.mp4",
    "Bluey (2018)/Season 01/Bluey S01E01.mp4",
];
/// The subtitle file beside the first episode.
const SIDECAR: &str = "Severance (2022)/Season 01/Severance S01E01.fr.srt";

pub(crate) struct Server {
    pub(crate) _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    _tmdb: FakeTmdb,
    pub(crate) clock: Arc<ManualClock>,
    pub(crate) router: Router,
    pub(crate) db: db::Db,
    pub(crate) library: Uuid,
    pub(crate) bytes: Vec<u8>,
    pub(crate) transcoder: transcoder::Fake,
    pub(crate) catalog: catalog::Catalog,
    pub(crate) playback: playback::Playback,
    /// Pictures put in the blob store, by what they are.
    still: Vec<u8>,
    logo: Vec<u8>,
    pub(crate) limits: limits::ProfileLimits,
    /// The blob store the server serves from.
    pub(crate) blobs: metadata::Blobs,
}

/// Severance, rated TV-MA: a special, five episodes in its first season
/// (its fifth not in the library) and one in its second, yet to air (the
/// clock's today is 2026-11-18).
fn severance() -> FakeShow {
    FakeShow {
        status: "Returning Series",
        rating: "TV-MA",
        genres: &["Drama", "Comedy"],
        cast: &[(1001, "Adam Scott", "Mark Scout"), (1002, "Britt Lower", "Helly R.")],
        creators: &[(1003, "Dan Erickson")],
        seasons: vec![
            FakeSeason { number: 0, episodes: vec![FakeEpisode::new(1, "Main Title", "2022-02-01")] },
            FakeSeason {
                number: 1,
                episodes: vec![
                    FakeEpisode::new(1, "Good News About Hell", "2022-02-18"),
                    FakeEpisode::new(2, "Half Loop", "2022-02-18"),
                    FakeEpisode::new(3, "In Perpetuity", "2022-02-25"),
                    FakeEpisode::new(4, "The You You Are", "2022-03-04"),
                    FakeEpisode::new(5, "The Grim Barbarity", "2022-03-11"),
                ],
            },
            FakeSeason { number: 2, episodes: vec![FakeEpisode::new(1, "Hello, Ms. Cobel", "2027-01-17")] },
        ],
        ..FakeShow::new(95396, "Severance", "2022-02-18")
    }
}

/// Bluey, rated TV-Y: its first two episodes, its second not here.
fn bluey() -> FakeShow {
    FakeShow {
        rating: "TV-Y",
        genres: &["Animation", "Comedy"],
        cast: &[(1004, "Dave McCormack", "Bandit")],
        seasons: vec![FakeSeason {
            number: 1,
            episodes: vec![
                FakeEpisode::new(1, "Magic Xylophone", "2018-10-01"),
                FakeEpisode::new(2, "Hospital", "2018-10-01"),
            ],
        }],
        ..FakeShow::new(82728, "Bluey", "2018-10-01")
    }
}

/// A PNG's start, `width` by `height`, and a byte to tell it apart.
fn png(width: u32, height: u32, mark: u8) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, mark]);
    png
}

/// A real JPEG of `width` by `height`, for pictures that are resized.
pub(crate) fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&picture).unwrap();
    out
}

/// A real PNG of `width` by `height`, see-through on its left half, as a
/// logo is.
fn logo_png(width: u32, height: u32) -> Vec<u8> {
    use image::ImageEncoder;
    let picture = image::RgbaImage::from_fn(width, height, |x, _| {
        image::Rgba([240, 240, 240, if x < width / 2 { 0 } else { 255 }])
    });
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(picture.as_raw(), width, height, image::ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// Makes `bytes` `work`'s chosen picture of `kind`.
pub(crate) async fn choose(db: &db::Db, blobs: &metadata::Blobs, work: Uuid, kind: &str, bytes: Vec<u8>, id: u128) {
    let hash = blobs.put(bytes).await.unwrap();
    let mut tx = db.write().await.unwrap();
    sqlx::query("UPDATE artwork SET chosen = 0 WHERE work_id = ?1 AND kind = ?2")
        .bind(work)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
         VALUES (?1, ?2, ?3, 'local', ?4, 100, 100, 1)",
    )
    .bind(Uuid::from_u128(id))
    .bind(work)
    .bind(kind)
    .bind(format!("blob:{hash}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A server with one account and a TV library of the files, scanned,
/// probed and matched on a stand-in for TMDB, with pictures for
/// Severance, its first season and its first episode.
pub(crate) async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let tmdb = FakeTmdb::start(KEY, Vec::new()).await;
    tmdb.add_show(severance());
    tmdb.add_show(bluey());
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(Tmdb::at(tmdb.api()))).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let provider = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(provider.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let code = accounts.setup_code().await.unwrap().unwrap();
    accounts.setup(&code, "sam", PASSWORD, None, &device).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..10_000u32).map(|n| (n % 251) as u8).collect();
    for name in FILES {
        let file = media.path().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        let file = std::fs::File::options().write(true).open(&file).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
    // French subtitles beside the first episode.
    std::fs::write(media.path().join(SIDECAR), "1\n00:00:00,000 --> 00:00:01,000\nBonjour\n").unwrap();
    let added = catalog
        .add_library(NewLibrary {
            name: "TV Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = added.locations[0].id;
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone()).scan(location, || false).await.unwrap();
    let probe = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(DURATION_MS),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                language: Some("eng".into()),
                ..MediaStream::default()
            },
            // English subtitles as text, French as pictures.
            MediaStream {
                index: 2,
                kind: StreamKind::Subtitle,
                codec: "subrip".into(),
                language: Some("eng".into()),
                text_based: Some(true),
                ..MediaStream::default()
            },
            MediaStream {
                index: 3,
                kind: StreamKind::Subtitle,
                codec: "hdmv_pgs_subtitle".into(),
                language: Some("fre".into()),
                text_based: Some(false),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    };
    let files = catalog.files_to_probe(location, 1, None, 10).await.unwrap();
    assert_eq!(files.len(), FILES.len());
    for file in files {
        let probed = Probed {
            probe: serde_json::to_string(&probe).unwrap(),
            version: 1,
            media: playback::probe::summary(&probe),
        };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    catalog.recount_copy_durations(None).await.unwrap();
    let matched = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone())
        .match_library(added.library.id, || false)
        .await
        .unwrap();
    assert_eq!(matched.matched, 2, "{matched:?}");

    // Pictures: Severance's poster, backdrop, logo and thumb, its first
    // season's poster and its first episode's still.
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let (still, logo) = (png(1920, 1080, 6), png(800, 310, 3));
    let severance = work(&db, "show", "Severance").await;
    let season = season(&db, severance, 1).await;
    let first = work(&db, "episode", "Good News About Hell").await;
    let pictures = [
        (severance, "poster", png(1000, 1500, 1)),
        (severance, "backdrop", png(1920, 1080, 2)),
        (severance, "logo", logo.clone()),
        (severance, "thumb", png(1920, 1080, 4)),
        (season, "poster", png(1000, 1500, 5)),
        (first, "thumb", still.clone()),
    ];
    for (n, (work, kind, bytes)) in pictures.into_iter().enumerate() {
        let hash = blobs.put(bytes).await.unwrap();
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE artwork SET chosen = 0 WHERE work_id = ?1 AND kind = ?2")
            .bind(work)
            .bind(kind)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
             VALUES (?1, ?2, ?3, 'local', ?4, 100, 100, 1)",
        )
        .bind(Uuid::from_u128(0xa000 + n as u128))
        .bind(work)
        .bind(kind)
        .bind(format!("blob:{hash}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let fake = transcoder::Fake::default();
    let address = fake.clone().serve().await;
    let url = url::Url::parse(&format!("http://{address}/")).unwrap();
    let transcoders =
        playback::Transcoders::fixed(playback::Transcoder::connect(url, transcoder::TOKEN).await.unwrap());
    let previews = playback::Previews::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        transcoders.clone(),
        dir.path().join("generated"),
    );
    let playback =
        playback::Playback::new(context.clone(), db.clone(), catalog.clone(), connections.clone(), transcoders);
    playback.set_previews(previews);
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(api::SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback.clone());
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog.clone(),
        playback.clone(),
        Some(blobs.clone()),
        limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone())),
        &[5; 32],
        api.server_language(),
    )
    .with_targets(api.targets().clone());
    let api = api.with_front(Arc::new(move |router| jellyfin.in_front_of(router)));
    Server {
        _dir: dir,
        _media: media,
        _tmdb: tmdb,
        clock,
        router: api.router(),
        db,
        library: added.library.id,
        bytes,
        transcoder: fake,
        catalog,
        playback,
        still,
        logo,
        limits: profile_limits,
        blobs,
    }
}

pub(crate) async fn work(db: &db::Db, kind: &str, title: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM works WHERE kind = ?1 AND title = ?2")
        .bind(kind)
        .bind(title)
        .fetch_one(db.read())
        .await
        .unwrap()
}

pub(crate) async fn season(db: &db::Db, show: Uuid, number: i64) -> Uuid {
    sqlx::query_scalar("SELECT id FROM works WHERE kind = 'season' AND parent_id = ?1 AND \"index\" = ?2")
        .bind(show)
        .bind(number)
        .fetch_one(db.read())
        .await
        .unwrap()
}

/// Whether Sam has watched `work`, as the catalog keeps it.
async fn watched(db: &db::Db, work: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT watched FROM work_states WHERE work_id = ?1")
        .bind(work)
        .fetch_optional(db.read())
        .await
        .unwrap()
        .unwrap_or(false)
}

pub(crate) fn hex(id: Uuid) -> String {
    id.simple().to_string()
}

pub(crate) async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

pub(crate) async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

impl Server {
    pub(crate) async fn send(&self, method: Method, uri: &str, body: Option<Value>, token: Option<&str>) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            request = request.header("authorization", format!(r#"{APP}, Token="{token}""#));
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

    /// A GET that must answer 200 with JSON.
    pub(crate) async fn get(&self, token: &str, uri: &str) -> Value {
        let answer = self.send(Method::GET, uri, None, Some(token)).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        json(answer).await
    }

    /// A list's items, each checked against Jellyfin's model.
    pub(crate) async fn items(&self, token: &str, uri: &str) -> Vec<Value> {
        let answer = self.get(token, uri).await;
        shapes::check("BaseItemDtoQueryResult", &answer);
        let items = answer["Items"].as_array().unwrap().clone();
        for item in &items {
            check_item(item);
        }
        items
    }

    /// Signs in: the token, and the user's id.
    pub(crate) async fn sign_in(&self) -> (String, String) {
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let answer = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Users/AuthenticateByName")
                    .header("authorization", APP)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json(answer).await;
        let token = answer["AccessToken"].as_str().unwrap().to_owned();
        // What it can do, said as it starts, as query parameters.
        let said = self.send(Method::POST, CAPABILITIES, None, Some(&token)).await;
        assert_eq!(said.status(), StatusCode::NO_CONTENT);
        (token, answer["User"]["Id"].as_str().unwrap().to_owned())
    }

    /// Plays `episode` as Swiftfin does, and stops at `at_ms`.
    pub(crate) async fn play(&self, token: &str, user: &str, episode: Uuid, at_ms: i64) {
        let uri = format!("/Items/{}/PlaybackInfo?UserId={user}", hex(episode));
        let info = self.send(Method::POST, &uri, Some(json!({})), Some(token)).await;
        assert_eq!(info.status(), StatusCode::OK);
        let info = json(info).await;
        shapes::check("PlaybackInfoResponse", &info);
        let source = &info["MediaSources"][0];
        assert_eq!(source["SupportsDirectPlay"], true);
        let (source, play) = (source["Id"].as_str().unwrap(), info["PlaySessionId"].as_str().unwrap().to_owned());
        let stream = format!("/Videos/{}/stream?Static=true&MediaSourceId={source}&PlaySessionId={play}", hex(episode));
        let stream = self.send(Method::GET, &stream, None, None).await;
        assert_eq!(stream.status(), StatusCode::OK);
        assert_eq!(bytes(stream).await, self.bytes);
        let report = |ms: i64| json!({ "ItemId": hex(episode), "PlaySessionId": play, "PositionTicks": ms * TICKS_PER_MS, "IsPaused": false });
        for (path, at) in
            [("/Sessions/Playing", 0), ("/Sessions/Playing/Progress", at_ms / 2), ("/Sessions/Playing/Stopped", at_ms)]
        {
            let reported = self.send(Method::POST, path, Some(report(at)), Some(token)).await;
            assert_eq!(reported.status(), StatusCode::NO_CONTENT, "{path}");
            self.clock.advance(Duration::from_secs(10));
        }
    }
}

/// An item, checked against Jellyfin's model, its watch state too.
pub(crate) fn check_item(item: &Value) {
    shapes::check("BaseItemDto", item);
    if let Some(data) = item.get("UserData") {
        shapes::check("UserItemDataDto", data);
    }
}

pub(crate) fn names(items: &[Value]) -> Vec<&str> {
    items.iter().map(|i| i["Name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn swiftfin_browses_a_show_to_its_episodes_and_plays_one() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let season_1 = season(&s.db, severance, 1).await;
    let specials = season(&s.db, severance, 0).await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let second = work(&s.db, "episode", "Half Loop").await;
    let third = work(&s.db, "episode", "In Perpetuity").await;

    // The library, as a view of TV shows.
    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    assert_eq!(views.len(), 1);
    assert_eq!(views[0]["CollectionType"], "tvshows");
    assert_eq!(views[0]["Id"], hex(s.library));

    // Its shows, as `ItemLibrary` lists them: not recursive, by name.
    let uri = format!(
        "/Items?enableUserData=true&fields={FIELDS}&includeItemTypes=Series&recursive=false&parentId={}\
         &sortBy=Name&sortOrder=Ascending&startIndex=0&limit=100&userId={user}",
        hex(s.library)
    );
    let shows = s.items(&token, &uri).await;
    assert_eq!(names(&shows), ["Bluey", "Severance"]);
    let show = &shows[1];
    assert_eq!(show["Type"], "Series");
    assert_eq!(show["IsFolder"], true);
    assert_eq!(show["Status"], "Continuing");
    assert_eq!(show["ChildCount"], 2, "its first season and specials, here");
    assert_eq!(show["UserData"]["UnplayedItemCount"], 3, "three files in its season, specials apart: {show}");
    for kind in ["Primary", "Logo", "Thumb"] {
        assert!(show["ImageTags"][kind].is_string(), "{kind}: {show}");
    }
    assert_eq!(show["BackdropImageTags"].as_array().unwrap().len(), 1);
    assert_eq!(show["PremiereDate"], "2022-02-18T00:00:00.0000000Z");
    let logo = format!("/Items/{}/Images/Logo?format=png", hex(severance));
    assert_eq!(bytes(s.send(Method::GET, &logo, None, None).await).await, s.logo);

    // The show, then its seasons (`SeasonLibrary`): specials first, as
    // Jellyfin orders them, and the season yet to air only as missing.
    let opened = s.get(&token, &format!("/Users/{user}/Items/{}", hex(severance))).await;
    check_item(&opened);
    assert_eq!(opened["Type"], "Series");
    let uri = format!("/Shows/{}/Seasons?fields={FIELDS}&isMissing=false&userId={user}", hex(severance));
    let seasons = s.items(&token, &uri).await;
    assert_eq!(names(&seasons), ["Specials", "Season 1"]);
    let season = &seasons[1];
    assert_eq!(season["Type"], "Season");
    assert_eq!(season["Id"], hex(season_1));
    assert_eq!(season["IndexNumber"], 1);
    assert_eq!(season["SeriesId"], hex(severance));
    assert_eq!(season["SeriesName"], "Severance");
    assert_eq!(season["ChildCount"], 3, "a double episode's file is one");
    assert_eq!(season["UserData"]["UnplayedItemCount"], 3);
    assert!(season["ImageTags"]["Primary"].is_string(), "its own poster");
    assert_eq!(season["SeriesPrimaryImageTag"], show["ImageTags"]["Primary"]);
    assert_eq!(season["ParentBackdropItemId"], hex(severance));
    assert_eq!(season["ParentBackdropImageTags"], show["BackdropImageTags"]);
    assert_eq!(season["ParentLogoItemId"], hex(severance));
    assert_eq!(season["ParentThumbItemId"], hex(severance));
    assert_eq!(seasons[0]["IndexNumber"], 0);
    let missing = s.items(&token, &format!("/Shows/{}/Seasons?isMissing=true", hex(severance))).await;
    assert_eq!(names(&missing), ["Season 2"]);
    assert_eq!(missing[0]["LocationType"], "Virtual");

    // A season's episodes (`EpisodeLibrary`), the season's id in the path
    // as Swiftfin sends it.
    let uri = format!(
        "/Shows/{season}/Episodes?enableUserData=true&fields={FIELDS},Overview&isMissing=false&seasonId={season}\
         &userId={user}",
        season = hex(season_1)
    );
    let episodes = s.items(&token, &uri).await;
    assert_eq!(names(&episodes), ["Good News About Hell", "Half Loop", "In Perpetuity"]);
    let episode = &episodes[0];
    assert_eq!(episode["Type"], "Episode");
    assert_eq!(episode["MediaType"], "Video");
    assert_eq!(episode["Id"], hex(first));
    assert_eq!((episode["ParentIndexNumber"].as_i64(), episode["IndexNumber"].as_i64()), (Some(1), Some(1)));
    assert_eq!(episode["SeasonId"], hex(season_1));
    assert_eq!(episode["SeasonName"], "Season 1");
    assert_eq!(episode["SeriesId"], hex(severance));
    assert_eq!(episode["SeriesName"], "Severance");
    assert_eq!(episode["ParentId"], hex(season_1));
    assert_eq!(episode["LocationType"], "FileSystem");
    assert_eq!(episode["PremiereDate"], "2022-02-18T00:00:00.0000000Z");
    assert_eq!(episode["RunTimeTicks"], DURATION_MS * TICKS_PER_MS);
    assert_eq!(episode["UserData"]["Played"], false);
    assert_eq!(episode["SeriesPrimaryImageTag"], show["ImageTags"]["Primary"]);
    assert_eq!(episode["SeriesThumbImageTag"], show["ImageTags"]["Thumb"]);
    assert_eq!(episode["ParentBackdropItemId"], hex(severance));
    assert_eq!(episode["ParentLogoImageTag"], show["ImageTags"]["Logo"]);
    assert_eq!(episodes[2]["IndexNumber"], 3);
    assert_eq!(episodes[2]["IndexNumberEnd"], 4, "S01E03-E04 is one item");
    assert!(episodes[1].get("IndexNumberEnd").is_none());
    // Its still is its primary picture.
    let still =
        format!("/Items/{}/Images/Primary?tag={}", hex(first), episode["ImageTags"]["Primary"].as_str().unwrap());
    assert_eq!(bytes(s.send(Method::GET, &still, None, None).await).await, s.still);
    // Missing episodes only where asked for, as virtual items.
    let uri = format!("/Shows/{}/Episodes?isMissing=true&seasonId={}", hex(severance), hex(season_1));
    let gone = s.items(&token, &uri).await;
    assert_eq!(names(&gone), ["The Grim Barbarity"]);
    assert_eq!(gone[0]["LocationType"], "Virtual");
    // Specials are season 0.
    let uri = format!("/Shows/{}/Episodes?season=0", hex(severance));
    let special = s.items(&token, &uri).await;
    assert_eq!(names(&special), ["Main Title"]);
    assert_eq!(
        (special[0]["ParentIndexNumber"].as_i64(), special[0]["SeasonId"].as_str()),
        (Some(0), Some(hex(specials).as_str()))
    );
    // The show's episodes in its run's order, specials after; and those
    // beside one, as Swiftfin's player asks for what's before and after.
    let all = s.items(&token, &format!("/Shows/{}/Episodes?userId={user}", hex(severance))).await;
    assert_eq!(names(&all), ["Good News About Hell", "Half Loop", "In Perpetuity", "Main Title"]);
    let uri = format!("/Shows/{}/Episodes?userId={user}&adjacentTo={}&limit=3", hex(severance), hex(second));
    assert_eq!(names(&s.items(&token, &uri).await), ["Good News About Hell", "Half Loop", "In Perpetuity"]);
    let uri = format!("/Shows/{}/Episodes?startItemId={}", hex(severance), hex(third));
    assert_eq!(names(&s.items(&token, &uri).await), ["In Perpetuity", "Main Title"]);

    // Opened, an episode has its media sources.
    let opened = s.get(&token, &format!("/Users/{user}/Items/{}", hex(third))).await;
    check_item(&opened);
    assert_eq!(opened["IndexNumberEnd"], 4);
    assert!(opened["MediaSources"][0]["Path"].as_str().unwrap().ends_with("S01E03-E04.mp4"));
    let opened = s.get(&token, &format!("/Items/{}", hex(season_1))).await;
    assert_eq!((opened["Type"].as_str(), opened["ChildCount"].as_i64()), (Some("Season"), Some(3)));

    // Nothing started: no Next up, but a show asked for has its first
    // episode (the series page's play button).
    assert!(s.items(&token, "/Shows/NextUp?enableUserData=true&limit=20").await.is_empty());
    let next = s.items(&token, &format!("/Shows/NextUp?seriesId={}", hex(severance))).await;
    assert_eq!(names(&next), ["Good News About Hell"]);
    let next = s.items(&token, &format!("/Shows/NextUp?seriesId={}&disableFirstEpisode=true", hex(severance))).await;
    assert!(next.is_empty());

    // Played part way, it's in Continue Watching with its place.
    s.play(&token, &user, first, 330_000).await;
    let uri = format!(
        "/UserItems/Resume?enableUserData=true&fields={FIELDS}&limit=20&mediaTypes=Video&startIndex=0&userId={user}"
    );
    let resume = s.items(&token, &uri).await;
    assert_eq!(names(&resume), ["Good News About Hell"]);
    assert_eq!(resume[0]["Type"], "Episode");
    assert_eq!(resume[0]["SeriesName"], "Severance");
    assert_eq!(resume[0]["UserData"]["PlaybackPositionTicks"], 330_000 * TICKS_PER_MS);
    assert!(resume[0]["UserData"]["PlayedPercentage"].as_f64().unwrap() > 20.0);
    let resume = s.items(&token, &format!("/Users/{user}/Items/Resume?parentId={}", hex(severance))).await;
    assert_eq!(names(&resume), ["Good News About Hell"]);
    let bluey = work(&s.db, "show", "Bluey").await;
    assert!(s.items(&token, &format!("/UserItems/Resume?parentId={}", hex(bluey))).await.is_empty());
    let resume = s.items(&token, "/UserItems/Resume?includeItemTypes=Movie").await;
    assert!(resume.is_empty(), "episodes only where they're asked for");

    // Marked played (`/UserPlayedItems`), Next up is the next one, and it
    // leaves Continue Watching.
    let marked =
        s.send(Method::POST, &format!("/UserPlayedItems/{}?userId={user}", hex(first)), None, Some(&token)).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let marked = json(marked).await;
    shapes::check("UserItemDataDto", &marked);
    assert_eq!(marked["Played"], true);
    let next =
        s.items(&token, &format!("/Shows/NextUp?enableUserData=true&fields={FIELDS}&limit=20&startIndex=0")).await;
    assert_eq!(names(&next), ["Half Loop"]);
    assert_eq!(next[0]["SeriesName"], "Severance");
    assert!(s.items(&token, "/UserItems/Resume").await.is_empty());
    let marked = s.send(Method::POST, &format!("/Users/{user}/PlayedItems/{}", hex(second)), None, Some(&token)).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let next = s.items(&token, &format!("/Shows/NextUp?parentId={}", hex(s.library))).await;
    assert_eq!(names(&next), ["In Perpetuity"]);
    assert_eq!(next[0]["IndexNumberEnd"], 4);
    // The double file played, the run has nothing here after it.
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(third)), None, Some(&token)).await;
    assert!(s.items(&token, "/Shows/NextUp").await.is_empty());
    let unmarked = s.send(Method::DELETE, &format!("/UserPlayedItems/{}", hex(third)), None, Some(&token)).await;
    assert_eq!(json(unmarked).await["Played"], false);
    assert_eq!(names(&s.items(&token, "/Shows/NextUp").await), ["In Perpetuity"]);
    // A cutoff after the show was last watched leaves it out.
    assert!(s.items(&token, "/Shows/NextUp?nextUpDateCutoff=2026-12-01T00:00:00.000Z").await.is_empty());

    // The counts follow.
    let seasons = s.items(&token, &format!("/Shows/{}/Seasons", hex(severance))).await;
    assert_eq!(seasons[1]["UserData"]["UnplayedItemCount"], 1);
    assert!(seasons[1]["UserData"]["PlayedPercentage"].as_f64().unwrap() > 60.0);
    let opened = s.get(&token, &format!("/Items/{}", hex(severance))).await;
    assert_eq!(opened["UserData"]["UnplayedItemCount"], 1);

    // `/Items` across a show and a season, filtered by played, and the
    // first episode not missing, as Swiftfin's play button asks when
    // there's no Next up.
    let uri = format!(
        "/Items?includeItemTypes=Episode&isMissing=false&recursive=true&limit=1&parentId={}&sortOrder=Ascending",
        hex(severance)
    );
    assert_eq!(names(&s.items(&token, &uri).await), ["Good News About Hell"]);
    let uri = format!("/Items?includeItemTypes=Episode&recursive=true&parentId={}&isPlayed=false", hex(severance));
    assert_eq!(names(&s.items(&token, &uri).await), ["In Perpetuity", "Main Title"]);
    let uri = format!("/Items?includeItemTypes=Episode&recursive=true&parentId={}&filters=IsPlayed", hex(severance));
    assert_eq!(names(&s.items(&token, &uri).await), ["Good News About Hell", "Half Loop"]);
    let uri = format!("/Items?parentId={}", hex(severance));
    assert_eq!(names(&s.items(&token, &uri).await), ["Specials", "Season 1"], "a show's children are its seasons");
    let uri = format!("/Items?parentId={}&sortBy=PremiereDate&sortOrder=Descending", hex(season_1));
    // Two of one day in their own order, whichever way.
    assert_eq!(names(&s.items(&token, &uri).await), ["In Perpetuity", "Good News About Hell", "Half Loop"]);
    let uri = format!("/Items?parentId={}&recursive=true&includeItemTypes=Episode&sortBy=SortName", hex(s.library));
    let everything = s.items(&token, &uri).await;
    assert_eq!(
        names(&everything),
        ["Magic Xylophone", "Good News About Hell", "Half Loop", "In Perpetuity", "Main Title"]
    );
    let uri = format!("/Items?ids={},{}", hex(season_1), hex(first));
    let named = s.items(&token, &uri).await;
    assert_eq!((named[0]["Type"].as_str(), named[1]["Type"].as_str()), (Some("Season"), Some("Episode")));
    let uri = format!("/Items?ids={},{}&sortBy=SortName", hex(third), hex(first));
    assert_eq!(names(&s.items(&token, &uri).await), ["Good News About Hell", "In Perpetuity"], "by their place");
    // A missing episode, named, is there as a virtual item.
    let fifth = work(&s.db, "episode", "The Grim Barbarity").await;
    for uri in [format!("/Items?ids={}", hex(fifth)), format!("/Items?ids={}&isMissing=true", hex(fifth))] {
        assert_eq!(names(&s.items(&token, &uri).await), ["The Grim Barbarity"], "{uri}");
    }
    assert!(s.items(&token, &format!("/Items?ids={}&isMissing=false", hex(fifth))).await.is_empty());
    let opened = s.get(&token, &format!("/Items/{}", hex(fifth))).await;
    assert_eq!((opened["LocationType"].as_str(), opened["IndexNumber"].as_i64()), (Some("Virtual"), Some(5)));
    // Recently added, as Swiftfin's home row asks across libraries.
    let uri = "/Items?enableUserData=true&includeItemTypes=Movie,Series&recursive=true&limit=20&sortBy=DateCreated\
               &sortOrder=Descending";
    let recent = s.items(&token, uri).await;
    assert_eq!(recent.len(), 2);
    assert!(recent.iter().all(|i| i["Type"] == "Series" && i["DateCreated"].is_string()));

    // Latest in the library (`LatestInLibrary`), grouped by show: a show
    // with several new episodes as the show, one with one as the episode.
    let uri =
        format!("/Items/Latest?enableUserData=true&fields={FIELDS}&limit=16&parentId={}&userId={user}", hex(s.library));
    let latest = s.get(&token, &uri).await;
    let latest = latest.as_array().unwrap();
    latest.iter().for_each(check_item);
    let mut listed: Vec<(&str, &str)> =
        latest.iter().map(|i| (i["Type"].as_str().unwrap(), i["Name"].as_str().unwrap())).collect();
    listed.sort_unstable();
    assert_eq!(listed, [("Episode", "Magic Xylophone"), ("Series", "Severance")]);
    let grouped = latest.iter().find(|i| i["Type"] == "Series").unwrap();
    assert_eq!(grouped["ChildCount"], 4, "its new episodes, a double file once");
    let uri = format!("/Users/{user}/Items/Latest?parentId={}&groupItems=false", hex(s.library));
    assert_eq!(s.get(&token, &uri).await.as_array().unwrap().len(), 5);
    let uri = format!("/Items/Latest?parentId={}&isPlayed=false&groupItems=false", hex(s.library));
    assert_eq!(s.get(&token, &uri).await.as_array().unwrap().len(), 3, "two played left out");

    let uri = format!("/Users/{user}/PlayedItems/{}?datePlayed=2024-05-06", hex(season_1));
    let marked = json(s.send(Method::POST, &uri, None, Some(&token)).await).await;
    assert_eq!((marked["Played"].as_bool(), marked["UnplayedItemCount"].as_i64()), (Some(true), Some(0)));
    let opened = s.get(&token, &format!("/Items/{}", hex(third))).await;
    assert_eq!(opened["UserData"]["Played"], true);
    assert_eq!(opened["UserData"]["LastPlayedDate"], "2024-05-06T00:00:00.0000000Z");
    let fourth = work(&s.db, "episode", "The You You Are").await;
    assert!(watched(&s.db, fourth).await, "the second episode of the double file too");
    let unmarked = s.send(Method::DELETE, &format!("/UserPlayedItems/{}", hex(severance)), None, Some(&token)).await;
    assert_eq!(json(unmarked).await["UnplayedItemCount"], 3);
    assert_eq!(s.get(&token, &format!("/Items/{}", hex(first))).await["UserData"]["Played"], false);
    assert!(!watched(&s.db, fourth).await);
    // The double file's item marked alone marks both.
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(third)), None, Some(&token)).await;
    assert!(watched(&s.db, fourth).await);
}

#[tokio::test]
async fn latest_across_libraries_counts_a_shows_new_episodes_in_each() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let season_1 = season(&s.db, severance, 1).await;
    // A second library holds the first two episodes, arrived last.
    let two = Uuid::from_u128(0x7702);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'More TV', 'shows', 9, 'en', 'US', 0, 0)",
    )
    .bind(two)
    .execute(&mut *tx)
    .await
    .unwrap();
    let mut moved = vec![(severance, None, "show"), (season_1, Some(severance), "season")];
    for title in ["Good News About Hell", "Half Loop"] {
        moved.push((work(&s.db, "episode", title).await, Some(season_1), "episode"));
    }
    for (id, parent, kind) in moved {
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, 1, 1900000000000)",
        )
        .bind(two)
        .bind(id)
        .bind(parent)
        .bind(severance)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .unwrap();
        if kind == "episode" {
            sqlx::query("DELETE FROM library_works WHERE library_id = ?1 AND work_id = ?2")
                .bind(s.library)
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    tx.commit().await.unwrap();

    // Across libraries: the show once, with its new episodes in both.
    let latest = s.get(&token, "/Items/Latest?limit=16").await;
    let shows: Vec<&Value> = latest.as_array().unwrap().iter().filter(|i| i["Type"] == "Series").collect();
    assert_eq!(shows.len(), 1, "{latest}");
    assert_eq!(shows[0]["ChildCount"], 4, "two here, two in the other library, a double file once");
    // Each library alone: its own.
    let uri = format!("/Items/Latest?parentId={}", hex(two));
    let in_two = s.get(&token, &uri).await;
    assert_eq!(in_two[0]["ChildCount"], 2, "{in_two}");
}

#[tokio::test]
async fn a_limited_profile_doesnt_see_the_episodes_of_a_show_its_limits_hide() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let season_1 = season(&s.db, severance, 1).await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let bluey = work(&s.db, "episode", "Magic Xylophone").await;
    // Played part way and one played, before the limits.
    s.play(&token, &user, first, 330_000).await;
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(bluey)), None, Some(&token)).await;
    assert_eq!(s.items(&token, "/UserItems/Resume").await.len(), 1);

    // Sam's a member here, under an age limit of 12: Severance, rated
    // TV-MA, is hidden, and Bluey, rated TV-Y, isn't.
    let profile = Uuid::parse_str(&user).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3 WHERE id = ?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();

    let library = hex(s.library);
    let shows = s.items(&token, &format!("/Items?parentId={library}&includeItemTypes=Series")).await;
    assert_eq!(names(&shows), ["Bluey"]);
    for uri in [
        format!("/Items?parentId={library}&recursive=true&includeItemTypes=Episode"),
        "/Items?recursive=true&includeItemTypes=Episode".to_owned(),
    ] {
        assert_eq!(names(&s.items(&token, &uri).await), ["Magic Xylophone"], "{uri}");
    }
    for uri in [
        format!("/Items?ids={}", hex(first)),
        format!("/Items?parentId={}", hex(severance)),
        format!("/Items?parentId={}", hex(season_1)),
        "/UserItems/Resume".to_owned(),
        "/Shows/NextUp".to_owned(),
        format!("/Shows/NextUp?seriesId={}", hex(severance)),
    ] {
        assert!(s.items(&token, &uri).await.is_empty(), "{uri}");
    }
    let latest = s.get(&token, &format!("/Items/Latest?parentId={library}")).await;
    assert_eq!(names(latest.as_array().unwrap()), ["Magic Xylophone"]);
    for (method, uri) in [
        (Method::GET, format!("/Users/{user}/Items/{}", hex(first))),
        (Method::GET, format!("/Items/{}", hex(season_1))),
        (Method::GET, format!("/Items/{}", hex(severance))),
        (Method::GET, format!("/Shows/{}/Seasons", hex(severance))),
        (Method::GET, format!("/Shows/{}/Episodes?seasonId={}", hex(severance), hex(season_1))),
        (Method::POST, format!("/Items/{}/PlaybackInfo?UserId={user}", hex(first))),
        (Method::GET, format!("/Items/{}/Images/Primary", hex(first))),
        (Method::GET, format!("/Items/{}/Images/Backdrop", hex(severance))),
        (Method::POST, format!("/UserPlayedItems/{}", hex(first))),
        (Method::POST, format!("/UserPlayedItems/{}", hex(severance))),
        (Method::GET, format!("/Videos/{}/stream?static=true", hex(first))),
    ] {
        let answer = s.send(method.clone(), &uri, None, Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }

    // Its limits lifted, the show is there again, where it was left.
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    let resume = s.items(&token, "/UserItems/Resume").await;
    assert_eq!(names(&resume), ["Good News About Hell"]);
}

/// Swiftfin's device profile for its mpv player (`MediaPlayerType+MPV`),
/// with its subtitle profiles: `dolby_vision`, as it sends them for a
/// Dolby Vision file (only text beside the stream, the rest drawn in).
fn mpv_profile(dolby_vision: bool) -> Value {
    let subtitles = if dolby_vision {
        json!([
            { "Format": "subrip", "Method": "External" }, { "Format": "vtt", "Method": "External" },
            { "Format": "dvbsub", "Method": "Encode" }, { "Format": "dvdsub", "Method": "Encode" },
            { "Format": "pgssub", "Method": "Encode" }, { "Format": "vtt", "Method": "Encode" },
            { "Format": "xsub", "Method": "Encode" }
        ])
    } else {
        let embed = ["ass", "cc_dec", "dvbsub", "dvdsub", "mov_text", "mpl2", "pgssub", "ssa", "subrip", "vtt", "xsub"];
        let mut profiles: Vec<Value> = embed.iter().map(|f| json!({ "Format": f, "Method": "Embed" })).collect();
        for format in ["subrip", "ass", "ssa", "vtt"] {
            profiles.push(json!({ "Format": format, "Method": "External" }));
        }
        for format in ["dvbsub", "dvdsub", "pgssub", "vtt", "xsub"] {
            profiles.push(json!({ "Format": format, "Method": "Encode" }));
        }
        Value::Array(profiles)
    };
    json!({
        "DirectPlayProfiles": [{
            "Type": "Video",
            "Container": "avi,flv,m4v,mkv,mov,mp4,mpegts,ts,3g2,3gp,webm",
            "VideoCodec": "h264,hevc,mpeg2video,mpeg4,vc1,vp8,vp9",
            "AudioCodec": "aac,ac3,alac,dts,eac3,flac,mp3,opus,truehd,vorbis"
        }],
        "TranscodingProfiles": [{
            "Type": "Video", "Protocol": "hls", "Container": "mp4", "Context": "Streaming",
            "VideoCodec": "h264,hevc,vp9", "AudioCodec": "aac,ac3,alac,dts,eac3,flac,mp3,opus,truehd",
            "MaxAudioChannels": "8", "MinSegments": 2, "BreakOnNonKeyFrames": true
        }],
        "SubtitleProfiles": subtitles
    })
}

/// Swiftfin's device profile for AVPlayer (`MediaPlayerType+AVPlayer`): it
/// shows WebVTT only in a stream's playlist.
fn avplayer_profile() -> Value {
    json!({
        "DirectPlayProfiles": [{
            "Type": "Video", "Container": "mp4,m4v,mov", "VideoCodec": "h264,mpeg4,hevc",
            "AudioCodec": "aac,ac3,alac,eac3,flac"
        }],
        "TranscodingProfiles": [{
            "Type": "Video", "Protocol": "hls", "Container": "mp4", "Context": "Streaming",
            "VideoCodec": "hevc,h264", "AudioCodec": "aac,ac3,alac,eac3,flac", "MaxAudioChannels": "8",
            "MinSegments": 2, "BreakOnNonKeyFrames": true
        }],
        "SubtitleProfiles": [
            { "Format": "cc_dec", "Method": "Embed" }, { "Format": "ttml", "Method": "Embed" },
            { "Format": "dvbsub", "Method": "Encode" }, { "Format": "dvdsub", "Method": "Encode" },
            { "Format": "pgssub", "Method": "Encode" }, { "Format": "xsub", "Method": "Encode" },
            { "Format": "vtt", "Method": "Hls" }
        ]
    })
}

/// A media source's subtitle tracks, by index: how each comes, and where.
fn subtitle_tracks(source: &Value) -> Vec<(i64, Option<&str>, Option<&str>)> {
    let streams = source["MediaStreams"].as_array().unwrap();
    streams
        .iter()
        .filter(|s| s["Type"] == "Subtitle")
        .map(|s| (s["Index"].as_i64().unwrap(), s["DeliveryMethod"].as_str(), s["DeliveryUrl"].as_str()))
        .collect()
}

impl Server {
    /// `PlaybackInfo` as Swiftfin's `MediaPlayerItemResolver` asks it: a
    /// POST with its profile, the bitrate it measured and the tracks chosen.
    async fn playback_info(
        &self,
        token: &str,
        user: &str,
        item: Uuid,
        source: &str,
        profile: Value,
        subtitles: i64,
    ) -> Value {
        let body = json!({
            "AutoOpenLiveStream": true,
            "DeviceProfile": profile,
            "MaxStreamingBitrate": 40_000_000,
            "UserId": user,
            "AudioStreamIndex": 1,
            "SubtitleStreamIndex": subtitles,
            "MediaSourceId": source,
        });
        let uri = format!("/Items/{}/PlaybackInfo", hex(item));
        let info = self.send(Method::POST, &uri, Some(body), Some(token)).await;
        assert_eq!(info.status(), StatusCode::OK);
        let info = json(info).await;
        shapes::check("PlaybackInfoResponse", &info);
        let source = &info["MediaSources"][0];
        shapes::check("MediaSourceInfo", source);
        source["MediaStreams"].as_array().unwrap().iter().for_each(|s| shapes::check("MediaStream", s));
        info
    }
}

#[tokio::test]
async fn swiftfin_plays_with_subtitles_after_its_bitrate_test() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;

    // The bitrate test, made before each play with its bitrate on Auto
    // (the default): the bytes asked for, up to Swiftfin's largest test.
    let test = s.send(Method::GET, "/Playback/BitrateTest?size=5000000", None, Some(&token)).await;
    assert_eq!(test.status(), StatusCode::OK);
    assert_eq!(test.headers()["content-type"], "application/octet-stream");
    assert_eq!(bytes(test).await.len(), 5_000_000);
    let most = s.send(Method::GET, "/Playback/BitrateTest?size=100000000", None, Some(&token)).await;
    assert_eq!(most.headers()["content-length"], "10000000");
    assert_eq!(bytes(most).await.len(), 10_000_000);
    let unsaid = s.send(Method::GET, "/Playback/BitrateTest", None, Some(&token)).await;
    assert_eq!(bytes(unsaid).await.len(), 102_400, "the default request size");
    let anonymous = s.send(Method::GET, "/Playback/BitrateTest?size=1000", None, None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    // Opened, its subtitles: the file's English text and French pictures,
    // and the French file beside it.
    let opened = s.get(&token, &format!("/Items/{}?userId={user}", hex(first))).await;
    check_item(&opened);
    let source = &opened["MediaSources"][0];
    let source_id = source["Id"].as_str().unwrap().to_owned();
    let streams: Vec<&Value> =
        source["MediaStreams"].as_array().unwrap().iter().filter(|s| s["Type"] == "Subtitle").collect();
    assert_eq!(streams.len(), 3, "{source}");
    assert_eq!((streams[0]["Index"].as_i64(), streams[0]["Codec"].as_str()), (Some(2), Some("srt")));
    assert_eq!(streams[1]["Codec"], "pgssub");
    let pictures = streams[1]["Index"].as_i64().unwrap();
    let beside = streams[2]["Index"].as_i64().unwrap();
    assert!(beside >= 1000 && streams[2]["IsExternal"] == true && streams[2]["Language"] == "fr", "{}", streams[2]);
    assert_eq!(streams[2]["IsTextSubtitleStream"], true);

    // mpv plays the file as it is: the file beside it, chosen, comes
    // beside the stream; the file's own show from it.
    let info = s.playback_info(&token, &user, first, &source_id, mpv_profile(false), beside).await;
    let played = &info["MediaSources"][0];
    assert_eq!(played["SupportsDirectPlay"], true);
    assert!(played.get("TranscodingUrl").is_none());
    assert_eq!(played["DefaultSubtitleStreamIndex"], beside);
    let tracks = subtitle_tracks(played);
    assert_eq!((tracks[0].1, tracks[1].1), (Some("Embed"), Some("Embed")), "{tracks:?}");
    let url = format!("/Videos/{}/{source_id}/Subtitles/{beside}/0/Stream.vtt", hex(first));
    assert_eq!(tracks[2], (beside, Some("External"), Some(url.as_str())));
    // Loaded as mpv loads it, by its address alone.
    let vtt = s.send(Method::GET, &url, None, None).await;
    assert_eq!(vtt.status(), StatusCode::OK);
    assert_eq!(vtt.headers()["content-type"], "text/vtt; charset=utf-8");
    assert!(String::from_utf8(bytes(vtt).await).unwrap().contains("Bonjour"));
    // As SubRip and ASS too, and from a place, as Jellyfin gives them:
    // cues over before it left out, the rest moved back by it.
    let srt = s.send(Method::GET, &url.replace("Stream.vtt", "Stream.srt"), None, None).await;
    assert_eq!(srt.headers()["content-type"], "application/x-subrip; charset=utf-8");
    let srt = String::from_utf8(bytes(srt).await).unwrap();
    assert!(srt.starts_with("1\r\n00:00:00,000 --> 00:00:01,000\r\nHello\r\n\r\n"), "{srt}");
    let ass = s.send(Method::GET, &url.replace("Stream.vtt", "Stream.ass"), None, None).await;
    assert_eq!(ass.headers()["content-type"], "text/x-ssa; charset=utf-8");
    let ass = String::from_utf8(bytes(ass).await).unwrap();
    assert!(
        ass.starts_with("[Script Info]") && ass.contains("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello")
    );
    let half_a_second = url.replace("/0/", &format!("/{}/", 500 * TICKS_PER_MS));
    let later = String::from_utf8(bytes(s.send(Method::GET, &half_a_second, None, None).await).await).unwrap();
    assert!(later.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:00.500\nHello"), "{later}");
    let past = url.replace("/0/", &format!("/{}/", 1000 * TICKS_PER_MS));
    let past = String::from_utf8(bytes(s.send(Method::GET, &past, None, None).await).await).unwrap();
    assert!(!past.contains("Hello"), "over before it: {past}");
    let kept = format!("{half_a_second}?copyTimestamps=true");
    let kept = String::from_utf8(bytes(s.send(Method::GET, &kept, None, None).await).await).unwrap();
    assert!(kept.contains("00:00:00.000 --> 00:00:01.000\nHello"), "times kept: {kept}");
    let short = format!("{}?startPositionTicks={}", url.replace("/0/Stream.vtt", "/Stream.srt"), 500 * TICKS_PER_MS);
    let short = String::from_utf8(bytes(s.send(Method::GET, &short, None, None).await).await).unwrap();
    assert!(short.starts_with("1\r\n00:00:00,000 --> 00:00:00,500\r\n"), "{short}");
    for gone in [
        url.replace("Stream.vtt", "Stream.ttml"),
        url.replace("/0/", "/soon/"),
        url.replace("/0/", "/-1/"),
        // Pictures never come beside the stream.
        format!("/Videos/{}/{source_id}/Subtitles/{pictures}/0/Stream.vtt", hex(first)),
    ] {
        assert_eq!(s.send(Method::GET, &gone, None, None).await.status(), StatusCode::NOT_FOUND, "{gone}");
    }
    // A media source this server never gave stands for no one.
    let unknown = format!("/Videos/{}/{}/Subtitles/{beside}/0/Stream.vtt", hex(first), "0".repeat(32));
    assert_eq!(s.send(Method::GET, &unknown, None, None).await.status(), StatusCode::UNAUTHORIZED);
    // It plays, and reports as Swiftfin does.
    let play = info["PlaySessionId"].as_str().unwrap().to_owned();
    let stream = format!("/Videos/{}/stream?Static=true&MediaSourceId={source_id}&PlaySessionId={play}", hex(first));
    assert_eq!(bytes(s.send(Method::GET, &stream, None, None).await).await, s.bytes);
    for path in ["/Sessions/Playing", "/Sessions/Playing/Progress", "/Sessions/Playing/Stopped"] {
        let report = json!({
            "ItemId": hex(first), "MediaSourceId": source_id, "PlaySessionId": play, "PositionTicks": 60_000 * TICKS_PER_MS,
            "IsPaused": false, "AudioStreamIndex": 1, "SubtitleStreamIndex": beside, "PlayMethod": "DirectPlay",
            "CanSeek": true, "IsMuted": false
        });
        assert_eq!(s.send(Method::POST, path, Some(report), Some(&token)).await.status(), StatusCode::NO_CONTENT);
    }

    // For a Dolby Vision file, mpv takes text only beside the stream: the
    // file's English comes so, read whole once the transcoder has read it
    // all; the pictures would be drawn in, so choosing them asks again.
    let info = s.playback_info(&token, &user, first, &source_id, mpv_profile(true), 2).await;
    let tracks = subtitle_tracks(&info["MediaSources"][0]);
    let url = format!("/Videos/{}/{source_id}/Subtitles/2/0/Stream.vtt", hex(first));
    assert_eq!(tracks[0], (2, Some("External"), Some(url.as_str())));
    assert_eq!(tracks[1].1, Some("Encode"));
    let vtt = String::from_utf8(bytes(s.send(Method::GET, &url, None, Some(&token)).await).await).unwrap();
    assert!(vtt.contains("Hello") && vtt.contains("Goodbye"), "whole: {vtt}");
    // The French file beside it, not chosen, comes beside the stream too:
    // choosing it in the player needs no new stream.
    let french = format!("/Videos/{}/{source_id}/Subtitles/{beside}/0/Stream.vtt", hex(first));
    assert_eq!(tracks[2], (beside, Some("External"), Some(french.as_str())));
    let vtt = String::from_utf8(bytes(s.send(Method::GET, &french, None, None).await).await).unwrap();
    assert!(vtt.contains("Bonjour"), "{vtt}");

    // AVPlayer shows WebVTT only in a stream's playlist: the English text
    // chosen is named there, the stream copying the file, with the French
    // file beside it; the pictures would be drawn in, so choosing them
    // asks again.
    let info = s.playback_info(&token, &user, first, &source_id, avplayer_profile(), 2).await;
    let played = &info["MediaSources"][0];
    assert_eq!(played["SupportsDirectPlay"], false);
    let address = played["TranscodingUrl"].as_str().unwrap().to_owned();
    assert!(address.starts_with(&format!("/videos/{}/hls1/", hex(first))), "{address}");
    assert_eq!(played["DefaultSubtitleStreamIndex"], 2);
    let tracks = subtitle_tracks(played);
    assert_eq!(tracks[0], (2, Some("Hls"), None));
    assert_eq!(tracks[1].1, Some("Encode"));
    assert_eq!(tracks[2], (beside, Some("Hls"), None));
    let jobs = s.transcoder.jobs.lock().unwrap().clone();
    let job = &jobs.last().unwrap().1;
    assert!(job.subtitle.is_none(), "nothing drawn in");
    assert_eq!(job.video.as_ref().map(|v| v.mode), Some(VideoMode::Copy));
    // Its playlist, fetched by its address alone, names both, the one
    // chosen picked, each with a playlist of its WebVTT.
    let master = String::from_utf8(bytes(s.send(Method::GET, &address, None, None).await).await).unwrap();
    assert!(master.contains("DEFAULT=YES,AUTOSELECT=YES,FORCED=NO,URI=\"subtitles-2.m3u8\""), "{master}");
    let other = format!("DEFAULT=NO,AUTOSELECT=NO,FORCED=NO,URI=\"subtitles-{beside}.m3u8\"");
    assert!(master.contains(&other), "{master}");
    assert!(master.contains("#EXT-X-STREAM-INF:BANDWIDTH=1000000,SUBTITLES=\"subs\"\nindex.m3u8\n"), "{master}");
    let at = &address[..address.rfind('/').unwrap() + 1];
    let list = s.send(Method::GET, &format!("{at}subtitles-2.m3u8"), None, None).await;
    assert_eq!(list.headers()["content-type"], "application/vnd.apple.mpegurl");
    let list = String::from_utf8(bytes(list).await).unwrap();
    assert!(list.contains("\nsubtitles-2.vtt\n#EXT-X-ENDLIST"), "{list}");
    let vtt = s.send(Method::GET, &format!("{at}subtitles-2.vtt"), None, None).await;
    assert_eq!(vtt.headers()["content-type"], "text/vtt; charset=utf-8");
    let vtt = String::from_utf8(bytes(vtt).await).unwrap();
    assert!(vtt.starts_with("WEBVTT") && vtt.contains("Hello") && vtt.contains("Goodbye"), "{vtt}");
    let vtt =
        String::from_utf8(bytes(s.send(Method::GET, &format!("{at}subtitles-{beside}.vtt"), None, None).await).await);
    assert!(vtt.unwrap().contains("Bonjour"));
    for gone in [
        format!("{at}subtitles-{pictures}.m3u8"),
        format!("{at}subtitles-{pictures}.vtt"),
        format!("{at}subtitles-x.vtt"),
    ] {
        assert_eq!(s.send(Method::GET, &gone, None, None).await.status(), StatusCode::NOT_FOUND, "{gone}");
    }
    // None chosen, it plays as it is, and a track chosen asks again.
    let info = s.playback_info(&token, &user, first, &source_id, avplayer_profile(), -1).await;
    let played = &info["MediaSources"][0];
    assert_eq!(played["SupportsDirectPlay"], true);
    assert!(played.get("DefaultSubtitleStreamIndex").is_none());
    assert!(subtitle_tracks(played).iter().all(|t| t.1 == Some("Encode")), "{played}");

    // Intro and credits to skip, as its player asks: none kept for this
    // one, so none.
    let uri = format!("/MediaSegments/{}?includeSegmentTypes=Intro&includeSegmentTypes=Outro", hex(first));
    let segments = s.get(&token, &uri).await;
    shapes::check("MediaSegmentDtoQueryResult", &segments);
    assert_eq!(segments["Items"], json!([]));
}

/// Runs `sql` on the server's database, binding `id`.
pub(crate) async fn run(db: &db::Db, sql: &'static str, id: Uuid) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn swiftfin_filters_sorts_and_searches_a_library() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let library = hex(s.library);
    let severance = work(&s.db, "show", "Severance").await;
    let bluey = work(&s.db, "show", "Bluey").await;
    // An Italian subtitle on Severance's first episode, and a label on it.
    let first = work(&s.db, "episode", "Good News About Hell").await;
    run(
        &s.db,
        "INSERT INTO file_tracks (file_id, stream, kind, codec, language)
         SELECT cp.file_id, 9, 'subtitle', 'subrip', 'ita' FROM copy_parts cp JOIN copies c ON c.id = cp.copy_id
         WHERE c.work_id = ?1",
        first,
    )
    .await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Office')", severance).await;

    // The filters (`FilterViewModel`): genres, tags and languages from
    // Filters2, ratings and years from the legacy route.
    let uri = format!("/Items/Filters2?userId={user}&parentId={library}&includeItemTypes=Series&isRecursive=true");
    let filters = s.get(&token, &uri).await;
    shapes::check("QueryFilters", &filters);
    let genres: Vec<&str> = filters["Genres"].as_array().unwrap().iter().map(|g| g["Name"].as_str().unwrap()).collect();
    assert_eq!(genres, ["Animation", "Comedy", "Drama"]);
    filters["Genres"].as_array().unwrap().iter().for_each(|g| shapes::check("NameGuidPair", g));
    assert_eq!(filters["Tags"], json!(["Office"]));
    let audio = &filters["AudioLanguages"].as_array().unwrap()[0];
    shapes::check("NameValuePair", audio);
    assert_eq!((audio["Name"].as_str(), audio["Value"].as_str()), (Some("English"), Some("eng")));
    let subtitles: Vec<&str> =
        filters["SubtitleLanguages"].as_array().unwrap().iter().map(|l| l["Value"].as_str().unwrap()).collect();
    assert_eq!(subtitles, ["eng", "fre", "ita"]);
    let drama = filters["Genres"][2]["Id"].as_str().unwrap().to_owned();
    let legacy = s.get(&token, &format!("/Items/Filters?userId={user}&parentId={library}")).await;
    shapes::check("QueryFiltersLegacy", &legacy);
    assert_eq!(legacy["OfficialRatings"], json!(["TV-MA", "TV-Y"]));
    assert_eq!(legacy["Years"], json!([2018, 2022]));

    // Each filter, pushed down, as Swiftfin's library sends them.
    let shows = |filter: &str| {
        format!(
            "/Items?enableUserData=true&fields={FIELDS}&includeItemTypes=Series&recursive=true&parentId={library}\
             &sortBy=SortName&sortOrder=Ascending&{filter}"
        )
    };
    for (filter, expected) in [
        ("genres=Drama", &["Severance"][..]),
        ("genres=Drama|Animation", &["Bluey", "Severance"]),
        ("genres=Drama&genres=Animation", &["Bluey", "Severance"]),
        (&format!("genreIds={drama}"), &["Severance"]),
        // A genre by id and by name: both.
        (&format!("genreIds={drama}&genres=Animation"), &[]),
        ("genreIds=nonsense", &[]),
        ("tags=Office", &["Severance"]),
        ("years=2018", &["Bluey"]),
        ("officialRatings=TV-Y", &["Bluey"]),
        ("audioLanguages=eng", &["Bluey", "Severance"]),
        ("subtitleLanguages=ita", &["Severance"]),
        ("nameStartsWith=s", &["Severance"]),
        ("nameLessThan=c", &["Bluey"]),
        ("nameStartsWithOrGreater=c", &["Severance"]),
        (&format!("excludeItemIds={}", hex(bluey)), &["Severance"]),
        ("isSeries=true", &["Bluey", "Severance"]),
        ("isMovie=true", &[]),
        // By genre, as the guide judges programs: Bluey is animation.
        ("isKids=true", &["Bluey"]),
        ("isKids=true&genres=Drama", &[]),
        ("isNews=true", &[]),
        ("isSports=true", &[]),
        ("genres=Western", &[]),
        ("audioLanguages=jpn", &[]),
    ] {
        assert_eq!(names(&s.items(&token, &shows(filter)).await), expected, "{filter}");
    }

    // Works named by `Ids` are kept by the filters only the catalog's query
    // answers, as it keeps them.
    let named = |filter: &str| format!("/Items?ids={},{}&sortBy=SortName&{filter}", hex(severance), hex(bluey));
    for (filter, expected) in [
        ("genres=Drama", &["Severance"][..]),
        (&format!("genreIds={drama}"), &["Severance"]),
        ("genres=Drama|Animation", &["Bluey", "Severance"]),
        ("tags=Office", &["Severance"]),
        ("genres=Western", &[]),
        ("isKids=true", &["Bluey"]),
        ("isNews=true", &[]),
        ("", &["Bluey", "Severance"]),
    ] {
        assert_eq!(names(&s.items(&token, &named(filter)).await), expected, "ids and {filter}");
    }

    // Counts: a double file's second episode isn't one, and a count alone
    // (`Limit=0`) is the count.
    for limit in [0, 2] {
        let uri = format!("/Items?parentId={library}&recursive=true&includeItemTypes=Episode&limit={limit}");
        let answer = s.get(&token, &uri).await;
        assert_eq!(answer["TotalRecordCount"], 5, "{uri}");
        assert_eq!(answer["Items"].as_array().unwrap().len(), limit);
    }

    // Sorts: by rating, by year, and random pages that don't repeat with
    // what's been shown left out, as the shuffle queue asks.
    let uri = shows("").replace("sortBy=SortName&sortOrder=Ascending", "sortBy=ProductionYear&sortOrder=Descending");
    assert_eq!(names(&s.items(&token, &uri).await), ["Severance", "Bluey"]);
    let uri = format!(
        "/Items?recursive=true&parentId={library}&includeItemTypes=Episode,Movie,Video,MusicVideo,Trailer\
         &isMissing=false&sortBy=Random&limit=2&userId={user}"
    );
    let mut seen: Vec<String> = Vec::new();
    loop {
        let excluded = if seen.is_empty() { String::new() } else { format!("&excludeItemIds={}", seen.join(",")) };
        let page = s.items(&token, &format!("{uri}{excluded}")).await;
        if page.is_empty() {
            break;
        }
        for item in page {
            let id = item["Id"].as_str().unwrap().to_owned();
            assert!(!seen.contains(&id), "{id} again");
            seen.push(id);
        }
    }
    assert_eq!(seen.len(), 5, "every episode with a file, a double file once");
    // A show every episode here of is played sorts as played.
    let xylophone = work(&s.db, "episode", "Magic Xylophone").await;
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(xylophone)), None, Some(&token)).await;
    let uri = shows("").replace("sortBy=SortName&sortOrder=Ascending", "sortBy=IsPlayed&sortOrder=Descending");
    assert_eq!(names(&s.items(&token, &uri).await), ["Bluey", "Severance"]);
    let uri = shows("").replace("sortBy=SortName&sortOrder=Ascending", "sortBy=IsPlayed&sortOrder=Ascending");
    assert_eq!(names(&s.items(&token, &uri).await), ["Severance", "Bluey"]);
    let one = s.items(&token, "/Items?includeItemTypes=Series&recursive=true&sortBy=Random&limit=1").await;
    assert_eq!(one.len(), 1);

    // Fields: genres, studios, people with their ids, and the rating.
    let uri = format!("/Users/{user}/Items/{}?fields=People,Genres,Studios,Taglines", hex(severance));
    let opened = s.get(&token, &uri).await;
    check_item(&opened);
    assert_eq!(opened["Genres"], json!(["Drama", "Comedy"]));
    assert_eq!(opened["GenreItems"][0]["Id"], drama.as_str());
    assert_eq!(opened["OfficialRating"], "TV-MA");
    let people = opened["People"].as_array().unwrap();
    people.iter().for_each(|p| shapes::check("BaseItemPerson", p));
    let adam = people.iter().find(|p| p["Name"] == "Adam Scott").unwrap();
    assert_eq!((adam["Type"].as_str(), adam["Role"].as_str()), (Some("Actor"), Some("Mark Scout")));
    assert!(people.iter().any(|p| p["Name"] == "Dan Erickson" && p["Type"] == "Creator"));
    let adam = adam["Id"].as_str().unwrap().to_owned();

    // People: found by name, opened, and their films and shows.
    let found = s.items(&token, "/Persons?searchTerm=adam&limit=20&startIndex=0").await;
    assert_eq!(names(&found), ["Adam Scott"]);
    assert_eq!(found[0]["Type"], "Person");
    let person = s.get(&token, &format!("/Users/{user}/Items/{adam}")).await;
    check_item(&person);
    assert_eq!((person["Name"].as_str(), person["Type"].as_str()), (Some("Adam Scott"), Some("Person")));
    let uri = format!("/Items?personIds={adam}&recursive=true&includeItemTypes=Movie,Series,Episode&userId={user}");
    assert_eq!(names(&s.items(&token, &uri).await), ["Severance"]);
    assert!(s.items(&token, "/Persons?searchTerm=nobody").await.is_empty());

    // More like it: Bluey shares a genre.
    let similar = s.items(&token, &format!("/Items/{}/Similar?limit=12&userId={user}", hex(severance))).await;
    assert_eq!(names(&similar), ["Bluey"]);
    let none = s.get(&token, &format!("/Items/{}/Similar?limit=0", hex(severance))).await;
    assert_eq!((&none["Items"], &none["TotalRecordCount"]), (&json!([]), &json!(0)), "as many as are listed");
    // Extras and trailers: the catalog has none.
    for path in ["SpecialFeatures", "LocalTrailers"] {
        let none = s.get(&token, &format!("/Users/{user}/Items/{}/{path}", hex(severance))).await;
        assert_eq!(none, json!([]), "{path}");
    }

    // Search, type by type, as Swiftfin's search page sends it.
    let search = |kind: &str, term: &str| {
        format!(
            "/Items?includeItemTypes={kind}&searchTerm={term}&recursive=true&limit=20&enableUserData=true\
             &fields={FIELDS}&userId={user}"
        )
    };
    assert_eq!(names(&s.items(&token, &search("Series", "sev")).await), ["Severance"]);
    assert_eq!(names(&s.items(&token, &search("Episode", "loop")).await), ["Half Loop"]);
    // A double file's second is found as the file's item: by its title, and
    // by someone credited on it alone.
    assert_eq!(names(&s.items(&token, &search("Episode", "you%20you")).await), ["In Perpetuity"]);
    let fourth = work(&s.db, "episode", "The You You Are").await;
    let guest = Uuid::parse_str(&adam).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO credits (work_id, person_id, role, character, position, source)
         VALUES (?1, ?2, 'actor', 'Guest', 0, 'provider')",
    )
    .bind(fourth)
    .bind(guest)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let uri = format!("/Items?personIds={adam}&recursive=true&includeItemTypes=Episode&userId={user}");
    assert_eq!(names(&s.items(&token, &uri).await), ["In Perpetuity"]);
    for kind in ["Movie", "BoxSet", "TvChannel", "LiveTvProgram"] {
        assert!(s.items(&token, &search(kind, "sev")).await.is_empty(), "{kind}");
    }

    // A member profile doesn't see labels, even with no limits: the Tags
    // filter answers none, and the filters list none.
    let profile = Uuid::parse_str(&user).unwrap();
    run(&s.db, "UPDATE profiles SET role = 3, main = 0 WHERE id = ?1", profile).await;
    assert!(s.items(&token, &shows("tags=Office")).await.is_empty());
    let filters = s.get(&token, &format!("/Items/Filters2?parentId={library}")).await;
    assert_eq!(filters["Tags"], json!([]));
    // An age limit hides Severance from every filter and its person.
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
    for filter in ["genres=Drama", "subtitleLanguages=ita", "officialRatings=TV-MA"] {
        assert!(s.items(&token, &shows(filter)).await.is_empty(), "{filter}");
    }
    let legacy = s.get(&token, &format!("/Items/Filters?parentId={library}")).await;
    assert_eq!(legacy["OfficialRatings"], json!(["TV-Y"]));
    let filters = s.get(&token, &format!("/Items/Filters2?parentId={library}")).await;
    assert!(filters["SubtitleLanguages"].as_array().unwrap().iter().all(|l| l["Value"] != "ita"));
    assert!(s.items(&token, "/Persons?searchTerm=adam").await.is_empty());
    let hidden = s.send(Method::GET, &format!("/Items/{adam}"), None, Some(&token)).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let uri = format!("/Items?personIds={adam}&recursive=true&includeItemTypes=Series");
    assert!(s.items(&token, &uri).await.is_empty());
    assert!(s.items(&token, &format!("/Items/{}/Similar", hex(bluey))).await.is_empty());
}

#[tokio::test]
async fn swiftfin_changes_the_password_and_reads_the_rest_of_its_settings() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (other, _) = s.sign_in().await;

    // Languages, the user's picture, the splash screen, Next up without
    // rewatching.
    let cultures = s.get(&token, "/Localization/Cultures").await;
    let cultures = cultures.as_array().unwrap();
    cultures.iter().for_each(|c| shapes::check("CultureDto", c));
    let french = cultures.iter().find(|c| c["TwoLetterISOLanguageName"] == "fr").unwrap();
    assert_eq!(french["ThreeLetterISOLanguageNames"], json!(["fra", "fre"]));
    let me = s.get(&token, &format!("/Users/{user}")).await;
    shapes::check("UserDto", &me);
    assert!(me.get("PrimaryImageTag").is_none(), "no picture");
    let picture = s.send(Method::GET, &format!("/UserImage?userId={user}"), None, Some(&token)).await;
    assert_eq!(picture.status(), StatusCode::NOT_FOUND);
    let profile = Uuid::parse_str(&user).unwrap();
    let face = png(256, 256, 9);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO profile_pictures (profile_id, bytes, content_type, updated) VALUES (?1, ?2, 'image/png', 1795000000000)")
        .bind(profile)
        .bind(&face)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let me = s.get(&token, "/Users/Me").await;
    let tag = me["PrimaryImageTag"].as_str().unwrap();
    let others = s.get(&other, "/Users/Me").await["PrimaryImageTag"].as_str().unwrap().to_owned();
    assert_ne!(tag, others, "each sign-in is given its own tag");
    let picture = s.send(Method::GET, &format!("/UserImage?userId={user}&tag={tag}"), None, Some(&token)).await;
    assert_eq!(picture.status(), StatusCode::OK);
    assert_eq!(bytes(picture).await, face);
    // Its image loader sends no token: the tag it was given opens it, and
    // nothing else does.
    let picture = s.send(Method::GET, &format!("/UserImage?userId={user}&tag={tag}"), None, None).await;
    assert_eq!(bytes(picture).await, face);
    for uri in [format!("/UserImage?userId={user}"), format!("/UserImage?userId={user}&tag=1795000000000")] {
        assert_eq!(s.send(Method::GET, &uri, None, None).await.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    let stranger = format!("/UserImage?userId={}", hex(Uuid::from_u128(7)));
    assert_eq!(s.send(Method::GET, &stranger, None, Some(&token)).await.status(), StatusCode::NOT_FOUND);
    let splash = s.send(Method::GET, "/Branding/Splashscreen", None, Some(&token)).await;
    assert_eq!(splash.status(), StatusCode::NOT_FOUND, "its branding says there's none");
    assert!(s.items(&token, "/Shows/NextUp?enableRewatching=false&limit=20").await.is_empty());

    // The password (`UpdateUserPassword`): the current one first, the new
    // one by the server's rules.
    let change = |current: &str, new: &str| json!({ "CurrentPw": current, "NewPw": new });
    let uri = format!("/Users/Password?userId={user}");
    let wrong = s.send(Method::POST, &uri, Some(change("wrong password", "a new long password")), Some(&token)).await;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    let weak = s.send(Method::POST, &uri, Some(change(PASSWORD, "short")), Some(&token)).await;
    assert_eq!(weak.status(), StatusCode::BAD_REQUEST);
    let elsewhere = format!("/Users/Password?userId={}", hex(Uuid::from_u128(7)));
    let refused = s.send(Method::POST, &elsewhere, Some(change(PASSWORD, "a new long password")), Some(&token)).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    let changed = s.send(Method::POST, &uri, Some(change(PASSWORD, "a new long password")), Some(&token)).await;
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);
    // This app stays signed in; every other ends.
    assert_eq!(s.send(Method::GET, "/Users/Me", None, Some(&token)).await.status(), StatusCode::OK);
    assert_eq!(s.send(Method::GET, "/Users/Me", None, Some(&other)).await.status(), StatusCode::UNAUTHORIZED);
    // The tag given to the sign-in that ended opens nothing now; this one's still does.
    let ended = s.send(Method::GET, &format!("/UserImage?userId={user}&tag={others}"), None, None).await;
    assert_eq!(ended.status(), StatusCode::NOT_FOUND);
    let kept = s.send(Method::GET, &format!("/UserImage?userId={user}&tag={tag}"), None, None).await;
    assert_eq!(kept.status(), StatusCode::OK);
    let old = json!({ "Username": "sam", "Pw": PASSWORD });
    let signed = s.send(Method::POST, "/Users/AuthenticateByName", Some(old), None).await;
    assert_eq!(signed.status(), StatusCode::UNAUTHORIZED);
    let new = json!({ "Username": "sam", "Pw": "a new long password" });
    let signed = s.send(Method::POST, "/Users/AuthenticateByName", Some(new), None).await;
    assert_eq!(signed.status(), StatusCode::OK);

    // A profile that isn't the account's main one can't change it.
    run(&s.db, "UPDATE profiles SET main = 0 WHERE id = ?1", profile).await;
    let refused =
        s.send(Method::POST, &uri, Some(change("a new long password", "another long one")), Some(&token)).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_retry_with_copies_turned_off_converts_them_and_says_so_in_its_address() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let opened = s.get(&token, &format!("/Items/{}?userId={user}", hex(first))).await;
    let source_id = opened["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
    // AVPlayer plays the file as it is, with no subtitles.
    let info = s.playback_info(&token, &user, first, &source_id, avplayer_profile(), -1).await;
    assert_eq!(info["MediaSources"][0]["SupportsDirectPlay"], true);

    // jellyfin-web's retries after an error: the video converted, then the
    // sound too; each says how far it has gone in the stream's address.
    let retry = async |query: &str| {
        let body = json!({
            "DeviceProfile": avplayer_profile(), "UserId": user, "AudioStreamIndex": 1,
            "SubtitleStreamIndex": -1, "MediaSourceId": source_id,
        });
        let uri = format!("/Items/{}/PlaybackInfo?{query}", hex(first));
        let answer = s.send(Method::POST, &uri, Some(body), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let info = json(answer).await;
        let played = info["MediaSources"][0].clone();
        assert_eq!(
            (played["SupportsDirectPlay"].as_bool(), played["SupportsDirectStream"].as_bool()),
            (Some(false), Some(false))
        );
        let job = s.transcoder.jobs.lock().unwrap().last().unwrap().1.clone();
        (played["TranscodingUrl"].as_str().unwrap().to_owned(), job)
    };
    let (url, job) = retry("AllowVideoStreamCopy=false").await;
    assert!(
        url.starts_with(&format!("/videos/{}/hls1/", hex(first))) && url.ends_with("?AllowVideoStreamCopy=false"),
        "{url}"
    );
    assert_eq!(job.video.map(|v| v.mode), Some(VideoMode::Transcode));
    assert_eq!(job.audio.map(|a| a.mode), Some(AudioMode::Copy), "the sound plays on as it is");

    let (url, job) = retry("AllowVideoStreamCopy=false&AllowAudioStreamCopy=false").await;
    assert!(url.ends_with("?AllowVideoStreamCopy=false&AllowAudioStreamCopy=false"), "{url}");
    assert_eq!(job.video.map(|v| v.mode), Some(VideoMode::Transcode));
    let audio = job.audio.unwrap();
    assert_eq!((audio.mode, audio.codec), (AudioMode::Transcode, AudioCodec::Aac));

    // The sound alone, in a stream: the video copied, the sound converted.
    // (Whether the file plays as it is stays up to EnableDirectPlay, as in
    // Jellyfin.)
    let (url, job) = retry("EnableDirectPlay=false&AllowAudioStreamCopy=false").await;
    assert!(url.ends_with("?AllowAudioStreamCopy=false"), "{url}");
    assert_eq!(job.video.map(|v| v.mode), Some(VideoMode::Copy));
    assert_eq!(job.audio.map(|a| a.mode), Some(AudioMode::Transcode));
}

/// What an app is sent counts for its profile and device, its stream too,
/// which it fetches without its token (Activity's network).
#[tokio::test]
async fn what_swiftfin_is_sent_counts_for_its_profile_and_device() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let episode = work(&s.db, "episode", "Good News About Hell").await;
    let traffic = playback::Traffic::new();
    let home: std::net::IpAddr = "192.168.1.30".parse().unwrap();

    let (views, counter) = traffic
        .open(Some(home), None, s.send(Method::GET, &format!("/UserViews?userId={user}"), None, Some(&token)))
        .await;
    assert_eq!(views.status(), StatusCode::OK);
    counter.add(100);
    let clients = traffic.clients(&HashMap::new());
    drop(counter);
    let (app, _) = clients.into_iter().next().unwrap();
    let profile = app.profile.expect("its token's profile");
    let device = app.device.clone().expect("its device");
    assert_eq!((device.kind, device.name.as_str()), (playback::ClientKind::Jellyfin, "Apple TV"));
    assert_eq!(device.app.as_deref(), Some("Swiftfin tvOS 1.3.0"));

    let uri = format!("/Items/{}/PlaybackInfo?UserId={user}", hex(episode));
    let info = json(s.send(Method::POST, &uri, Some(json!({})), Some(&token)).await).await;
    let source = info["MediaSources"][0]["Id"].as_str().unwrap();
    let play = info["PlaySessionId"].as_str().unwrap();
    let stream = format!("/Videos/{}/stream?Static=true&MediaSourceId={source}&PlaySessionId={play}", hex(episode));
    let (stream, counter) = traffic.open(Some(home), None, s.send(Method::GET, &stream, None, None)).await;
    assert_eq!(stream.status(), StatusCode::OK);
    counter.add(5);
    // The session's profile and device, with no token: the app's line.
    assert_eq!(traffic.clients(&HashMap::new()).get(&app), Some(&105), "{profile}");
}

/// Makes Sam a member under `limits`.
pub(crate) async fn limit(s: &Server, user: &str, limits: limits::Limits) {
    let profile = Uuid::parse_str(user).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3 WHERE id = ?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.limits.set(profile, limits).await.unwrap();
}

pub(crate) fn hiding(label: &str) -> limits::Limits {
    limits::Limits { hidden: vec![label.to_owned()], ..limits::Limits::default() }
}

#[tokio::test]
async fn a_show_is_played_sorted_and_filtered_by_the_episodes_its_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let library = hex(s.library);
    let severance = work(&s.db, "show", "Severance").await;
    // Severance's first episode, labelled to be hidden, with the only
    // Italian subtitle; the rest of its first season here, watched.
    let first = work(&s.db, "episode", "Good News About Hell").await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", first).await;
    run(
        &s.db,
        "INSERT INTO file_tracks (file_id, stream, kind, codec, language)
         SELECT cp.file_id, 9, 'subtitle', 'subrip', 'ita' FROM copy_parts cp JOIN copies c ON c.id = cp.copy_id
         WHERE c.work_id = ?1",
        first,
    )
    .await;
    for title in ["Half Loop", "In Perpetuity", "The You You Are"] {
        let episode = work(&s.db, "episode", title).await;
        s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(episode)), None, Some(&token)).await;
    }
    limit(&s, &user, hiding("Gore")).await;

    // Played, as its badge says, so it sorts as played.
    let opened = s.get(&token, &format!("/Users/{user}/Items/{}", hex(severance))).await;
    assert_eq!(opened["UserData"]["Played"], true, "{opened}");
    let shows = |sort: &str| {
        format!("/Items?includeItemTypes=Series&recursive=true&parentId={library}&sortBy=IsPlayed&sortOrder={sort}")
    };
    assert_eq!(names(&s.items(&token, &shows("Descending")).await), ["Severance", "Bluey"]);
    assert_eq!(names(&s.items(&token, &shows("Ascending")).await), ["Bluey", "Severance"]);
    // Kept by being played and sorted by it at once, from the same counts.
    let both = format!("{}&isPlayed=true", shows("Descending"));
    assert_eq!(names(&s.items(&token, &both).await), ["Severance"]);
    let both = format!("{}&filters=IsUnplayed", shows("Descending"));
    assert_eq!(names(&s.items(&token, &both).await), ["Bluey"]);
    // As are shows named by id, gathered rather than queried.
    let bluey = work(&s.db, "show", "Bluey").await;
    let named = format!("/Items?ids={},{}&isPlayed=true&sortBy=IsPlayed", hex(bluey), hex(severance));
    assert_eq!(names(&s.items(&token, &named).await), ["Severance"]);
    let named = format!("/Items?ids={},{}&sortBy=IsPlayed&sortOrder=Descending", hex(bluey), hex(severance));
    assert_eq!(names(&s.items(&token, &named).await), ["Severance", "Bluey"]);
    // Its seasons, sorted here, by their episodes too: the first played.
    let seasons =
        s.items(&token, &format!("/Items?parentId={}&sortBy=IsPlayed&sortOrder=Descending", hex(severance))).await;
    assert_eq!(seasons[0]["IndexNumber"], 1, "{seasons:?}");
    assert_eq!(seasons[0]["UserData"]["Played"], true, "{seasons:?}");

    // The hidden episode's subtitle language neither finds the show nor
    // is offered.
    let uri = format!("/Items?includeItemTypes=Series&recursive=true&parentId={library}&subtitleLanguages=ita");
    assert!(s.items(&token, &uri).await.is_empty());
    let uri = format!("/Items/Filters2?userId={user}&parentId={library}&includeItemTypes=Series&isRecursive=true");
    let filters = s.get(&token, &uri).await;
    let subtitles: Vec<&str> =
        filters["SubtitleLanguages"].as_array().unwrap().iter().map(|l| l["Value"].as_str().unwrap()).collect();
    assert!(!subtitles.contains(&"ita"), "{subtitles:?}");
}

/// A rule about what's been watched, in a collection or a playlist, holds
/// what the show's badge says: by the episodes the profile sees.
#[tokio::test]
async fn a_rule_about_watching_judges_a_show_by_the_episodes_its_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", first).await;
    for title in ["Half Loop", "In Perpetuity", "The You You Are"] {
        let episode = work(&s.db, "episode", title).await;
        s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(episode)), None, Some(&token)).await;
    }
    let profile = Uuid::parse_str(&user).unwrap();
    let mut lists = Vec::new();
    for (title, state) in [("Finished", "watched"), ("Part way", "in_progress")] {
        let rule = json!({ "version": 1, "kind": "show",
            "match": { "all": [{ "field": "watch_state", "op": "is", "values": [state] }] } });
        let rule = catalog::SmartRule::parse(&rule).unwrap();
        let playlist =
            s.catalog.add_playlist(&catalog::Access::everything(), profile, title, Some(&rule), &[]).await.unwrap();
        let new = catalog::NewCollection {
            library: s.library,
            title: title.into(),
            summary: None,
            rule: Some(rule),
            works: Vec::new(),
            builtin: None,
            kept_by: None,
        };
        let collection = s.catalog.add_collection(new).await.unwrap();
        lists.push([
            format!("/Items?parentId={}", hex(collection.id)),
            format!("/Playlists/{}/Items?userId={user}", hex(playlist.id)),
        ]);
    }
    let severance = format!("/Users/{user}/Items/{}", hex(work(&s.db, "show", "Severance").await));
    // Seeing the first episode, not watched, the show is part way; with it
    // hidden, it's finished.
    for (hidden, holds) in [(false, 1), (true, 0)] {
        if hidden {
            limit(&s, &user, hiding("Gore")).await;
        }
        assert_eq!(s.get(&token, &severance).await["UserData"]["Played"], hidden, "its badge");
        for (n, uris) in lists.iter().enumerate() {
            for uri in uris {
                let items = s.items(&token, uri).await;
                let found = names(&items);
                assert_eq!(!found.is_empty(), n == holds, "{uri} with the label hidden: {hidden}: {found:?}");
            }
        }
    }
}

#[tokio::test]
async fn shows_are_ordered_by_what_was_done_on_episodes_the_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let fourth = work(&s.db, "episode", "The You You Are").await;
    let xylophone = work(&s.db, "episode", "Magic Xylophone").await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", fourth).await;
    // Severance begun, then Bluey played part way, then the episode the
    // profile won't see played part way, last of all.
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(first)), None, Some(&token)).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(&token, &user, xylophone, 330_000).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(&token, &user, fourth, 330_000).await;

    let catalog = catalog::Catalog::new(Context::new(s.clock.clone(), Arc::new(SeededRandom::new(1))), s.db.clone());
    // The access a member's limit hiding the label gives (a test of its
    // own holds the limits to their rules).
    let access = catalog::Access::new(None, vec![catalog::Rule { hidden: vec!["Gore".into()], ..Default::default() }]);
    let profile = Uuid::parse_str(&user).unwrap();
    let watching: Vec<Uuid> =
        catalog.shows_watching(&access, profile, 10).await.unwrap().into_iter().map(|(show, _)| show).collect();
    assert_eq!(watching, [bluey, severance]);
    // Continue Watching reads Bluey first, so a single card is Bluey's.
    let cards = catalog.continue_watching(&access, &access, profile, 1).await.unwrap();
    assert_eq!(cards.iter().map(|c| c.work).collect::<Vec<_>>(), [xylophone]);

    // Sorted by when they were last played, Bluey's is the later.
    let sorted = |sort| catalog::WorksQuery {
        kinds: vec!["show".into()],
        profile: Some(profile),
        sort,
        descending: true,
        limit: 10,
        ..catalog::WorksQuery::default()
    };
    let shows = |page: catalog::QueriedPage| page.items.into_iter().map(|w| w.id).collect::<Vec<_>>();
    let page = catalog.query_works(&access, &sorted(catalog::WorksSort::LastPlayed)).await.unwrap();
    assert_eq!(shows(page), [bluey, severance]);
    // And by how often: the hidden episode's plays don't count.
    let times = |episode: Uuid, times: i64| {
        let db = s.db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query(
                "INSERT INTO work_states (profile_id, work_id, times_watched, seq) VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT (profile_id, work_id) DO UPDATE SET times_watched = excluded.times_watched",
            )
            .bind(profile)
            .bind(episode)
            .bind(times)
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
    };
    times(xylophone, 2).await;
    times(fourth, 5).await;
    let page = catalog.query_works(&access, &sorted(catalog::WorksSort::TimesWatched)).await.unwrap();
    assert_eq!(shows(page), [bluey, severance]);
    // The same for shows named by id, gathered rather than queried, by
    // their episodes the profile sees, not their own rows.
    limit(&s, &user, hiding("Gore")).await;
    for sort in ["DatePlayed", "PlayCount"] {
        let named = format!("/Items?ids={},{}&sortBy={sort}&sortOrder=Descending", hex(severance), hex(bluey));
        assert_eq!(names(&s.items(&token, &named).await), ["Bluey", "Severance"], "{sort}");
    }

    // With the episode it saw undone, Severance is begun only on the
    // hidden one: not started, as far as the profile can tell.
    run(&s.db, "DELETE FROM work_states WHERE work_id = ?1", first).await;
    let started = catalog::WorksFilter { watch: Some((profile, catalog::WatchStatus::Started)), ..Default::default() };
    let page = catalog.library_works_filtered(&access, s.library, None, 10, &started).await.unwrap();
    assert_eq!(page.items.iter().map(|w| w.id).collect::<Vec<_>>(), [bluey]);
    assert_eq!(page.total, 1);
    let not_started =
        catalog::WorksFilter { watch: Some((profile, catalog::WatchStatus::NotStarted)), ..Default::default() };
    let page = catalog.library_works_filtered(&access, s.library, None, 10, &not_started).await.unwrap();
    assert_eq!(page.items.iter().map(|w| w.id).collect::<Vec<_>>(), [severance]);
}

/// The file of `episode`'s one copy.
async fn file_of(db: &db::Db, episode: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT p.file_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE c.work_id = ?")
        .bind(episode)
        .fetch_one(db.read())
        .await
        .unwrap()
}

/// Keeps a marker on `file`, as moving in from Plex does.
pub(crate) async fn mark(db: &db::Db, file: Uuid, kind: &str, start: i64, end: i64) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(r#"INSERT INTO markers (file_id, kind, start, "end", source) VALUES (?1, ?2, ?3, ?4, 'plex')"#)
        .bind(file)
        .bind(kind)
        .bind(start)
        .bind(end)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn swiftfin_is_given_the_intro_and_credits_to_skip_and_a_stop_in_the_credits_is_watched() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let file = file_of(&s.db, first).await;
    mark(&s.db, file, "intro", 60_000, 150_000).await;
    mark(&s.db, file, "credits", 1_300_000, 1_500_000).await;
    mark(&s.db, file, "commercial", 600_000, 700_000).await;

    // Swiftfin asks for every type, and offers to skip intros and outros.
    let segments = s.get(&token, &format!("/MediaSegments/{}", hex(first))).await;
    shapes::check("MediaSegmentDtoQueryResult", &segments);
    let items = segments["Items"].as_array().unwrap();
    for item in items {
        shapes::check("MediaSegmentDto", item);
        assert_eq!(item["ItemId"], hex(first));
    }
    let shown: Vec<(&str, i64, i64)> = items
        .iter()
        .map(|i| (i["Type"].as_str().unwrap(), i["StartTicks"].as_i64().unwrap(), i["EndTicks"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Intro", 60_000 * TICKS_PER_MS, 150_000 * TICKS_PER_MS),
            ("Outro", 1_300_000 * TICKS_PER_MS, 1_500_000 * TICKS_PER_MS)
        ]
    );
    assert_eq!(segments["TotalRecordCount"], 2);
    assert_ne!(items[0]["Id"], items[1]["Id"]);
    let again = s.get(&token, &format!("/MediaSegments/{}", hex(first))).await;
    assert_eq!(again["Items"][0]["Id"], items[0]["Id"], "the same marker keeps its id");
    // Other apps name the types, repeated or joined, in any case.
    for query in ["includeSegmentTypes=Outro", "includeSegmentTypes=outro&includeSegmentTypes=Recap"] {
        let only = s.get(&token, &format!("/MediaSegments/{}?{query}", hex(first))).await;
        let types: Vec<&str> = only["Items"].as_array().unwrap().iter().map(|i| i["Type"].as_str().unwrap()).collect();
        assert_eq!(types, ["Outro"], "{query}");
    }
    let both = s.get(&token, &format!("/MediaSegments/{}?includeSegmentTypes=Intro,Outro", hex(first))).await;
    assert_eq!(both["TotalRecordCount"], 2);

    // Stopped in the credits, before 90 %: watched.
    assert!(!watched(&s.db, first).await);
    s.play(&token, &user, first, 1_320_000).await;
    assert!(watched(&s.db, first).await, "a stop past the credits marker is watched");

    // A work the profile's limits hide has none, as an item that isn't
    // there, or isn't a work (a channel), has none.
    let severance = work(&s.db, "show", "Severance").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')")
        .bind(severance)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    limit(&s, &user, hiding("scary")).await;
    for id in [hex(first), hex(Uuid::from_u128(9)), "not-an-id".to_owned()] {
        let none = s.get(&token, &format!("/MediaSegments/{id}")).await;
        shapes::check("MediaSegmentDtoQueryResult", &none);
        assert_eq!(none["Items"], json!([]), "{id}");
    }
}

#[tokio::test]
async fn swiftfin_reads_seek_previews_once_made_and_fetches_their_sheets() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let second = work(&s.db, "episode", "Half Loop").await;
    let item = |id: Uuid| format!("/Users/{user}/Items/{}", hex(id));
    // None made: no `Trickplay`, and no sheets.
    let read = s.get(&token, &item(first)).await;
    check_item(&read);
    assert!(read.get("Trickplay").is_none_or(Value::is_null), "{read}");

    // A set made for the first episode's file, kept where the job keeps it.
    let file = file_of(&s.db, first).await;
    let key = s.catalog.file_to_preview(file, 1).await.unwrap().unwrap().key();
    let folder = s.playback.previews().unwrap().folder(&key);
    std::fs::create_dir_all(&folder).unwrap();
    for n in 0..2 {
        std::fs::write(folder.join(format!("{n}.jpg")), vec![n as u8; 1000]).unwrap();
    }
    let made = catalog::PreviewsMade {
        version: 1,
        width: 320,
        height: 180,
        interval_ms: 10_000,
        columns: 10,
        rows: 10,
        count: 150,
        sheets: 2,
        bytes: 2000,
    };
    s.catalog.previews_made(&key, &made).await.unwrap();

    // Swiftfin reads them by the playing source's id, then the width.
    let read = s.get(&token, &item(first)).await;
    check_item(&read);
    let source = read["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
    let info = &read["Trickplay"][&source]["320"];
    shapes::check("TrickplayInfoDto", info);
    assert_eq!(
        (info["Width"].as_i64(), info["Height"].as_i64(), info["TileWidth"].as_i64(), info["TileHeight"].as_i64()),
        (Some(320), Some(180), Some(10), Some(10))
    );
    assert_eq!((info["ThumbnailCount"].as_i64(), info["Interval"].as_i64()), (Some(150), Some(10_000)));
    assert!(info["Bandwidth"].as_i64().unwrap() > 0);
    // Lists give them only when asked for.
    let episodes =
        format!("/Shows/{}/Episodes?UserId={user}&Fields=Trickplay", hex(work(&s.db, "show", "Severance").await));
    let listed = s.items(&token, &episodes).await;
    let listed = listed.iter().find(|e| e["Id"] == hex(first)).unwrap();
    assert!(listed["Trickplay"][&source]["320"].is_object(), "{listed}");
    let episodes = format!("/Shows/{}/Episodes?UserId={user}", hex(work(&s.db, "show", "Severance").await));
    let listed = s.items(&token, &episodes).await;
    assert!(listed.iter().all(|e| e.get("Trickplay").is_none_or(Value::is_null)));

    // A sheet, by index, as Swiftfin fetches it.
    let sheet = format!("/Videos/{}/Trickplay/320/1.jpg?MediaSourceId={source}", hex(first));
    let fetched = s.send(Method::GET, &sheet, None, Some(&token)).await;
    assert_eq!(fetched.status(), StatusCode::OK);
    assert_eq!(fetched.headers()["content-type"], "image/jpeg");
    assert_eq!(fetched.headers()["cache-control"], "private, no-cache");
    let tag = fetched.headers()["etag"].to_str().unwrap().to_owned();
    assert_eq!(bytes(fetched).await, vec![1u8; 1000]);
    // Asked again with its tag, unchanged: not sent again.
    let again = Request::builder()
        .uri(&sheet)
        .header("authorization", format!(r#"{APP}, Token="{token}""#))
        .header("if-none-match", &tag)
        .body(Body::empty())
        .unwrap();
    let again = s.router.clone().oneshot(again).await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    // And with the item's first source when none is said.
    let first_source = format!("/Videos/{}/Trickplay/320/0.jpg", hex(first));
    assert_eq!(s.send(Method::GET, &first_source, None, Some(&token)).await.status(), StatusCode::OK);
    // The image playlist, its images carrying the token.
    let tiles = format!("/Videos/{}/Trickplay/320/tiles.m3u8?MediaSourceId={source}", hex(first));
    let playlist = s.send(Method::GET, &tiles, None, Some(&token)).await;
    assert_eq!(playlist.status(), StatusCode::OK);
    assert_eq!(playlist.headers()["content-type"], "application/x-mpegURL");
    let text = String::from_utf8(bytes(playlist).await).unwrap();
    assert!(text.starts_with("#EXTM3U\n#EXT-X-TARGETDURATION:2\n"), "{text}");
    assert!(text.contains(&format!("1.jpg?MediaSourceId={source}&ApiKey={token}")), "{text}");

    // The second episode's file is the same bytes: it shares the set.
    let shared = format!("/Videos/{}/Trickplay/320/0.jpg", hex(second));
    assert_eq!(s.send(Method::GET, &shared, None, Some(&token)).await.status(), StatusCode::OK);

    // Another width, a sheet past the last, another's source, and no
    // token: none.
    for uri in [
        format!("/Videos/{}/Trickplay/640/0.jpg", hex(first)),
        format!("/Videos/{}/Trickplay/320/2.jpg", hex(first)),
        format!("/Videos/{}/Trickplay/320/0.jpg?MediaSourceId={source}", hex(second)),
        format!("/Videos/{}/Trickplay/320/0.jpg?MediaSourceId=nonsense", hex(first)),
    ] {
        assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    assert_eq!(s.send(Method::GET, &sheet, None, None).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn swiftfin_favorites_are_my_list_and_likes_are_ratings() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let first = season(&s.db, severance, 1).await;
    let episode = work(&s.db, "episode", "Half Loop").await;
    let favorites = "/Items?filters=IsFavorite&includeItemTypes=Movie,Series&recursive=true";
    assert!(s.items(&token, favorites).await.is_empty());

    // A show favorited is in My List; answered with its user data.
    let favorited = s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(severance)), None, Some(&token)).await;
    assert_eq!(favorited.status(), StatusCode::OK);
    let data = json(favorited).await;
    shapes::check("UserItemDataDto", &data);
    assert_eq!(data["IsFavorite"], true, "{data}");
    assert_eq!(names(&s.items(&token, favorites).await), ["Severance"]);
    let profile = Uuid::parse_str(&user).unwrap();
    let listed: Option<i64> =
        sqlx::query_scalar("SELECT listed FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
            .bind(profile)
            .bind(severance)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert!(listed.is_some(), "in the web client's My List too");
    let opened = s.get(&token, &format!("/Users/{user}/Items/{}", hex(severance))).await;
    assert_eq!(opened["UserData"]["IsFavorite"], true);

    // A season can be a favorite outside My List.
    let uri = format!("/Users/{user}/FavoriteItems/{}", hex(first));
    let data = json(s.send(Method::POST, &uri, None, Some(&token)).await).await;
    assert_eq!(data["IsFavorite"], true, "{data}");

    // A like is a rating of 10, a dislike 1; deleting clears it.
    let liked =
        s.send(Method::POST, &format!("/UserItems/{}/Rating?likes=true", hex(episode)), None, Some(&token)).await;
    let data = json(liked).await;
    shapes::check("UserItemDataDto", &data);
    assert_eq!((data["Likes"].clone(), data["Rating"].clone()), (json!(true), json!(10.0)), "{data}");
    let uri = format!("/Users/{user}/Items/{}/Rating?Likes=false", hex(episode));
    let data = json(s.send(Method::POST, &uri, None, Some(&token)).await).await;
    assert_eq!((data["Likes"].clone(), data["Rating"].clone()), (json!(false), json!(1.0)), "{data}");
    let cleared = s.send(Method::DELETE, &format!("/UserItems/{}/Rating", hex(episode)), None, Some(&token)).await;
    let data = json(cleared).await;
    assert!(data.get("Likes").is_none() && data.get("Rating").is_none(), "{data}");
    let unsaid = s.send(Method::POST, &format!("/UserItems/{}/Rating", hex(episode)), None, Some(&token)).await;
    assert_eq!(unsaid.status(), StatusCode::BAD_REQUEST);

    // UserData sets what it names, keys in any case and a rating as text.
    let uri = format!("/UserItems/{}/UserData", hex(episode));
    let body = json!({ "isfavorite": true, "Played": true, "Rating": "8" });
    let data = json(s.send(Method::POST, &uri, Some(body), Some(&token)).await).await;
    shapes::check("UserItemDataDto", &data);
    assert_eq!(data["IsFavorite"], true, "an episode can be a favorite: {data}");
    assert_eq!(
        (data["Played"].clone(), data["Likes"].clone(), data["Rating"].clone()),
        (json!(true), json!(true), json!(8.0))
    );
    assert!(watched(&s.db, episode).await);
    let read = s.get(&token, &format!("/Users/{user}/Items/{}/UserData", hex(episode))).await;
    assert_eq!(read, data);

    // Liked, and in My List or liked, as the filters and sort read them.
    let liked = "/Items?filters=Likes&includeItemTypes=Episode&recursive=true";
    assert_eq!(names(&s.items(&token, liked).await), ["Half Loop"]);
    let either = "/Items?filters=IsFavoriteOrLikes&includeItemTypes=Series,Episode&recursive=true";
    let mut found = s.items(&token, either).await;
    found.sort_by_key(|i| i["Name"].as_str().unwrap().to_owned());
    assert_eq!(names(&found), ["Half Loop", "Severance"]);
    let not = "/Items?isFavorite=false&includeItemTypes=Series&recursive=true";
    assert_eq!(names(&s.items(&token, not).await), ["Bluey"]);
    let sorted = "/Items?includeItemTypes=Series&recursive=true&sortBy=IsFavoriteOrLiked&sortOrder=Descending";
    assert_eq!(names(&s.items(&token, sorted).await)[0], "Severance");

    // Taken out of My List.
    let gone = s.send(Method::DELETE, &format!("/UserFavoriteItems/{}", hex(severance)), None, Some(&token)).await;
    assert_eq!(json(gone).await["IsFavorite"], false);
    assert!(s.items(&token, favorites).await.is_empty());

    // A work the profile's limits hide is found by none of them.
    s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(severance)), None, Some(&token)).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    assert!(s.items(&token, favorites).await.is_empty());
    let hidden = s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(severance)), None, Some(&token)).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn collections_and_playlists_are_box_sets_and_playlists() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let episode = work(&s.db, "episode", "Half Loop").await;
    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    assert!(!names(&views).contains(&"Collections"), "the built-in ones aren't box sets");
    assert!(!names(&views).contains(&"Playlists"), "no playlists yet");

    // A collection made as Jellyfin makes one: by an administrator's token.
    let uri = format!("/Collections?name=Favourites&ids={},{}", hex(bluey), hex(severance));
    let made = s.send(Method::POST, &uri, None, Some(&token)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let made = json(made).await;
    let collection = made["Id"].as_str().unwrap().to_owned();
    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    let view = views.iter().find(|v| v["Name"] == "Collections").unwrap();
    assert_eq!(view["CollectionType"], "boxsets");
    let sets = s.items(&token, &format!("/Items?ParentId={}", view["Id"].as_str().unwrap())).await;
    assert_eq!(names(&sets), ["Favourites"]);
    assert_eq!(sets[0]["Type"], "BoxSet");
    assert_eq!(sets[0]["ChildCount"], 2);
    let found = s.items(&token, "/Items?includeItemTypes=BoxSet&recursive=true&searchTerm=fav").await;
    assert_eq!(names(&found), ["Favourites"]);
    let inside = s.items(&token, &format!("/Items?ParentId={collection}")).await;
    assert_eq!(names(&inside), ["Bluey", "Severance"]);
    let taken = s
        .send(Method::DELETE, &format!("/Collections/{collection}/Items?ids={}", hex(bluey)), None, Some(&token))
        .await;
    assert_eq!(taken.status(), StatusCode::NO_CONTENT);
    assert_eq!(names(&s.items(&token, &format!("/Items?ParentId={collection}")).await), ["Severance"]);
    let opened = s.get(&token, &format!("/Users/{user}/Items/{collection}")).await;
    check_item(&opened);
    assert_eq!(opened["Type"], "BoxSet");
    let kept: String = sqlx::query_scalar("SELECT kept_by_name FROM collections WHERE kept_by IS NOT NULL")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(kept, "Swiftfin tvOS", "kept by the token, named as its app is");

    // A playlist, from a body as Swiftfin sends it.
    let body = json!({ "Name": "Weekend", "Ids": [hex(episode), hex(bluey)], "UserId": user, "MediaType": "Video" });
    let made = s.send(Method::POST, "/Playlists", Some(body), Some(&token)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let playlist = json(made).await["Id"].as_str().unwrap().to_owned();
    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    let view = views.iter().find(|v| v["Name"] == "Playlists").unwrap();
    assert_eq!(view["CollectionType"], "playlists");
    let lists = s.items(&token, &format!("/Items?ParentId={}", view["Id"].as_str().unwrap())).await;
    assert_eq!(lists[0]["Type"], "Playlist");
    let entries = s.items(&token, &format!("/Playlists/{playlist}/Items?userId={user}")).await;
    assert_eq!(names(&entries), ["Half Loop", "Bluey"]);
    let last = entries[1]["PlaylistItemId"].as_str().unwrap().to_owned();
    let moved = s.send(Method::POST, &format!("/Playlists/{playlist}/Items/{last}/Move/0"), None, Some(&token)).await;
    assert_eq!(moved.status(), StatusCode::NO_CONTENT);
    let entries = s.items(&token, &format!("/Playlists/{playlist}/Items")).await;
    assert_eq!(names(&entries), ["Bluey", "Half Loop"]);
    let added =
        s.send(Method::POST, &format!("/Playlists/{playlist}/Items?ids={}", hex(severance)), None, Some(&token)).await;
    assert_eq!(added.status(), StatusCode::NO_CONTENT);
    let dto = s.get(&token, &format!("/Playlists/{playlist}")).await;
    assert_eq!(dto["ItemIds"].as_array().unwrap().len(), 3);
    assert_eq!(dto["OpenAccess"], false);
    let removed =
        s.send(Method::DELETE, &format!("/Playlists/{playlist}/Items?entryIds={last}"), None, Some(&token)).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let entries = s.items(&token, &format!("/Items?ParentId={playlist}")).await;
    assert_eq!(names(&entries), ["Half Loop", "Severance"]);
    let shared =
        s.send(Method::POST, &format!("/Playlists/{playlist}"), Some(json!({ "IsPublic": true })), Some(&token)).await;
    assert_eq!(shared.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn box_sets_are_a_view_of_their_own() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    // Two films of a series, put in the library as the catalog keeps them.
    let films = [film(&s, 91, "Second", 2005).await, film(&s, 90, "First", 2001).await];
    box_set_of(&s, 77, &films).await;

    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    assert!(!names(&views).contains(&"Collections"), "a box set isn't a collection");
    let view = views.iter().find(|v| v["Name"] == "Box sets").unwrap();
    assert_eq!(view["CollectionType"], "boxsets");
    let view = view["Id"].as_str().unwrap().to_owned();
    let sets = s.items(&token, &format!("/Items?ParentId={view}")).await;
    assert_eq!(names(&sets), ["The Films"]);
    assert_eq!(sets[0]["Type"], "BoxSet");
    assert_eq!(sets[0]["ChildCount"], 2);
    let set = sets[0]["Id"].as_str().unwrap().to_owned();
    let films = s.items(&token, &format!("/Items?ParentId={set}")).await;
    assert_eq!(names(&films), ["First", "Second"], "in release order");
    let opened = s.get(&token, &format!("/Users/{user}/Items/{set}")).await;
    check_item(&opened);
    // Read-only: nothing is made in it, and the set isn't changed.
    let made = s.send(Method::POST, &format!("/Collections?name=Mine&parentId={view}"), None, Some(&token)).await;
    assert_eq!(made.status(), StatusCode::FORBIDDEN);
    let added = s
        .send(Method::POST, &format!("/Collections/{set}/Items?ids={}", hex(Uuid::from_u128(90))), None, Some(&token))
        .await;
    assert_eq!(added.status(), StatusCode::FORBIDDEN);
    // Its own poster loads without a token while it's shown.
    let blobs = metadata::Blobs::new(s._dir.path().join("blobs"));
    let hash = blobs.put(jpeg(200, 300)).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO artwork (id, box_set_id, kind, source, blob, width, height, chosen, fetch_tier)
         VALUES (?1, ?2, 'poster', 'owner', ?3, 200, 300, 1, 0)",
    )
    .bind(Uuid::from_u128(0xb5))
    .bind(Uuid::from_u128(77))
    .bind(format!("blob:{hash}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let poster = format!("/Items/{set}/Images/Primary");
    assert_eq!(s.send(Method::GET, &poster, None, None).await.status(), StatusCode::OK);
    // Hidden, it leaves the view, and its pictures load for no one
    // without a token.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE box_sets SET hidden = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let views = s.items(&token, &format!("/UserViews?userId={user}")).await;
    assert!(!names(&views).contains(&"Box sets"), "{views:?}");
    assert_eq!(s.send(Method::GET, &poster, None, None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.send(Method::GET, &poster, None, Some(&token)).await.status(), StatusCode::OK, "an administrator's");
}

/// The hash of `work`'s chosen poster.
pub(crate) async fn poster_of(s: &Server, work: Uuid) -> String {
    let blob: String =
        sqlx::query_scalar("SELECT blob FROM artwork WHERE work_id = ?1 AND kind = 'poster' AND chosen = 1")
            .bind(work)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    blob.trim_start_matches("blob:").to_owned()
}

/// A film in the library, as the catalog keeps it: its id.
pub(crate) async fn film(s: &Server, n: u128, title: &str, year: i64) -> Uuid {
    let id = Uuid::from_u128(n);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, date, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?4 || '-06-01', 'provider', 0)",
    )
    .bind(id)
    .bind(title)
    .bind(title.to_lowercase())
    .bind(year)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         VALUES (?1, ?2, ?2, 'movie', 1, 1, 0)",
    )
    .bind(s.library)
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

/// A box set of `films`, by the id `n`.
pub(crate) async fn box_set_of(s: &Server, n: u128, films: &[Uuid]) {
    run(
        &s.db,
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
         VALUES (?1, 'tmdb', '10', 'The Films', 'films', 0, 0)",
        Uuid::from_u128(n),
    )
    .await;
    for film in films {
        let sql = "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', '10', 'The Films')";
        run(&s.db, sql, *film).await;
    }
}

/// Another profile of Sam's account, a member under `limits`: its id.
pub(crate) async fn member(s: &Server, n: u128, limits: limits::Limits) -> Uuid {
    let id = Uuid::from_u128(n);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO profiles (id, account_id, name, role, main, created)
         SELECT ?1, id, ?2, 3, 0, 1 FROM accounts",
    )
    .bind(id)
    .bind(format!("Member {n}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.limits.set(id, limits).await.unwrap();
    id
}

/// The posters the cover at `uri`, asked for without a token, is made of;
/// none for no picture.
pub(crate) async fn shown_without_a_token(s: &Server, uri: &str) -> Option<Vec<String>> {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM composed_covers").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let answer = s.send(Method::GET, uri, None, None).await;
    if answer.status() == StatusCode::NOT_FOUND {
        return None;
    }
    assert_eq!(answer.status(), StatusCode::OK);
    let made: String = sqlx::query_scalar("SELECT posters FROM composed_covers").fetch_one(s.db.read()).await.unwrap();
    Some(serde_json::from_str(&made).unwrap())
}

/// Without a token, a collection's cover leaves out only what's kept from a
/// profile that's shown the collection: one it isn't shown to never has its
/// id, so its limits don't count.
#[tokio::test]
async fn a_cover_without_a_token_goes_by_who_is_shown_the_collection() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    choose(&s.db, &s.blobs, bluey, "poster", jpeg(200, 300), 0xc000).await;
    choose(&s.db, &s.blobs, severance, "poster", jpeg(210, 300), 0xc001).await;
    let (light, dark) = (poster_of(&s, bluey).await, poster_of(&s, severance).await);
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    let collection = async |name: &str, works: &[Uuid]| {
        let ids: Vec<String> = works.iter().map(|w| hex(*w)).collect();
        let uri = format!("/Collections?name={name}&ids={}", ids.join(","));
        let made = json(s.send(Method::POST, &uri, None, Some(&token)).await).await;
        format!("/Items/{}/Images/Primary", made["Id"].as_str().unwrap())
    };
    let both = collection("Both", &[bluey, severance]).await;
    let grown_up = collection("Grownup", &[severance]).await;
    assert_eq!(shown_without_a_token(&s, &both).await.unwrap().len(), 2);

    // A child kept from Severance is shown the collection of both, so its
    // cover leaves it out; the other isn't shown to the child.
    let child = member(&s, 0xc1, hiding("Gore")).await;
    assert_eq!(shown_without_a_token(&s, &both).await, Some(vec![light.clone()]));
    assert_eq!(shown_without_a_token(&s, &grown_up).await, Some(vec![dark.clone()]));
    // Nor does a profile kept from the library count, for either.
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    s.limits.set(child, elsewhere.clone()).await.unwrap();
    assert_eq!(shown_without_a_token(&s, &both).await.unwrap().len(), 2);
    // Two shown it, each kept from the other's: nothing both see.
    s.limits.set(child, hiding("Gore")).await.unwrap();
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Dogs')", bluey).await;
    member(&s, 0xc2, hiding("Dogs")).await;
    assert_eq!(shown_without_a_token(&s, &both).await, None);
    assert_eq!(shown_without_a_token(&s, &grown_up).await, Some(vec![dark]));
}

/// A collection's own poster and backdrop are the same without a token, even
/// where no profile is shown it; it has no other picture.
#[tokio::test]
async fn a_collections_own_pictures_need_no_token() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let bluey = work(&s.db, "show", "Bluey").await;
    let uri = format!("/Collections?name=Mine&ids={}", hex(bluey));
    let made = json(s.send(Method::POST, &uri, None, Some(&token)).await).await;
    let id = made["Id"].as_str().unwrap();
    let (poster, backdrop) = (jpeg(220, 330), jpeg(320, 180));
    let mut choices = Vec::new();
    for picture in [&poster, &backdrop] {
        let hash = s.blobs.put(picture.clone()).await.unwrap();
        choices.push(json!({ "source": "upload", "blob": format!("blob:{hash}") }).to_string());
    }
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE collections SET poster_choice = ?2, backdrop_choice = ?3 WHERE id = ?1")
        .bind(Uuid::parse_str(id).unwrap())
        .bind(&choices[0])
        .bind(&choices[1])
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    limit(&s, &user, elsewhere).await;
    for (kind, picture) in [("Primary", Some(&poster)), ("Backdrop", Some(&backdrop)), ("Logo", None)] {
        let answer = s.send(Method::GET, &format!("/Items/{id}/Images/{kind}"), None, None).await;
        match picture {
            Some(picture) => assert_eq!(&bytes(answer).await, picture, "{kind}"),
            None => assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{kind}"),
        }
    }
}

/// The same, of a box set.
#[tokio::test]
async fn a_box_sets_cover_without_a_token_goes_by_who_is_shown_it() {
    let s = server().await;
    let films = [film(&s, 90, "Loud", 2001).await, film(&s, 91, "Quiet", 2005).await];
    box_set_of(&s, 77, &films).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", films[0]).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Calm')", films[1]).await;
    choose(&s.db, &s.blobs, films[0], "poster", jpeg(200, 300), 0xc000).await;
    choose(&s.db, &s.blobs, films[1], "poster", jpeg(210, 300), 0xc001).await;
    let calm = poster_of(&s, films[1]).await;
    let poster = format!("/Items/{}/Images/Primary", hex(Uuid::from_u128(77)));
    let both = limits::Limits { hidden: vec!["Gore".into(), "Calm".into()], ..limits::Limits::default() };
    let child = member(&s, 0xc1, both).await;
    assert_eq!(shown_without_a_token(&s, &poster).await.unwrap().len(), 2, "not the child's");
    s.limits.set(child, hiding("Gore")).await.unwrap();
    assert_eq!(shown_without_a_token(&s, &poster).await, Some(vec![calm]));
}

/// A box set's own poster, and TMDB's, are the same without a token, even
/// where no profile is shown it. TMDB's isn't once Automatic is chosen over
/// it: its cover is then of films, and nobody sees those.
#[tokio::test]
async fn a_box_sets_own_and_tmdbs_pictures_need_no_token() {
    let s = server().await;
    let (_, user) = s.sign_in().await;
    let films = [film(&s, 90, "Loud", 2001).await, film(&s, 91, "Quiet", 2005).await];
    box_set_of(&s, 77, &films).await;
    choose(&s.db, &s.blobs, films[0], "poster", jpeg(200, 300), 0xc000).await;
    choose(&s.db, &s.blobs, films[1], "poster", jpeg(210, 300), 0xc001).await;
    let set = hex(Uuid::from_u128(77));
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    limit(&s, &user, elsewhere).await;
    let shown = async |kind: &str| {
        let answer = s.send(Method::GET, &format!("/Items/{set}/Images/{kind}"), None, None).await;
        if answer.status() == StatusCode::OK { Some(bytes(answer).await) } else { None }
    };
    assert_eq!(shown("Primary").await, None);
    let (tmdbs, own) = (jpeg(220, 330), jpeg(230, 345));
    let art = async |source: &str, picture: &[u8]| {
        let hash = s.blobs.put(picture.to_vec()).await.unwrap();
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, box_set_id, kind, source, blob, chosen)
             VALUES (randomblob(16), ?1, 'poster', ?2, ?3, 1)",
        )
        .bind(Uuid::from_u128(77))
        .bind(source)
        .bind(format!("blob:{hash}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    };
    art("provider", &tmdbs).await;
    assert_eq!(shown("Primary").await.as_ref(), Some(&tmdbs));
    // A film's is chosen over it: whoever sees the film gets that, and
    // TMDB's shows while nobody does.
    run(
        &s.db,
        "INSERT INTO artwork (id, box_set_id, kind, source, film_id, chosen)
         VALUES (X'F1', X'0000000000000000000000000000004D', 'poster', 'owner', ?1, 1)",
        films[0],
    )
    .await;
    assert_eq!(shown("Primary").await.as_ref(), Some(&tmdbs));
    limit(&s, &user, limits::Limits::default()).await;
    assert_eq!(shown("Primary").await, Some(jpeg(200, 300)));
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    limit(&s, &user, elsewhere).await;
    run(&s.db, "DELETE FROM artwork WHERE film_id = ?1", films[0]).await;
    run(&s.db, "UPDATE box_sets SET poster_choice = 'automatic' WHERE id = ?1", Uuid::from_u128(77)).await;
    assert_eq!(shown("Primary").await, None);
    art("owner", &own).await;
    assert_eq!(shown("Primary").await.as_ref(), Some(&own));
    for other in ["Backdrop", "Logo"] {
        assert_eq!(shown(other).await, None, "{other}");
    }
}

/// A playlist's cover is the web client's square 2×2, composed by the
/// server: listed with a tag that opens it, for that playlist alone, and
/// without one as its own profile sees it, whatever others are kept from.
#[tokio::test]
async fn a_playlists_cover_is_a_square_of_its_first_four_posters() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let mut works = vec![work(&s.db, "episode", "Half Loop").await, bluey];
    choose(&s.db, &s.blobs, severance, "poster", jpeg(210, 300), 0xc001).await;
    choose(&s.db, &s.blobs, bluey, "poster", jpeg(200, 300), 0xc000).await;
    for n in 0..2_u32 {
        let film = film(&s, 0x90 + u128::from(n), "Film", 2001).await;
        choose(&s.db, &s.blobs, film, "poster", jpeg(220 + n * 10, 300), 0xd000 + u128::from(n)).await;
        works.push(film);
    }
    let ids: Vec<String> = works.iter().map(|w| hex(*w)).collect();
    let make = async |name: &str, ids: &[String]| {
        let body = json!({ "Name": name, "Ids": ids, "UserId": user, "MediaType": "Video" });
        let made = json(s.send(Method::POST, "/Playlists", Some(body), Some(&token)).await).await;
        made["Id"].as_str().unwrap().to_owned()
    };
    let four = make("Four", &ids).await;
    let three = make("Three", &ids[..3]).await;
    // Another profile, kept from Severance, never has the ids.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    member(&s, 0xc1, hiding("Gore")).await;

    let listed = s.get(&token, &format!("/Users/{user}/Items/{four}")).await;
    check_item(&listed);
    assert_eq!(listed["PrimaryImageAspectRatio"], 1.0);
    let tag = listed["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    let tagged = s.send(Method::GET, &format!("/Items/{four}/Images/Primary?tag={tag}"), None, None).await;
    assert_eq!(tagged.status(), StatusCode::OK);
    assert!(tagged.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
    assert_eq!(size_of(&bytes(tagged).await), (1440, 1440));
    // An episode stands as its show.
    let mut posters = Vec::new();
    for work in [severance, bluey, works[2], works[3]] {
        posters.push(poster_of(&s, work).await);
    }
    let untagged = format!("/Items/{four}/Images/Primary");
    assert_eq!(shown_without_a_token(&s, &untagged).await.as_ref(), Some(&posters));
    // With fewer than four, the first alone, still square.
    let alone = s.send(Method::GET, &format!("/Items/{three}/Images/Primary"), None, Some(&token)).await;
    assert_eq!(size_of(&bytes(alone).await), (1440, 1440));
    let alone = format!("/Items/{three}/Images/Primary");
    assert_eq!(shown_without_a_token(&s, &alone).await, Some(vec![posters[0].clone()]));
    // A tag opens its own playlist's cover alone: another's falls to that
    // playlist's own.
    let replayed = s.send(Method::GET, &format!("/Items/{three}/Images/Primary?tag={tag}"), None, None).await;
    assert!(!replayed.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));

    // Its own profile, kept from Severance since: the cover leaves it out,
    // with a token or without.
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(shown_without_a_token(&s, &untagged).await, Some(vec![posters[1].clone()]));
}

/// A collection's cover loaded without a token is made of what every
/// profile shown it sees, never a work one is kept from; the tag a listing gives
/// for it opens it on that collection alone; an empty one has none.
#[tokio::test]
async fn a_collections_cover_without_a_token_shows_only_what_everyone_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let blobs = metadata::Blobs::new(s._dir.path().join("blobs"));
    choose(&s.db, &blobs, bluey, "poster", jpeg(200, 300), 0xc000).await;
    choose(&s.db, &blobs, severance, "poster", jpeg(210, 300), 0xc001).await;
    let (bluey_poster, severance_poster) = (poster_of(&s, bluey).await, poster_of(&s, severance).await);
    let uri = format!("/Collections?name=Favourites&ids={},{}", hex(bluey), hex(severance));
    let full = json(s.send(Method::POST, &uri, None, Some(&token)).await).await["Id"].as_str().unwrap().to_owned();
    let uri = format!("/Collections?name=Empty&ids={}", hex(bluey));
    let empty = json(s.send(Method::POST, &uri, None, Some(&token)).await).await["Id"].as_str().unwrap().to_owned();
    let uri = format!("/Collections/{empty}/Items?ids={}", hex(bluey));
    assert_eq!(s.send(Method::DELETE, &uri, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);

    // The only profile is kept from Severance: so is a picture loaded
    // without a token.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    let answer = s.send(Method::GET, &format!("/Items/{full}/Images/Primary"), None, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(size_of(&bytes(answer).await), (960, 1440), "composed by the server");
    let made: Vec<String> =
        sqlx::query_scalar("SELECT posters FROM composed_covers").fetch_all(s.db.read()).await.unwrap();
    assert!(made.iter().all(|p| !p.contains(&severance_poster)), "{made:?}");
    assert!(made.iter().any(|p| p.contains(&bluey_poster)), "{made:?}");

    // Listed, its tag opens it without a token; on another collection's
    // id it opens nothing.
    let listed = s.get(&token, &format!("/Users/{user}/Items/{full}")).await;
    let tag = listed["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    let tagged = s.send(Method::GET, &format!("/Items/{full}/Images/Primary?tag={tag}"), None, None).await;
    assert_eq!(tagged.status(), StatusCode::OK);
    assert!(tagged.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
    let replayed = s.send(Method::GET, &format!("/Items/{empty}/Images/Primary?tag={tag}"), None, None).await;
    assert_eq!(replayed.status(), StatusCode::NOT_FOUND);

    // An empty one has no picture, listed or loaded.
    let restored = s.send(Method::GET, &format!("/Items/{empty}/Images/Primary"), None, None).await;
    assert_eq!(restored.status(), StatusCode::NOT_FOUND);
}

/// An empty collection is an administrator's to see in Jellyfin's apps,
/// as in the web client: listed, opened by its id, its own poster shown.
#[tokio::test]
async fn an_administrator_sees_an_empty_collection() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let bluey = work(&s.db, "show", "Bluey").await;
    let uri = format!("/Collections?name=Empty&ids={}", hex(bluey));
    let empty = json(s.send(Method::POST, &uri, None, Some(&token)).await).await["Id"].as_str().unwrap().to_owned();
    let hash = s.blobs.put(jpeg(200, 300)).await.unwrap();
    let own = catalog::ArtSet::Own { source: "upload", hash, width: Some(200), height: Some(300) };
    let id = Uuid::parse_str(&empty).unwrap();
    assert!(s.catalog.set_collection_art(id, Some(own), None).await.unwrap());
    let uri = format!("/Collections/{empty}/Items?ids={}", hex(bluey));
    assert_eq!(s.send(Method::DELETE, &uri, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);

    let opened = s.get(&token, &format!("/Users/{user}/Items/{empty}")).await;
    assert_eq!(opened["ChildCount"], 0, "{opened}");
    let poster = s.send(Method::GET, &format!("/Items/{empty}/Images/Primary"), None, Some(&token)).await;
    assert_eq!(poster.status(), StatusCode::OK, "its own poster");
    let listed = s.get(&token, &format!("/Users/{user}/Items?IncludeItemTypes=BoxSet&Recursive=true")).await;
    let ids: Vec<&str> = listed["Items"].as_array().unwrap().iter().filter_map(|i| i["Id"].as_str()).collect();
    assert!(ids.contains(&empty.as_str()), "{ids:?}");
}

/// What a test's blob store was asked to fetch again.
#[derive(Default)]
pub(crate) struct Noted(pub(crate) std::sync::Mutex<Vec<String>>);

impl metadata::blobs::Repair for Noted {
    fn missing<'a>(&'a self, hash: &'a str) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        self.0.lock().unwrap().push(hash.to_owned());
        Box::pin(async { true })
    }
}

/// A picture gone from the blob store is fetched again, as the API's are.
#[tokio::test]
async fn a_picture_gone_from_the_blob_store_is_fetched_again() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let noted = Arc::new(Noted::default());
    s.blobs.on_missing(noted.clone(), Context::system());
    let bluey = work(&s.db, "show", "Bluey").await;
    choose(&s.db, &s.blobs, bluey, "poster", jpeg(200, 300), 0xd000).await;
    let hash: String =
        sqlx::query_scalar("SELECT blob FROM artwork WHERE work_id = ?1 AND kind = 'poster' AND chosen = 1")
            .bind(bluey)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    let hash = hash.trim_start_matches("blob:").to_owned();
    std::fs::remove_file(s._dir.path().join("blobs").join(&hash[..2]).join(&hash)).unwrap();
    let answer = s.send(Method::GET, &format!("/Items/{}/Images/Primary", hex(bluey)), None, Some(&token)).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    assert_eq!(*noted.0.lock().unwrap(), [hash]);
}

/// Gives the person `id` the photo `bytes`; its tag.
async fn photograph(s: &Server, id: Uuid, bytes: Vec<u8>) -> String {
    let hash = s.blobs.put(bytes).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE people SET photo = ?2 WHERE id = ?1")
        .bind(id)
        .bind(format!("blob:{hash}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    hash.chars().take(32).collect()
}

/// `/Persons/{name}/Images/Primary`: the photo of someone credited in what
/// the profile sees. Everything else is the same answer, so a name guessed
/// finds out nothing.
#[tokio::test]
async fn a_persons_photo_is_found_by_name_by_those_who_see_them() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let person = async |name: &'static str| -> Uuid {
        sqlx::query_scalar("SELECT id FROM people WHERE name = ?1").bind(name).fetch_one(s.db.read()).await.unwrap()
    };
    let (adam, dave) = (person("Adam Scott").await, person("Dave McCormack").await);
    let (adams, daves, others) = (jpeg(200, 300), jpeg(210, 300), jpeg(220, 300));
    let tag = photograph(&s, adam, adams.clone()).await;
    photograph(&s, dave, daves.clone()).await;
    // Another of the name, in more titles, all of them Severance's.
    let other = Uuid::from_u128(0xda5e);
    let titles = [work(&s.db, "show", "Severance").await, work(&s.db, "episode", "Half Loop").await];
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO people (id, name, sort_name, language, seq, folded)
         SELECT ?1, name, sort_name, language, seq, folded FROM people WHERE id = ?2",
    )
    .bind(other)
    .bind(dave)
    .execute(&mut *tx)
    .await
    .unwrap();
    for title in titles {
        sqlx::query(
            "INSERT INTO credits (work_id, person_id, role, character, position, source)
             VALUES (?1, ?2, 'actor', 'Guest', 9, 'provider')",
        )
        .bind(title)
        .bind(other)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    photograph(&s, other, others.clone()).await;

    for (uri, photo) in [
        ("/Persons/Adam%20Scott/Images/Primary", &adams),
        ("/Persons/Adam%20Scott/Images/Primary/0", &adams),
        ("/persons/Adam%20Scott/images/primary", &adams),
        ("/Persons/Dave%20McCormack/Images/Primary", &others),
    ] {
        let answer = s.send(Method::GET, uri, None, Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        assert_eq!(answer.headers()["cache-control"], "private, no-cache", "{uri}");
        assert_eq!(&bytes(answer).await, photo, "{uri}");
    }
    let tagged = format!("/Persons/Adam%20Scott/Images/Primary?tag={tag}");
    let answer = s.send(Method::GET, &tagged, None, Some(&token)).await;
    assert_eq!(answer.headers()["cache-control"], "private, max-age=31536000, immutable");

    // Nobody by the name, someone with no photo, a picture people don't
    // have, and genres and studios, which have none.
    let missing = async |uri: &str, token: Option<&str>| {
        let answer = s.send(Method::GET, uri, None, token).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{uri}");
        bytes(answer).await
    };
    let nobody = missing("/Persons/Nobody/Images/Primary", Some(&token)).await;
    for uri in [
        "/Persons/Britt%20Lower/Images/Primary",
        "/Persons/Adam/Images/Primary",
        "/Persons/%21/Images/Primary",
        "/Persons/adam%20scott/Images/Primary",
        "/Persons//Images/Primary",
        "/Persons/Adam%20Scott/Images/Backdrop",
        "/Persons/Adam%20Scott/Images/Primary/1",
        "/Genres/Drama/Images/Primary",
        "/Studios/Apple%20TV%2B/Images/Thumb",
    ] {
        assert_eq!(missing(uri, Some(&token)).await, nobody, "{uri}");
    }
    // Without a token, not even by the photo's own tag.
    for uri in ["/Persons/Adam%20Scott/Images/Primary", &tagged, "/Persons/Nobody/Images/Primary"] {
        assert_eq!(missing(uri, None).await, nobody, "{uri}");
    }

    // An age limit hides Severance, and so Adam and the other Dave.
    let profile = Uuid::parse_str(&user).unwrap();
    run(&s.db, "UPDATE profiles SET role = 3, main = 0 WHERE id = ?1", profile).await;
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
    assert_eq!(missing(&tagged, Some(&token)).await, nobody);
    let answer = s.send(Method::GET, "/Persons/Dave%20McCormack/Images/Primary", None, Some(&token)).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(bytes(answer).await, daves, "the one in Bluey");
}

/// The size of a picture's bytes, as its header says.
pub(crate) fn size_of(bytes: &[u8]) -> (u32, u32) {
    let (_, width, height) = metadata::picture::read(bytes).unwrap();
    (width, height)
}

/// Pictures by a version's media source's id (jellyfin.md#pictures): its
/// work's, for the sign-in it was given to, or alone while that sign-in
/// works and its profile sees the work.
#[tokio::test]
async fn pictures_open_by_a_media_sources_id() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (other, _) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let opened = s.get(&token, &format!("/Items/{}", hex(first))).await;
    let source = opened["MediaSources"][0]["Id"].as_str().unwrap();
    let still = bytes(s.send(Method::GET, &format!("/Items/{}/Images/Primary", hex(first)), None, None).await).await;
    let uri = format!("/Items/{source}/Images/Primary");
    for with in [Some(token.as_str()), None] {
        let answer = s.send(Method::GET, &uri, None, with).await;
        assert_eq!(answer.status(), StatusCode::OK, "{with:?}");
        assert_eq!(bytes(answer).await, still, "{with:?}");
    }
    assert_eq!(s.send(Method::GET, &uri, None, Some(&other)).await.status(), StatusCode::NOT_FOUND);

    // Hidden from the profile since.
    let severance = work(&s.db, "show", "Severance").await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')", severance).await;
    limit(&s, &user, hiding("scary")).await;
    for with in [Some(token.as_str()), None] {
        assert_eq!(s.send(Method::GET, &uri, None, with).await.status(), StatusCode::NOT_FOUND, "{with:?}");
    }
    limit(&s, &user, limits::Limits::default()).await;
    assert_eq!(s.send(Method::GET, &uri, None, None).await.status(), StatusCode::OK);
    // Signed out.
    assert_eq!(s.send(Method::POST, "/Sessions/Logout", None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.send(Method::GET, &uri, None, None).await.status(), StatusCode::NOT_FOUND);
}

/// Pictures at the size asked for, as Swiftfin asks (`imageSource`: the
/// width at the screen's scale as `maxWidth`, `quality` and the tag), as
/// jellyfin-web asks (`fillWidth` and `fillHeight`), and as a logo with
/// `format=png`. Only fill requests round up to a card width.
#[tokio::test]
async fn pictures_come_at_the_size_asked_for() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let bluey = work(&s.db, "show", "Bluey").await;
    let blobs = metadata::Blobs::new(s._dir.path().join("blobs"));
    // Each larger than what's made of it below, and no larger than that
    // takes: decoding and resizing is what's slow here.
    let poster = jpeg(1000, 1500);
    choose(&s.db, &blobs, bluey, "poster", poster.clone(), 0xb000).await;
    choose(&s.db, &blobs, bluey, "backdrop", jpeg(2048, 1152), 0xb001).await;
    choose(&s.db, &blobs, bluey, "logo", logo_png(640, 248), 0xb002).await;
    let show = s.get(&token, &format!("/Users/{user}/Items/{}", hex(bluey))).await;
    let tag = show["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    let id = hex(bluey);

    // Swiftfin's poster, its image loader sending no token.
    let uri = format!("/Items/{id}/Images/Primary?maxWidth=600&quality=90&tag={tag}");
    let answer = s.send(Method::GET, &uri, None, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "image/jpeg");
    assert_eq!(answer.headers()["cache-control"], "private, max-age=31536000, immutable", "its tag is today's");
    let etag = answer.headers()["etag"].to_str().unwrap().to_owned();
    let made = bytes(answer).await;
    assert_eq!(size_of(&made), (600, 900));
    assert!(made.len() < poster.len());
    // Asked again with its `ETag`: the app has it.
    let request = Request::get(&uri).header("if-none-match", &etag).body(Body::empty()).unwrap();
    let again = s.router.clone().oneshot(request).await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(again.headers()["etag"], etag.as_str());
    assert_eq!(again.headers()["cache-control"], "private, max-age=31536000, immutable");
    assert!(bytes(again).await.is_empty());
    // Another size is another `ETag`.
    let other = s.send(Method::GET, &format!("/Items/{id}/Images/Primary?maxWidth=300&tag={tag}"), None, None).await;
    assert_ne!(other.headers()["etag"], etag.as_str());
    assert_eq!(size_of(&bytes(other).await), (300, 450));
    // Without its tag, or with an old one, it's checked each time, as the
    // API's pictures are.
    let old = s.send(Method::GET, &format!("/Items/{id}/Images/Primary?maxWidth=600&tag=0123"), None, None).await;
    assert_eq!(old.headers()["cache-control"], "private, no-cache");
    let untagged = s.send(Method::GET, &format!("/Items/{id}/Images/Primary"), None, None).await;
    assert_eq!(untagged.headers()["cache-control"], "private, no-cache");
    assert!(untagged.headers()["content-security-policy"].to_str().unwrap().contains("sandbox"));
    assert_eq!(untagged.headers()["x-robots-tag"], "noindex, nofollow");

    // jellyfin-web's: large enough to cover the box.
    let uri = format!("/Items/{id}/Images/Primary?fillHeight=396&fillWidth=264&quality=96&tag={tag}");
    assert_eq!(size_of(&bytes(s.send(Method::GET, &uri, None, None).await).await), (320, 480));
    // The backdrop by its index, as Swiftfin asks on Apple TV.
    let uri = format!("/Items/{id}/Images/Backdrop/0?maxWidth=1920&quality=90");
    assert_eq!(size_of(&bytes(s.send(Method::GET, &uri, None, None).await).await), (1920, 1080));
    // `maxHeight` bounds it too.
    let uri = format!("/Items/{id}/Images/Backdrop?maxHeight=300");
    assert_eq!(size_of(&bytes(s.send(Method::GET, &uri, None, None).await).await), (533, 300));
    // The logo keeps its see-through parts, as a PNG.
    let uri = format!("/Items/{id}/Images/Logo?maxWidth=500&format=png&quality=90");
    let answer = s.send(Method::GET, &uri, None, None).await;
    assert_eq!(answer.headers()["content-type"], "image/png");
    let logo = image::load_from_memory(&bytes(answer).await).unwrap().to_rgba8();
    assert_eq!(logo.dimensions(), (500, 194));
    assert_eq!(logo.get_pixel(5, 5).0[3], 0);
    // Blurred, as a background is.
    let uri = format!("/Items/{id}/Images/Backdrop?blur=20&maxWidth=200");
    assert_eq!(size_of(&bytes(s.send(Method::GET, &uri, None, None).await).await), (200, 113));
    // Never larger than it is, nor without a size asked for: as it's
    // stored.
    for uri in [format!("/Items/{id}/Images/Primary?maxWidth=5000"), format!("/Items/{id}/Images/Primary?format=webp")]
    {
        assert_eq!(bytes(s.send(Method::GET, &uri, None, None).await).await, poster, "{uri}");
    }
    // `cropWhitespace` is taken and left alone.
    let uri = format!("/Items/{id}/Images/Logo?maxWidth=500&cropWhitespace=true");
    assert_eq!(s.send(Method::GET, &uri, None, None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_audio_a_profile_wants_is_the_sources_default_and_what_plays() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    // A Russian dub the file marks default, then the English.
    let audio = |index: i64, language: &str, default: bool| MediaStream {
        index,
        kind: StreamKind::Audio,
        codec: "aac".into(),
        channels: Some(2),
        language: Some(language.into()),
        default,
        ..MediaStream::default()
    };
    let probe = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(DURATION_MS),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            audio(1, "rus", true),
            audio(2, "eng", false),
        ],
        ..MediaInfo::default()
    };
    let file = file_of(&s.db, first).await;
    let set = |sql: &'static str, value: String| {
        let db = s.db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query(sql).bind(value).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
    };
    let made_in = |language: &str| {
        let sql = "UPDATE works SET details = json_set(details, '$.original_language', ?1) WHERE kind = 'show'";
        set(sql, language.to_owned())
    };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?2 WHERE id = ?1")
        .bind(file)
        .bind(serde_json::to_string(&probe).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let item_default = || async {
        let item = s.get(&token, &format!("/Users/{user}/Items/{}", hex(first))).await;
        item["MediaSources"][0]["DefaultAudioStreamIndex"].as_i64()
    };
    let played_default = || async {
        let uri = format!("/Items/{}/PlaybackInfo?UserId={user}", hex(first));
        let info = json(s.send(Method::POST, &uri, Some(json!({})), Some(&token)).await).await;
        info["MediaSources"][0]["DefaultAudioStreamIndex"].as_i64()
    };

    // A new profile's audio is its own language: the server's English.
    assert_eq!(item_default().await, Some(2));
    assert_eq!(played_default().await, Some(2), "and the English plays");

    // The original language: the show was made in English (as TMDB says).
    set("UPDATE profiles SET audio_language = 'original', language = ?1", "de".into()).await;
    assert_eq!(item_default().await, Some(2));
    assert_eq!(played_default().await, Some(2));
    // Made in Japanese, which the file hasn't: the profile's German, which
    // it hasn't either: the file's default.
    made_in("ja").await;
    assert_eq!(item_default().await, Some(1));
    assert_eq!(played_default().await, Some(1));
    // Made in Russian: the dub is the original.
    made_in("ru").await;
    assert_eq!(played_default().await, Some(1));
    // A language set: that one.
    set("UPDATE profiles SET audio_language = ?1", "en".into()).await;
    assert_eq!(item_default().await, Some(2));
    assert_eq!(played_default().await, Some(2));
}

#[tokio::test]
async fn the_default_audio_sent_back_plays_the_devices_own_and_a_forced_track_sent_back_isnt_asked_for() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let audio = |index: i64, codec: &str, channels: i64, language: &str, default: bool| MediaStream {
        index,
        kind: StreamKind::Audio,
        codec: codec.into(),
        channels: Some(channels),
        language: Some(language.into()),
        default,
        ..MediaStream::default()
    };
    // English in TrueHD, the file's default, which AVPlayer doesn't play,
    // and in AAC; French; and a forced English track.
    let probe = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(DURATION_MS),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            audio(1, "truehd", 8, "eng", true),
            audio(2, "aac", 2, "eng", false),
            audio(3, "aac", 2, "fre", false),
            MediaStream {
                index: 4,
                kind: StreamKind::Subtitle,
                codec: "subrip".into(),
                language: Some("eng".into()),
                text_based: Some(true),
                forced: true,
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    };
    let file = file_of(&s.db, first).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?2 WHERE id = ?1")
        .bind(file)
        .bind(serde_json::to_string(&probe).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let item = s.get(&token, &format!("/Users/{user}/Items/{}", hex(first))).await;
    let source = &item["MediaSources"][0];
    assert_eq!(source["DefaultAudioStreamIndex"], 1, "the listing knows nothing of the device");
    assert!(source.get("DefaultSubtitleStreamIndex").is_none(), "forced, the file's: {source}");
    let source_id = source["Id"].as_str().unwrap().to_owned();
    let info_of = |profile: Value, audio: i64, subtitles: Option<i64>| {
        let mut body = json!({
            "DeviceProfile": profile,
            "UserId": user,
            "AudioStreamIndex": audio,
            "MediaSourceId": source_id,
        });
        if let Some(index) = subtitles {
            body["SubtitleStreamIndex"] = index.into();
        }
        let uri = format!("/Items/{}/PlaybackInfo", hex(first));
        let s = &s;
        let token = token.clone();
        async move { json(s.send(Method::POST, &uri, Some(body), Some(&token)).await).await }
    };
    let played = |profile: Value, audio: i64, subtitles: Option<i64>| {
        let info = info_of(profile, audio, subtitles);
        async move { info.await["MediaSources"][0].clone() }
    };
    // The listing's default sent back: the English AVPlayer plays as it is.
    let info = played(avplayer_profile(), 1, None).await;
    assert_eq!(info["DefaultAudioStreamIndex"], 2, "{info}");
    // The TrueHD picked as it plays: converted, the forced English is
    // named in the stream's playlist and given to show; sent back, it
    // isn't asked for (no choice is kept, below).
    let info = played(avplayer_profile(), 1, None).await;
    assert_eq!(
        (info["SupportsDirectPlay"].clone(), info["DefaultSubtitleStreamIndex"].clone()),
        (json!(false), json!(4))
    );
    assert_eq!(subtitle_tracks(&info)[0], (4, Some("Hls"), None));
    let info = played(avplayer_profile(), 1, Some(4)).await;
    assert_eq!(info["DefaultSubtitleStreamIndex"], 4, "{info}");
    // Another track asked for plays.
    assert_eq!(played(avplayer_profile(), 3, None).await["DefaultAudioStreamIndex"], 3);
    // Where the forced English shows, as for mpv in the English, it's the
    // one given to show; an app sending it back hasn't asked for it, so
    // no choice is kept.
    let info = played(mpv_profile(false), 1, None).await;
    assert_eq!(info["DefaultSubtitleStreamIndex"], 4, "{info}");
    let info = played(mpv_profile(false), 1, Some(4)).await;
    assert_eq!(info["DefaultSubtitleStreamIndex"], 4, "{info}");
    let kept: Vec<String> = sqlx::query_scalar("SELECT tracks FROM work_states WHERE tracks LIKE '%subtitles%'")
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert!(kept.is_empty(), "{kept:?}");
    // Stopped, and played again from the listing: the device's own again.
    let info = info_of(mpv_profile(false), 1, None).await;
    let report = json!({ "ItemId": hex(first), "MediaSourceId": source_id, "PlaySessionId": info["PlaySessionId"],
                         "PositionTicks": 60_000 * TICKS_PER_MS });
    let stopped = s.send(Method::POST, "/Sessions/Playing/Stopped", Some(report), Some(&token)).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    assert_eq!(played(avplayer_profile(), 1, None).await["DefaultAudioStreamIndex"], 2);
}

#[tokio::test]
async fn the_subtitles_a_profiles_setting_shows_are_the_sources_default() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let subtitle = |index: i64, language: &str| MediaStream {
        index,
        kind: StreamKind::Subtitle,
        codec: "subrip".into(),
        language: Some(language.into()),
        text_based: Some(true),
        ..MediaStream::default()
    };
    let probe = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(DURATION_MS),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                language: Some("eng".into()),
                ..MediaStream::default()
            },
            subtitle(2, "eng"),
            subtitle(3, "fre"),
        ],
        ..MediaInfo::default()
    };
    let file = file_of(&s.db, first).await;
    let set = |sql: &'static str| {
        let db = s.db.clone();
        async move {
            let mut tx = db.write().await.unwrap();
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
    };
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?2 WHERE id = ?1")
        .bind(file)
        .bind(serde_json::to_string(&probe).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let item_default = || async {
        let item = s.get(&token, &format!("/Users/{user}/Items/{}", hex(first))).await;
        item["MediaSources"][0]["DefaultSubtitleStreamIndex"].as_i64()
    };

    // A new profile's: when the audio isn't its language, the server's
    // English. It is.
    assert_eq!(item_default().await, None);
    set("UPDATE profiles SET subtitles = 'always'").await;
    assert_eq!(item_default().await, Some(2), "always, in its own language");
    set("UPDATE profiles SET subtitles = 'foreign', language = 'fr'").await;
    assert_eq!(item_default().await, Some(3), "English isn't French");
    set("UPDATE profiles SET subtitles = 'off'").await;
    assert_eq!(item_default().await, None);
}

/// Home's Coming soon and Because you watched (jellyfin.md#homes-rows):
/// the next episode of a show followed, virtual until it's here, at
/// `/Shows/Upcoming`; what's like the show watched last, as one category,
/// at `/Movies/Recommendations`.
#[tokio::test]
async fn homes_coming_soon_and_because_you_watched_reach_the_apps() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let bluey = work(&s.db, "show", "Bluey").await;
    assert!(s.items(&token, "/Shows/Upcoming").await.is_empty(), "nothing followed");
    assert_eq!(s.get(&token, "/Movies/Recommendations").await, json!([]), "nothing watched");

    // An episode watched follows the show: its second season's first airs
    // within 90 days.
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let marked = s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(first)), None, Some(&token)).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let coming = s.items(&token, "/Shows/Upcoming?fields=MediaStreams&limit=20").await;
    assert_eq!(names(&coming), ["Hello, Ms. Cobel"]);
    assert_eq!(coming[0]["LocationType"], "Virtual");
    assert!(coming[0]["PremiereDate"].as_str().unwrap().starts_with("2027-01-17"));
    assert_eq!(coming[0]["SeriesName"], "Severance");
    let coming = s.items(&token, &format!("/Shows/Upcoming?parentId={}", hex(s.library))).await;
    assert_eq!(names(&coming), ["Hello, Ms. Cobel"]);

    assert!(s.items(&token, &format!("/Shows/Upcoming?parentId={}", hex(Uuid::nil()))).await.is_empty());

    // TMDB recommends Bluey for Severance; it's here, and the latest
    // arrival, which only the web's Home leaves out for its carousel.
    run(&s.db, "UPDATE library_works SET added = 4102444800000 WHERE root_id = ?1", bluey).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES (?1, 'recommended', 0, 'tmdb', '82728')",
    )
    .bind(severance)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let recommended = s.get(&token, "/Movies/Recommendations?itemLimit=8&categoryLimit=5").await;
    assert_eq!(recommended.as_array().unwrap().len(), 1, "one category: {recommended}");
    let category = &recommended[0];
    assert_eq!(category["RecommendationType"], "SimilarToRecentlyPlayed");
    assert_eq!(category["BaselineItemName"], "Severance");
    assert_eq!(category["CategoryId"], hex(severance));
    assert_eq!(names(category["Items"].as_array().unwrap()), ["Bluey"]);
    assert_eq!(s.get(&token, "/Movies/Recommendations?itemLimit=0").await, json!([]));
}
