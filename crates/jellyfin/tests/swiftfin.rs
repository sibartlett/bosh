//! Shows as Swiftfin browses and plays them (jellyfin.md#shows), its calls
//! replayed as it makes them: a TV library's shows, a show's seasons and a
//! season's episodes, an episode's pictures, playing it and its place in
//! Continue Watching, Next up, marking it played, Latest grouped by show,
//! and a limited profile kept from a show its limits hide; and playing as
//! its player does: the bitrate test it makes first, subtitles of the
//! file's and beside it (shown from the file, beside the stream, or drawn
//! in, by its two players' profiles), and the intro and credits it skips.
//!
//! As of Swiftfin's `main` (its `SeasonLibrary`, `EpisodeLibrary`,
//! `NextUpLibrary`, `ResumeItemsLibrary`, `LatestInLibrary`,
//! `ItemLibrary` and `EpisodeMediaPlayerQueue`), with Jellyfin's SDK's
//! names for the parameters.

#![allow(clippy::unwrap_used)]

mod shapes;
mod transcoder;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::Api;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Registry, Role, SecretKey};
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeSeason, FakeShow, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const KEY: &str = "0123456789abcdef0123456789abcdef";
const APP: &str = r#"MediaBrowser Client="Swiftfin tvOS", Device="Apple TV", DeviceId="atv-1", Version="1.3.0""#;
/// Each episode's length.
const DURATION_MS: i64 = 1_500_000;
const TICKS_PER_MS: i64 = 10_000;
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

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    _tmdb: FakeTmdb,
    clock: Arc<ManualClock>,
    router: Router,
    db: db::Db,
    library: Uuid,
    bytes: Vec<u8>,
    transcoder: transcoder::Fake,
    /// Pictures put in the blob store, by what they are.
    still: Vec<u8>,
    logo: Vec<u8>,
    limits: limits::ProfileLimits,
}

/// Severance, rated TV-MA: a special, five episodes in its first season
/// (its fifth not in the library) and one in its second, yet to air (the
/// clock's today is 2026-11-18).
fn severance() -> FakeShow {
    FakeShow {
        status: "Returning Series",
        rating: "TV-MA",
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

/// A server with one account and a TV library of the files, scanned,
/// probed and matched on a stand-in for TMDB, with pictures for
/// Severance, its first season and its first episode.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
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
    let device = accounts::Device { user_agent: "test".into(), address: None };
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
    let playback =
        playback::Playback::new(context.clone(), db.clone(), catalog.clone(), connections.clone(), transcoders);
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
        catalog,
        playback,
        Some(blobs),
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
        still,
        logo,
        limits: profile_limits,
    }
}

async fn work(db: &db::Db, kind: &str, title: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM works WHERE kind = ?1 AND title = ?2")
        .bind(kind)
        .bind(title)
        .fetch_one(db.read())
        .await
        .unwrap()
}

async fn season(db: &db::Db, show: Uuid, number: i64) -> Uuid {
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

fn hex(id: Uuid) -> String {
    id.simple().to_string()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>, token: Option<&str>) -> Response {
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
    async fn get(&self, token: &str, uri: &str) -> Value {
        let answer = self.send(Method::GET, uri, None, Some(token)).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        json(answer).await
    }

    /// A list's items, each checked against Jellyfin's model.
    async fn items(&self, token: &str, uri: &str) -> Vec<Value> {
        let answer = self.get(token, uri).await;
        shapes::check("BaseItemDtoQueryResult", &answer);
        let items = answer["Items"].as_array().unwrap().clone();
        for item in &items {
            check_item(item);
        }
        items
    }

    /// Signs in: the token, and the user's id.
    async fn sign_in(&self) -> (String, String) {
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
    async fn play(&self, token: &str, user: &str, episode: Uuid, at_ms: i64) {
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
fn check_item(item: &Value) {
    shapes::check("BaseItemDto", item);
    if let Some(data) = item.get("UserData") {
        shapes::check("UserItemDataDto", data);
    }
}

fn names(items: &[Value]) -> Vec<&str> {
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
    assert_eq!(names(&s.items(&token, &uri).await), ["In Perpetuity", "Half Loop", "Good News About Hell"]);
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

    // A season marked played marks its episodes here.
    let marked = s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(season_1)), None, Some(&token)).await;
    let marked = json(marked).await;
    assert_eq!((marked["Played"].as_bool(), marked["UnplayedItemCount"].as_i64()), (Some(true), Some(0)));
    let opened = s.get(&token, &format!("/Items/{}", hex(third))).await;
    assert_eq!(opened["UserData"]["Played"], true);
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
    assert_eq!(bytes(unsaid).await.len(), 102_400, "Jellyfin's size");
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
    for gone in [
        url.replace("Stream.vtt", "Stream.srt"),
        url.replace("/0/", "/10000/"),
        format!("/Videos/{}/{source_id}/Subtitles/2/0/Stream.vtt", hex(first)),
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

    // AVPlayer shows WebVTT only in a stream's playlist: the English text
    // chosen is drawn in, by a converted stream.
    let info = s.playback_info(&token, &user, first, &source_id, avplayer_profile(), 2).await;
    let played = &info["MediaSources"][0];
    assert_eq!(played["SupportsDirectPlay"], false);
    assert!(played["TranscodingUrl"].as_str().unwrap().starts_with(&format!("/videos/{}/hls1/", hex(first))));
    assert_eq!(played["DefaultSubtitleStreamIndex"], 2);
    assert_eq!(subtitle_tracks(played)[0], (2, Some("Encode"), None));
    let jobs = s.transcoder.jobs.lock().unwrap().clone();
    assert_eq!(jobs.last().unwrap().1.subtitle.as_ref().and_then(|b| b.stream_index), Some(2));
    // None chosen, it plays as it is, and a track chosen asks again.
    let info = s.playback_info(&token, &user, first, &source_id, avplayer_profile(), -1).await;
    let played = &info["MediaSources"][0];
    assert_eq!(played["SupportsDirectPlay"], true);
    assert!(played.get("DefaultSubtitleStreamIndex").is_none());
    assert!(subtitle_tracks(played).iter().all(|t| t.1 == Some("Encode")), "{played}");

    // Intro and credits to skip, as its player asks: the catalog keeps no
    // markers yet, so none.
    let uri = format!("/MediaSegments/{}?includeSegmentTypes=Intro&includeSegmentTypes=Outro", hex(first));
    let segments = s.get(&token, &uri).await;
    shapes::check("MediaSegmentDtoQueryResult", &segments);
    assert_eq!(segments["Items"], json!([]));
}
