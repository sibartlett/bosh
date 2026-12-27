//! A show's page: the show with its facts, credits and seasons, a season's
//! episodes, a show library's cards, episodes in search, and fixing a
//! show's match, with a local stand-in for TMDB.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart, PlayedTo};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::Matcher;
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeSeason, FakeShow, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

mod facts;
mod following;
mod waiting;

/// Adds the file at `path`, holding episodes `numbers` of season 1 of a
/// show no provider has, with its folders read from the path as a scan does.
async fn unmatched_file(s: &Server, title: &str, path: &str, numbers: &[i64], n: u8) -> Uuid {
    let (mut part, mut guess) = Server::episode_file(title, 1, numbers, n);
    part.file.path = path.into();
    let name = scan::episodes::parse_episode(path, 2027);
    let episode = guess.episode.as_mut().unwrap();
    (episode.show_folder, episode.folder) = (name.show_folder, name.folder);
    s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    s.work("show", title).await
}

const KEY: &str = "0123456789abcdef0123456789abcdef";
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };

struct Signed(Viewer);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(Some(self.0)))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    api: Served,
    library: Uuid,
    location: Uuid,
}

fn severance() -> FakeShow {
    FakeShow {
        tvdb: Some(371_980),
        status: "Returning Series",
        overview: "Mark leads a team of office workers…",
        genres: &["Drama", "Mystery"],
        cast: &[(1, "Adam Scott", "Mark Scout")],
        creators: &[(3, "Dan Erickson")],
        rating: "TV-MA",
        seasons: vec![
            FakeSeason { number: 0, episodes: vec![FakeEpisode::new(1, "Main Title", "2022-02-01")] },
            FakeSeason {
                number: 1,
                episodes: vec![
                    FakeEpisode::new(1, "Good News About Hell", "2022-02-18"),
                    FakeEpisode::new(2, "Half Loop", "2022-02-18"),
                    FakeEpisode::new(3, "In Perpetuity", "2022-02-25"),
                ],
            },
            // After the clock's today (2026-11-18): yet to air.
            FakeSeason { number: 2, episodes: vec![FakeEpisode::new(1, "Hello, Ms. Cobel", "2027-01-17")] },
        ],
        ..FakeShow::new(95396, "Severance", "2022-02-18")
    }
}

/// A show library with two episodes of Severance, matched on TMDB, and
/// The Office with its first episode and a file of its second and third,
/// matched too.
async fn server() -> Server {
    server_as(OWNER).await
}

async fn server_as(viewer: Viewer) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(KEY, Vec::new()).await;
    fake.add_show(severance());
    fake.add_show(FakeShow::new(2316, "The Office", "2005-03-24").with_season(1, 6));
    let mut registry = Registry::new();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[5; 32]),
        dir.path().join("cache"),
    );
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "TV Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/shows".into() }],
        })
        .await
        .unwrap();
    let location = added.locations[0].id;
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(Signed(viewer)),
    );
    let s = Server { _dir: dir, clock, db, catalog, api: api.into(), library: added.library.id, location };
    s.add("Severance", 1, &[1], 1).await;
    s.add("Severance", 1, &[2], 2).await;
    s.add("The Office", 1, &[1], 3).await;
    s.add("The Office", 1, &[2, 3], 4).await;
    let matcher = Matcher::new(context, s.catalog.clone(), connections);
    let matched = matcher.match_library(s.library, || false).await.unwrap();
    assert_eq!(matched.matched, 2, "{matched:?}");
    s
}

impl Server {
    async fn add(&self, show: &str, season: i64, numbers: &[i64], n: u8) {
        let (part, guess) = Self::episode_file(show, season, numbers, n);
        self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
    }

    fn episode_file(show: &str, season: i64, numbers: &[i64], n: u8) -> (NewPart, Guess) {
        let number = numbers[0];
        let part = NewPart {
            file: FileFacts {
                path: format!("{show}/Season {season}/{show} S{season:02}E{number:02}.mkv"),
                size: i64::from(n),
                modified: None,
                version: None,
                fingerprint: Some(vec![n; 8]),
            },
            position: 0,
        };
        let guess = Guess {
            kind: "episode",
            title: show.into(),
            year: None,
            ids: Vec::new(),
            edition: None,
            episode: Some(EpisodeGuess {
                season: Some(season),
                numbers: numbers.to_vec(),
                show_folder: show.into(),
                folder: show.into(),
                ..EpisodeGuess::default()
            }),
        };
        (part, guess)
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn get(&self, uri: &str) -> Value {
        let response = self.send(Method::GET, uri, None).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn work(&self, kind: &str, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE kind = ?1 AND title = ?2")
            .bind(kind)
            .bind(title)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_show_has_its_facts_credits_and_seasons_counted() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let detail = s.get(&format!("/api/v1/shows/{show}")).await;
    assert_eq!(detail["title"], "Severance");
    assert_eq!(detail["status"], "continuing");
    assert_eq!(detail["episode_order"], "aired");
    assert_eq!(detail["episode_orders"], json!(["aired"]), "absolute numbers aren't an order TMDB gives");
    assert_eq!(detail["content_rating"], "TV-MA");
    assert_eq!(detail["first_aired"], "2022-02-18", "specials aside");
    assert_eq!(detail["last_aired"], "2022-02-25");
    assert_eq!(detail["next_aired"], "2027-01-17");
    assert_eq!(detail["library"]["id"], s.library.to_string());
    // What the page's facts show, a network as its studio.
    assert_eq!(detail["studios"], json!(["A Network"]));
    assert_eq!(detail["countries"], json!(["US"]));
    assert_eq!(detail["original_language"], "en");
    assert_eq!(
        (&detail["audience_rating"], &detail["audience_votes"], &detail["audience_provider"]),
        (&json!(8.5), &json!(900), &json!("tmdb"))
    );
    let roles: Vec<&str> = detail["credits"].as_array().unwrap().iter().map(|c| c["role"].as_str().unwrap()).collect();
    assert!(roles.contains(&"creator"), "{roles:?}");
    let seasons: Vec<(i64, i64, i64, i64, i64)> = detail["seasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let n = |k: &str| s[k].as_i64().unwrap();
            (n("number"), n("episodes"), n("aired"), n("copied"), n("missing"))
        })
        .collect();
    assert_eq!(seasons, [(1, 3, 3, 2, 1), (2, 1, 0, 0, 0), (0, 1, 1, 0, 1)], "specials last");
}

#[tokio::test]
async fn a_shows_picture_and_sound_sums_up_its_episodes_copies() {
    use transcoder_api::{MediaInfo, MediaStream, StreamKind};
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let stream = |index: i64, kind: StreamKind, language: Option<&str>| MediaStream {
        index,
        kind,
        codec: "aac".into(),
        language: language.map(Into::into),
        ..MediaStream::default()
    };
    let mut hd = stream(0, StreamKind::Video, None);
    (hd.width, hd.height) = (Some(1920), Some(1080));
    let mut uhd = stream(0, StreamKind::Video, None);
    (uhd.width, uhd.height, uhd.dynamic_range) = (Some(3840), Some(2160), Some(transcoder_api::DynamicRange::Hdr10));
    let audio = |index: i64, language: &str, channels: i64| MediaStream {
        channels: Some(channels),
        ..stream(index, StreamKind::Audio, Some(language))
    };
    let commentary = MediaStream { title: Some("Commentary".into()), ..audio(2, "ger", 2) };
    let described = MediaStream { audio_description: true, ..audio(3, "eng", 2) };
    // The first episode in HD, heard in English with a commentary; the
    // second in 4K HDR, in English and French, described too.
    let first = MediaInfo { streams: vec![hd, audio(1, "eng", 6), commentary], ..MediaInfo::default() };
    // French is the original, though second in the file.
    let french = MediaStream { original: true, ..audio(2, "fre", 2) };
    let second = MediaInfo { streams: vec![uhd, audio(1, "eng", 6), french, described], ..MediaInfo::default() };
    for file in s.catalog.files_to_probe(s.location, 1, None, 10).await.unwrap() {
        let info = if file.path.contains("Severance S01E01") {
            &first
        } else if file.path.contains("Severance S01E02") {
            &second
        } else {
            continue;
        };
        // A mark written as null is no mark: the English stream still counts.
        let mut probe = serde_json::to_value(info).unwrap();
        probe["streams"][1]["commentary"] = Value::Null;
        probe["streams"][1]["audio_description"] = Value::Null;
        let probed = catalog::Probed { probe: probe.to_string(), version: 1, media: playback::probe::summary(info) };
        assert!(s.catalog.probed(&file, &probed).await.unwrap());
    }
    let detail = s.get(&format!("/api/v1/shows/{show}")).await;
    assert_eq!(detail["library"]["language"], "en");
    let formats = &detail["formats"];
    let mut pictures: Vec<(i64, &str)> = formats["pictures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["height"].as_i64().unwrap(), p["dynamic_range"].as_str().unwrap()))
        .collect();
    pictures.sort_unstable();
    assert_eq!(pictures, [(1080, "sdr"), (2160, "hdr10")], "each episode's picture");
    let sound: Vec<(&str, i64)> = formats["audio"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["language"].as_str().unwrap(), a["channels"].as_i64().unwrap()))
        .collect();
    // Each file's original leads: the first marks none, so its English is
    // (the show's language); the second marks its French.
    assert_eq!(
        sound,
        [("eng", 6), ("fre", 2)],
        "the originals first, English once, and neither the commentary nor the description"
    );
    assert_eq!(formats["audio_description"], true);

    // Episodes a profile doesn't see aren't summed up: none in a library it
    // doesn't see, and not one its rules hide.
    let elsewhere = catalog::Access::new(Some(vec![Uuid::from_u128(99)]), Vec::new());
    assert_eq!(s.catalog.show_formats(&elsewhere, show).await.unwrap(), catalog::ShowFormats::default());
    let second_episode = s.work("episode", "Half Loop").await;
    {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')")
            .bind(second_episode)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let hidden = catalog::Rule { hidden: vec!["scary".into()], ..catalog::Rule::default() };
    let limited = s.catalog.show_formats(&catalog::Access::new(None, vec![hidden]), show).await.unwrap();
    let heights: Vec<Option<i64>> = limited.pictures.iter().map(|p| p.height).collect();
    assert_eq!(heights, [Some(1080)], "the 4K episode is hidden");
    let heard: Vec<transcoder_api::MediaStream> =
        limited.audio.iter().map(|a| serde_json::from_str(&a.stream).unwrap()).collect();
    assert!(heard.iter().any(|s| s.language.as_deref() == Some("eng")), "the first episode's English: {heard:?}");
    assert!(
        heard.iter().all(|s| s.language.as_deref() != Some("fre") && !s.audio_description),
        "nor its French and its description: {heard:?}"
    );

    // A show with nothing read has nothing to sum up.
    let office = s.work("show", "The Office").await;
    let office = s.get(&format!("/api/v1/shows/{office}")).await;
    assert_eq!(office["formats"], json!({ "pictures": [], "audio": [], "audio_description": false }));
}

/// Where an episode's file marks no track original, the show's original
/// language says which are: its Picture and sound leads with them, and an
/// episode's track says "Original" (playback.md#audio).
#[tokio::test]
async fn an_episodes_unmarked_tracks_in_the_shows_original_language_are_original() {
    use transcoder_api::{MediaInfo, MediaStream, StreamKind};
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Good News About Hell").await;
    let audio = |index: i64, language: &str, channels: i64| MediaStream {
        index,
        kind: StreamKind::Audio,
        codec: "aac".into(),
        language: Some(language.into()),
        channels: Some(channels),
        ..MediaStream::default()
    };
    // The first episode's English dub plays by default, and its French is
    // unmarked; the second's file marks its English stereo original, not
    // its French.
    let video = MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() };
    let dub = MediaStream { default: true, ..audio(1, "eng", 6) };
    let first = MediaInfo { streams: vec![video.clone(), dub, audio(2, "fre", 6)], ..MediaInfo::default() };
    let marked = MediaStream { original: true, ..audio(3, "eng", 2) };
    let second = MediaInfo { streams: vec![video, marked, audio(4, "fre", 2)], ..MediaInfo::default() };
    for file in s.catalog.files_to_probe(s.location, 1, None, 10).await.unwrap() {
        let info = if file.path.contains("Severance S01E01") {
            &first
        } else if file.path.contains("Severance S01E02") {
            &second
        } else {
            continue;
        };
        let probe = serde_json::to_string(info).unwrap();
        let probed = catalog::Probed { probe, version: 1, media: playback::probe::summary(info) };
        assert!(s.catalog.probed(&file, &probed).await.unwrap());
    }
    let sound = |show: &Value| -> Vec<String> {
        let audio = show["formats"]["audio"].as_array().unwrap();
        audio.iter().map(|a| format!("{} {}", a["language"].as_str().unwrap(), a["channels"])).collect()
    };
    let originals = |episode: &Value| -> Vec<(bool, Value)> {
        let tracks = episode["copies"][0]["audio_tracks"].as_array().unwrap();
        tracks.iter().map(|t| (t["original"].as_bool().unwrap(), t["label_marks"].clone())).collect()
    };
    // Severance is English: the first episode's English is its original.
    let english = ["eng 6", "eng 2", "fre 6", "fre 2"];
    assert_eq!(sound(&s.get(&format!("/api/v1/shows/{show}")).await), english);
    let tracks = originals(&s.get(&format!("/api/v1/works/{episode}")).await);
    assert_eq!(tracks, [(true, json!(["original"])), (false, json!([]))], "the English dub is the original");

    // Made in French, as far as TMDB says: the French is the original.
    {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE works SET details = json_set(details, '$.original_language', 'fr') WHERE id = ?1")
            .bind(show)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    // The first episode's French; the second's marked English, but not its
    // French: its file's mark is all that counts.
    let french = ["fre 6", "eng 2", "eng 6", "fre 2"];
    assert_eq!(sound(&s.get(&format!("/api/v1/shows/{show}")).await), french);
    let tracks = originals(&s.get(&format!("/api/v1/works/{episode}")).await);
    assert_eq!(tracks, [(false, json!([])), (true, json!(["original"]))], "the episode's track says so");
}

#[tokio::test]
async fn a_season_lists_its_episodes_with_the_profiles_place() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let first = s.work("episode", "Good News About Hell").await;
    let second = s.work("episode", "Half Loop").await;
    let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1")
        .bind(second)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let played = PlayedTo {
        profile: OWNER.profile,
        work: second,
        copy,
        edition_key: String::new(),
        position: 60_000,
        duration: Some(3_000_000),
        credits: None,
    };
    s.catalog.played_to(&played).await.unwrap();
    {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, seq) VALUES (?1, ?2, 1, 1, 1)",
        )
        .bind(OWNER.profile)
        .bind(first)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let season = s.get(&format!("/api/v1/shows/{show}/seasons/1")).await;
    assert_eq!(season["show"], show.to_string());
    assert_eq!(season["title"], "Season 1");
    let episodes = season["episodes"].as_array().unwrap();
    let rows: Vec<(i64, &str, i64, &str)> = episodes
        .iter()
        .map(|e| {
            (
                e["number"].as_i64().unwrap(),
                e["title"].as_str().unwrap(),
                e["copies"].as_i64().unwrap(),
                e["date"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (1, "Good News About Hell", 1, "2022-02-18"),
            (2, "Half Loop", 1, "2022-02-18"),
            (3, "In Perpetuity", 0, "2022-02-25"),
        ]
    );
    assert_eq!(episodes[0]["absolute"], 1.0);
    let states: Vec<&str> = episodes.iter().map(|e| e["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["here", "here", "missing"]);
    let to_air = s.get(&format!("/api/v1/shows/{show}/seasons/2")).await;
    assert_eq!(to_air["episodes"][0]["state"], "to_air");
    assert_eq!(episodes[0]["watched"], true);
    assert_eq!(episodes[1]["resume"]["position_ms"], 60_000);
    assert_eq!(episodes[2]["available"], false);
    let detail = s.get(&format!("/api/v1/shows/{show}")).await;
    assert_eq!(detail["seasons"][0]["watched"], 1);
    let specials = s.get(&format!("/api/v1/shows/{show}/seasons/0")).await;
    assert_eq!(specials["title"], "Specials");
}

#[tokio::test]
async fn a_file_of_two_episodes_is_one_row() {
    let s = server().await;
    let office = s.work("show", "The Office").await;
    let season = s.get(&format!("/api/v1/shows/{office}/seasons/1")).await;
    let rows: Vec<(i64, Vec<i64>, &str)> = season["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let also = e
                .get("also")
                .map_or(Vec::new(), |a| a.as_array().unwrap().iter().map(|j| j["number"].as_i64().unwrap()).collect());
            (e["number"].as_i64().unwrap(), also, e["state"].as_str().unwrap())
        })
        .collect();
    assert_eq!(
        rows,
        [
            (1, vec![], "here"),
            (2, vec![3], "here"),
            (4, vec![], "missing"),
            (5, vec![], "missing"),
            (6, vec![], "missing"),
        ]
    );
}

#[tokio::test]
async fn what_isnt_a_show_or_season_is_not_found() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    for uri in [
        format!("/api/v1/shows/{episode}"),
        format!("/api/v1/shows/{}", Uuid::from_u128(99)),
        format!("/api/v1/shows/{show}/seasons/7"),
        format!("/api/v1/shows/{episode}/seasons/1"),
        format!("/api/v1/shows/{show}/seasons/one"),
        "/api/v1/shows/severance".to_owned(),
    ] {
        assert_eq!(s.send(Method::GET, &uri, None).await.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn a_show_library_lists_its_shows_with_their_seasons() {
    let s = server().await;
    let list = s.get(&format!("/api/v1/libraries/{}/works", s.library)).await;
    let items = list["items"].as_array().unwrap();
    let mut shows: Vec<(&str, &str, i64, i64)> = items
        .iter()
        .map(|w| {
            (
                w["kind"].as_str().unwrap(),
                w["title"].as_str().unwrap(),
                w["seasons"].as_i64().unwrap(),
                w["copies"].as_i64().unwrap(),
            )
        })
        .collect();
    shows.sort_unstable();
    assert_eq!(
        shows,
        [("show", "Severance", 2, 2), ("show", "The Office", 1, 3)],
        "the shows alone, with their episodes here"
    );

    let home = s.get("/api/v1/home").await;
    let featured = home["featured"].as_array().unwrap();
    assert_eq!(featured.len(), 2, "{home}");
    assert!(featured.iter().all(|item| item["work"]["kind"] == "show" && item["library"] == s.library.to_string()));
    let titles: std::collections::HashSet<_> =
        featured.iter().map(|item| item["work"]["title"].as_str().unwrap()).collect();
    assert_eq!(titles, std::collections::HashSet::from(["Severance", "The Office"]));
}

#[tokio::test]
async fn search_finds_shows_and_episodes_in_their_place() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let found = s.get("/api/v1/search?q=severance").await;
    assert!(
        found["titles"].as_array().unwrap().iter().any(|t| t["kind"] == "show" && t["id"] == show.to_string()),
        "{found}"
    );
    let found = s.get("/api/v1/search?q=half%20loop").await;
    let episode = found["titles"].as_array().unwrap().iter().find(|t| t["kind"] == "episode").unwrap();
    assert_eq!(episode["show"], json!({ "id": show.to_string(), "title": "Severance", "season": 1, "number": 2 }));
}

#[tokio::test]
async fn a_shows_match_is_fixed_by_hand_with_its_seasons() {
    let s = server().await;
    let office = s.work("show", "The Office").await;
    let candidates = s.get("/api/v1/metadata/candidates?title=Severance&kind=show").await;
    assert_eq!(candidates["items"][0]["id"], "95396", "{candidates}");
    let by_tvdb = s.get("/api/v1/metadata/candidates?provider=tvdb&id=371980&kind=show").await;
    assert_eq!(by_tvdb["items"][0]["id"], "95396", "{by_tvdb}");
    let movies_only = s.send(Method::GET, "/api/v1/metadata/candidates?provider=tvdb&id=371980", None).await;
    assert_eq!(movies_only.status(), StatusCode::UNPROCESSABLE_ENTITY, "a movie has no TVDB id here");
    // An episode or a season is matched with its show.
    let episode = s.work("episode", "Half Loop").await;
    let response = s
        .send(
            Method::POST,
            &format!("/api/v1/works/{episode}/match"),
            Some(json!({ "provider": "tmdb", "id": "95396" })),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bad = s.send(Method::GET, "/api/v1/metadata/candidates?title=Severance&kind=album", None).await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // The Office, matched by hand to Severance: its episode joins the
    // show there, with Severance's seasons.
    let response = s
        .send(
            Method::POST,
            &format!("/api/v1/works/{office}/match"),
            Some(json!({ "provider": "tmdb", "id": "95396" })),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK, "{}", json(response).await);
    let shows: Vec<String> = sqlx::query_scalar("SELECT title FROM works WHERE kind = 'show' ORDER BY title")
        .fetch_all(s.db.read())
        .await
        .unwrap();
    assert_eq!(shows, ["Severance"], "merged into the show already there");
    let severance = s.work("show", "Severance").await;
    let season = s.get(&format!("/api/v1/shows/{severance}/seasons/1")).await;
    let copies: Vec<i64> =
        season["episodes"].as_array().unwrap().iter().map(|e| e["copies"].as_i64().unwrap()).collect();
    assert_eq!(copies, [2, 2], "The Office's episodes are Severance's now");
    assert_eq!(season["episodes"][1]["also"][0]["number"], 3, "its second and third in one file, one row");
}

/// Marks `work` watched for the owner, as a mark by hand would.
async fn mark(s: &Server, work: Uuid) {
    let response =
        s.send(Method::PUT, &format!("/api/v1/works/{work}/watched"), Some(json!({ "watched": true }))).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_show_library_filters_by_watch_status_and_genre() {
    let s = server().await;
    let titles = |list: Value| -> Vec<String> {
        list["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
    };
    let at = |query: &str| format!("/api/v1/libraries/{}/works?{query}", s.library);
    assert_eq!(titles(s.get(&at("watch=not_started")).await), ["The Office", "Severance"], "by sort title");
    let card =
        |list: Value| list["items"].as_array().unwrap().iter().find(|w| w["title"] == "Severance").unwrap().clone();
    let before = card(s.get(&at("")).await);
    assert_eq!(
        (before["left"].as_i64(), before["watched_episodes"].as_i64()),
        (Some(2), Some(0)),
        "not begun: no badge"
    );
    mark(&s, s.work("episode", "Good News About Hell").await).await;
    let after = card(s.get(&at("")).await);
    assert_eq!((after["left"].as_i64(), after["watched_episodes"].as_i64()), (Some(1), Some(1)), "begun: one left");
    assert_eq!(titles(s.get(&at("watch=started")).await), ["Severance"]);
    assert_eq!(titles(s.get(&at("watch=not_started")).await), ["The Office"]);
    mark(&s, s.work("episode", "Half Loop").await).await;
    let watched = s.get(&at("watch=watched")).await;
    assert_eq!(watched["total"], 1, "every episode aired here is watched");
    assert_eq!(titles(watched), ["Severance"]);
    let drama = s.get(&at("genre=Drama")).await;
    assert_eq!(drama["total"], 1);
    assert_eq!(titles(drama), ["Severance"]);
    assert!(titles(s.get(&at("genre=Drama&watch=not_started")).await).is_empty());
    let bad = s.send(Method::GET, &at("watch=halfway"), None).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_library_lists_its_genres_with_their_counts() {
    let s = server().await;
    let genres = s.get(&format!("/api/v1/libraries/{}/genres", s.library)).await;
    assert_eq!(
        genres["items"],
        json!([{ "name": "Drama", "works": 1 }, { "name": "Mystery", "works": 1 }]),
        "{genres}"
    );
    let missing = s.send(Method::GET, &format!("/api/v1/libraries/{}/genres", Uuid::from_u128(99)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_episodes_page_says_where_it_is_in_its_show() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    let work = s.get(&format!("/api/v1/works/{episode}")).await;
    assert_eq!(work["show"], json!({ "id": show.to_string(), "title": "Severance", "season": 1, "number": 2 }));
    let whole = s.get(&format!("/api/v1/works/{show}")).await;
    assert!(whole.get("show").is_none(), "only an episode has one");
}

/// Unmarked streams at one place in their files, across episodes, come in
/// a fixed order: the newest copy's first.
#[tokio::test]
async fn a_shows_streams_at_one_place_come_newest_copy_first() {
    use transcoder_api::{MediaInfo, MediaStream, StreamKind};
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let audio = |language: &str| MediaStream {
        index: 1,
        kind: StreamKind::Audio,
        codec: "aac".into(),
        language: Some(language.into()),
        channels: Some(2),
        ..MediaStream::default()
    };
    // Neither in the show's original language, nor marked.
    let first = MediaInfo { streams: vec![audio("ger")], ..MediaInfo::default() };
    let second = MediaInfo { streams: vec![audio("ita")], ..MediaInfo::default() };
    for file in s.catalog.files_to_probe(s.location, 1, None, 10).await.unwrap() {
        let info = if file.path.contains("Severance S01E01") {
            &first
        } else if file.path.contains("Severance S01E02") {
            &second
        } else {
            continue;
        };
        let probe = serde_json::to_string(info).unwrap();
        let probed = catalog::Probed { probe, version: 1, media: playback::probe::summary(info) };
        assert!(s.catalog.probed(&file, &probed).await.unwrap());
    }
    let (one, two) = (s.work("episode", "Good News About Hell").await, s.work("episode", "Half Loop").await);
    let arrived = async |first: Uuid, then: Uuid| {
        let mut tx = s.db.write().await.unwrap();
        for (work, added) in [(first, 1_000), (then, 2_000)] {
            sqlx::query("UPDATE copies SET added = ?2 WHERE work_id = ?1")
                .bind(work)
                .bind(added)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let show = s.get(&format!("/api/v1/shows/{show}")).await;
        let audio = show["formats"]["audio"].as_array().unwrap().clone();
        audio.iter().map(|a| a["language"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(arrived(one, two).await, ["ita", "ger"], "the second episode's copy is the newest");
    assert_eq!(arrived(two, one).await, ["ger", "ita"], "then the first's");
}

#[tokio::test]
async fn a_show_reads_the_current_probe_and_skips_unreadable_streams() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let uri = format!("/api/v1/shows/{show}");
    let file = s
        .catalog
        .files_to_probe(s.location, 1, None, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|f| f.path.contains("Severance S01E01"))
        .unwrap();
    let update = async |version, probe: &str| {
        let media = catalog::MediaSummary { width: Some(1920), height: Some(1080), ..Default::default() };
        assert!(s.catalog.probed(&file, &catalog::Probed { version, probe: probe.into(), media }).await.unwrap());
        let detail = s.get(&uri).await;
        assert_eq!(detail["formats"]["pictures"][0]["width"], 1920);
        detail["formats"]["audio"].clone()
    };
    let mixed = json!({"streams": [null, "text", 7, {}, {"kind":"audio"},
        {"kind":"audio","index":1,"language":"eng","channels":2},
        {"kind":"audio","index":1,"language":"eng","channels":2,"codec":"aac"}]});
    assert_eq!(update(1, &mixed.to_string()).await, json!([{"language":"eng","channels":2}]));
    assert_eq!(update(2, "{").await, json!([]));
    assert_eq!(
        update(3, r#"{"streams":[{"kind":"audio","index":1,"language":"ita"}]}"#).await,
        json!([{"language":"ita"}])
    );
}

#[tokio::test]
async fn a_failed_credit_read_fails_the_whole_detail_response() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let episode = s.work("episode", "Half Loop").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DROP TABLE credits").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    for uri in [format!("/api/v1/shows/{show}"), format!("/api/v1/works/{episode}")] {
        assert_eq!(s.send(Method::GET, &uri, None).await.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
    let missing = format!("/api/v1/shows/{episode}");
    assert_eq!(s.send(Method::GET, &missing, None).await.status(), StatusCode::NOT_FOUND);
}
