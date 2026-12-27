//! What the web client's watching pages read: Home's rows, a work with its
//! copies and what each offers, and the profile's place in lists.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use api::{Api, Viewer};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use catalog::{Access, FileFacts, Guess, NewLibrary, NewLocation, NewPart, PlayedTo, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::{As, Served, as_viewer};

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
const ALEX: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    context: Context,
    catalog: catalog::Catalog,
    connections: integrations::Connections,
    api: Served,
    library: Uuid,
    heat: Uuid,
    ronin: Uuid,
}

fn stream(index: i64, kind: StreamKind, codec: &str, language: Option<&str>) -> MediaStream {
    MediaStream { index, kind, codec: codec.into(), language: language.map(Into::into), ..MediaStream::default() }
}

/// A movie library with Heat, read, with a French subtitle file beside
/// it, and Ronin, not yet read; Sam is 2 minutes into Heat.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Heat (1995).mkv"), b"heat").unwrap();
    std::fs::write(media.path().join("Heat (1995).fr.srt"), b"1\n00:00:01,000 --> 00:00:02,000\nBonjour\n").unwrap();
    std::fs::write(media.path().join("Ronin (1998).mkv"), b"ronin").unwrap();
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
    let mut video = stream(0, StreamKind::Video, "h264", None);
    (video.width, video.height) = (Some(1920), Some(800));
    let mut main = stream(1, StreamKind::Audio, "eac3", Some("eng"));
    (main.channels, main.default, main.original) = (Some(6), true, true);
    let mut commentary = stream(2, StreamKind::Audio, "aac", Some("eng"));
    (commentary.channels, commentary.title) = (Some(2), Some("Commentary".into()));
    let mut forced = stream(3, StreamKind::Subtitle, "subrip", Some("eng"));
    forced.forced = true;
    let mut described = stream(4, StreamKind::Audio, "aac", Some("eng"));
    (described.channels, described.audio_description) = (Some(2), true);
    let info = MediaInfo {
        container: Some("matroska".into()),
        duration_ms: Some(600_000),
        streams: vec![video, main, commentary, forced, described],
        ..MediaInfo::default()
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        if !file.path.starts_with("Heat") {
            continue;
        }
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let work = |title: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM works WHERE title = ?1")
                .bind(title)
                .fetch_one(db.read())
                .await
                .unwrap()
        }
    };
    let (heat, ronin) = (work("Heat").await, work("Ronin").await);
    let copy: Uuid =
        sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1").bind(heat).fetch_one(db.read()).await.unwrap();
    let played = PlayedTo {
        profile: SAM.profile,
        work: heat,
        copy,
        edition_key: String::new(),
        position: 120_000,
        duration: Some(600_000),
        credits: None,
    };
    catalog.played_to(&played).await.unwrap();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts::Accounts::new(context.clone(), db.clone()),
        catalog.clone(),
        connections.clone(),
        jobs::Jobs::builder(context.clone(), db.clone()).build(),
        Arc::new(As),
    );
    Server {
        _dir: dir,
        _media: media,
        db,
        context,
        catalog,
        connections,
        api: api.into(),
        library: library.library.id,
        heat,
        ronin,
    }
}

impl Server {
    async fn get(&self, viewer: Option<Viewer>, uri: &str) -> Response {
        let request = as_viewer(Request::builder().uri(uri), viewer).body(Body::empty()).unwrap();
        self.api.router().oneshot(request).await.unwrap()
    }

    async fn json(&self, viewer: Viewer, uri: &str) -> Value {
        let response = self.get(Some(viewer), uri).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    /// The libraries with their resume hints: asked again while a slow
    /// computer leaves them out, as a client's next request has them.
    async fn hinted(&self, viewer: Viewer) -> Value {
        for _ in 0..500 {
            let libraries = self.json(viewer, "/api/v1/libraries").await;
            if !libraries["resume_layout"].is_null() {
                return libraries;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the hints never came");
    }
}

fn titles(row: &Value) -> Vec<&str> {
    row["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap()).collect()
}

fn carousel(home: &Value) -> Vec<&str> {
    home["featured"].as_array().map_or(Vec::new(), |f| f.iter().map(|f| f["work"]["title"].as_str().unwrap()).collect())
}

/// The carousel (catalog.md#homes-carousel): the profile's libraries take
/// turns in its own order, without what it watched or took off Continue
/// Watching.
#[tokio::test]
async fn homes_carousel_takes_turns_between_libraries_and_leaves_out_whats_watched() {
    let s = server().await;
    let new = NewLibrary {
        name: "Classics".into(),
        kind: "movies".into(),
        language: "en".into(),
        country: "US".into(),
        locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/Classics".into() }],
    };
    let classics = s.catalog.add_library(new).await.unwrap();
    let mut films = Vec::new();
    for (n, title) in [(1, "Casablanca"), (2, "Laura"), (3, "Gilda")] {
        let path = format!("{title}.mkv");
        let file = FileFacts { path, size: 9, modified: None, version: None, fingerprint: Some(vec![9, n]) };
        let title = title.to_owned();
        let guess = Guess { kind: "movie", title, year: None, ids: Vec::new(), edition: None, episode: None };
        let part = vec![NewPart { file, position: 0 }];
        let film = s.catalog.add_copy(classics.locations[0].id, part, &guess).await.unwrap();
        s.exec(
            "UPDATE library_works SET added = (SELECT max(added) + 1 FROM library_works) WHERE work_id = ?1",
            &[film],
        )
        .await;
        films.push(film);
    }
    s.exec("UPDATE library_works SET added = 0 WHERE work_id = ?1", &[s.ronin]).await;
    let classics = classics.library.id;
    // Alex has watched nothing; Sam is part way through Heat.
    let alex = s.json(ALEX, "/api/v1/home").await;
    assert_eq!(carousel(&alex), ["Heat", "Gilda", "Ronin", "Laura", "Casablanca"], "{alex}");
    let shown = async || {
        let home = s.json(SAM, "/api/v1/home").await;
        carousel(&home).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(shown().await, ["Ronin", "Gilda", "Laura", "Casablanca"]);
    // Taken off Continue Watching, Heat isn't put above it instead.
    s.catalog.hide_from_continue(SAM.profile, s.heat, true).await.unwrap();
    assert_eq!(shown().await, ["Ronin", "Gilda", "Laura", "Casablanca"]);
    s.catalog.mark_watched(SAM.profile, films[2], catalog::Mark::Watched).await.unwrap();
    assert_eq!(shown().await, ["Ronin", "Laura", "Casablanca"]);
    // Its own order of the libraries, and none of one it hides.
    s.catalog.set_profile_libraries(SAM.profile, Some(&[classics, s.library]), &[]).await.unwrap();
    assert_eq!(shown().await, ["Laura", "Ronin", "Casablanca"]);
    s.catalog.set_profile_libraries(SAM.profile, Some(&[classics, s.library]), &[classics]).await.unwrap();
    assert_eq!(shown().await, ["Ronin"]);
}

#[tokio::test]
async fn home_continues_what_the_profile_was_watching_then_what_arrived() {
    let s = server().await;
    let hints = s.hinted(SAM).await;
    assert_eq!(hints["resume_layout"], true);
    assert_eq!(hints["items"][0]["resume_layout"], true);
    assert_eq!(s.hinted(ALEX).await["resume_layout"], false);
    let home = s.json(SAM, "/api/v1/home").await;
    let featured = home["featured"].as_array().unwrap();
    // The carousel leaves Heat to Continue Watching.
    assert_eq!(carousel(&home), ["Ronin"], "{home}");
    assert!(featured.iter().all(|item| item["library"] == s.library.to_string() && item["work"]["available"] == true));
    let rows = home["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{home}");
    assert_eq!(
        (rows[0]["kind"].as_str(), rows[0]["title"].as_str()),
        (Some("continue_watching"), Some("Continue Watching"))
    );
    assert_eq!(titles(&rows[0]), ["Heat"]);
    assert_eq!(rows[0]["items"][0]["resume"]["position_ms"], 120_000);
    assert_eq!(rows[0]["items"][0]["resume"]["duration_ms"], 600_000);
    assert!(rows[0].get("library").is_none());
    assert_eq!(rows[1]["kind"], "recently_added");
    assert_eq!(rows[1]["title"], "Recently Added in Movies");
    assert_eq!(rows[1]["library"], s.library.to_string());
    let mut arrived = titles(&rows[1]);
    arrived.sort_unstable();
    assert_eq!(arrived, ["Heat", "Ronin"]);

    // Another profile's place isn't this one's.
    let other = s.json(ALEX, "/api/v1/home").await;
    let rows = other["rows"].as_array().unwrap();
    assert_eq!(rows.iter().map(|r| r["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["recently_added"]);
    assert!(rows[0]["items"].as_array().unwrap().iter().all(|w| w.get("resume").is_none()));
}

#[tokio::test]
async fn homes_rows_follow_the_profiles_own_order_of_the_libraries() {
    let s = server().await;
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Alien (1979).mkv"), b"alien").unwrap();
    let connection = sources_local::this_computer(&s.connections).await.unwrap();
    let films = s
        .catalog
        .add_library(NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scan::Scanner::new(s.context.clone(), s.catalog.clone(), s.connections.clone())
        .scan(films.locations[0].id, || false)
        .await
        .unwrap();
    let films = films.library.id;
    let libraries = |home: &Value| -> Vec<String> {
        home["rows"].as_array().unwrap().iter().filter_map(|r| r["library"].as_str().map(str::to_owned)).collect()
    };
    let shared = vec![s.library.to_string(), films.to_string()];
    assert_eq!(libraries(&s.json(SAM, "/api/v1/home").await), shared, "the shared order");
    s.catalog.set_profile_libraries(SAM.profile, Some(&[films, s.library]), &[]).await.unwrap();
    let own = vec![films.to_string(), s.library.to_string()];
    assert_eq!(libraries(&s.json(SAM, "/api/v1/home").await), own, "Sam's own order");
    assert_eq!(libraries(&s.json(ALEX, "/api/v1/home").await), shared, "another profile's stays the shared one");
    // Hiding keeps the order, and leaves the hidden library's row out.
    s.catalog.set_hidden_libraries(SAM.profile, &catalog::Access::everything(), &[s.library]).await.unwrap();
    let home = s.json(SAM, "/api/v1/home").await;
    assert_eq!(libraries(&home), [films.to_string()]);
    let featured = home["featured"].as_array().unwrap();
    assert_eq!(featured.len(), 1, "{home}");
    assert_eq!(featured[0]["work"]["title"], "Alien");
    s.catalog.set_hidden_libraries(SAM.profile, &catalog::Access::everything(), &[]).await.unwrap();
    assert_eq!(libraries(&s.json(SAM, "/api/v1/home").await), own, "shown again, in Sam's order still");
}

#[tokio::test]
async fn a_watched_work_leaves_continue_watching() {
    let s = server().await;
    assert_eq!(s.hinted(SAM).await["resume_layout"], true);
    let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1")
        .bind(s.heat)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let played = PlayedTo {
        profile: SAM.profile,
        work: s.heat,
        copy,
        edition_key: String::new(),
        position: 590_000,
        duration: Some(600_000),
        credits: None,
    };
    s.catalog.played_to(&played).await.unwrap();
    assert_eq!(s.hinted(SAM).await["resume_layout"], false);
    let home = s.json(SAM, "/api/v1/home").await;
    assert_eq!(home["rows"][0]["kind"], "recently_added", "{home}");
    let heat = home["rows"][0]["items"].as_array().unwrap().iter().find(|w| w["title"] == "Heat").unwrap();
    assert_eq!(heat["watched"], true);
}

#[tokio::test]
async fn a_work_has_its_copies_tracks_and_the_profiles_place() {
    let s = server().await;
    let heat = s.json(SAM, &format!("/api/v1/works/{}", s.heat)).await;
    assert_eq!((heat["title"].as_str(), heat["year"].as_i64()), (Some("Heat"), Some(1995)));
    assert_eq!(heat["available"], true);
    assert_eq!(heat["watched"], false);
    assert_eq!(heat["resume"]["position_ms"], 120_000);
    assert_eq!(heat["duration_ms"], 600_000);
    assert_eq!(heat["library"]["name"], "Movies");
    assert_eq!(heat["library"]["id"], s.library.to_string());
    assert_eq!(heat["library"]["language"], "en", "what Original language is said against");
    let copies = heat["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 1);
    let copy = &copies[0];
    assert_eq!((copy["width"].as_i64(), copy["height"].as_i64()), (Some(1920), Some(800)));
    assert_eq!(copy["dynamic_range"], "sdr");
    assert_eq!(copy["available"], true);
    let audio: Vec<i64> = copy["audio_tracks"].as_array().unwrap().iter().map(|a| a["id"].as_i64().unwrap()).collect();
    assert_eq!(audio, [1, 2, 4]);
    assert_eq!(copy["audio_tracks"][0]["channels"], 6);
    assert_eq!(copy["audio_tracks"][1]["title"], "Commentary");
    let described: Vec<bool> =
        copy["audio_tracks"].as_array().unwrap().iter().map(|a| a["audio_description"] == true).collect();
    assert_eq!(described, [false, false, true], "as the file marks it");
    let marks =
        |key: &str| -> Vec<bool> { copy["audio_tracks"].as_array().unwrap().iter().map(|a| a[key] == true).collect() };
    assert_eq!(marks("commentary"), [false, true, false], "by its title");
    assert_eq!(marks("original"), [true, false, false], "as the file marks it");
    assert_eq!(marks("hearing_impaired"), [false, false, false]);
    let labelled: Vec<&Value> = copy["audio_tracks"].as_array().unwrap().iter().map(|a| &a["label_marks"]).collect();
    assert_eq!(
        labelled,
        [&json!(["original"]), &json!([]), &json!(["audio_description"])],
        "a label says what its title doesn't: Commentary is the title"
    );
    assert_eq!(copy["audio"], 1, "the file's default");
    let subtitles = copy["subtitle_tracks"].as_array().unwrap();
    assert_eq!(subtitles.len(), 2, "the file's and the one beside it: {subtitles:?}");
    assert_eq!(subtitles[0]["forced"], true);
    assert_eq!(subtitles[0]["label_marks"], json!(["forced"]));
    assert_eq!(subtitles[1]["external"], true);
    assert_eq!(copy["subtitles"], 3, "forced, in the audio's language");
    // Picture and sound: its main audio, not the commentary; described.
    assert_eq!(
        heat["formats"],
        json!({
            "pictures": [{ "width": 1920, "height": 800, "dynamic_range": "sdr" }],
            "audio": [{ "language": "eng", "channels": 6 }],
            "audio_description": true,
        })
    );

    // Not yet read: no tracks, and nothing shows.
    let ronin = s.json(SAM, &format!("/api/v1/works/{}", s.ronin)).await;
    assert!(ronin.get("resume").is_none());
    assert_eq!(ronin["copies"][0]["audio_tracks"], Value::Array(Vec::new()));
    assert_eq!(ronin["copies"][0]["subtitles"], Value::Null);
    assert_eq!(ronin["formats"], json!({ "pictures": [], "audio": [], "audio_description": false }));
}

#[tokio::test]
async fn a_work_that_isnt_there_or_unsigned_is_refused() {
    let s = server().await;
    let missing = s.get(Some(SAM), &format!("/api/v1/works/{}", Uuid::from_u128(99))).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let garbled = s.get(Some(SAM), "/api/v1/works/heat").await;
    assert_eq!(garbled.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.get(None, &format!("/api/v1/works/{}", s.heat)).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.get(None, "/api/v1/home").await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_library_lists_the_profiles_place_in_each_work() {
    let s = server().await;
    let list = s.json(SAM, &format!("/api/v1/libraries/{}/works", s.library)).await;
    let heat = list["items"].as_array().unwrap().iter().find(|w| w["title"] == "Heat").unwrap();
    assert_eq!(heat["resume"]["position_ms"], 120_000);
    assert_eq!(heat["watched"], false);
    assert!(heat.get("backdrop").is_none(), "lists don't carry backdrops");
    let theirs = s.json(ALEX, &format!("/api/v1/libraries/{}/works", s.library)).await;
    assert!(theirs["items"].as_array().unwrap().iter().all(|w| w.get("resume").is_none()));
}

/// Collections of one title in two libraries are one row on Home, merged
/// into the order they share; one in its own order is joined after the
/// other instead (catalog.md#pinned-rows).
#[tokio::test]
async fn same_titled_collections_merge_into_the_order_they_share() {
    let s = server().await;
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Alien (1979).mkv"), b"alien").unwrap();
    let connection = sources_local::this_computer(&s.connections).await.unwrap();
    let films = s
        .catalog
        .add_library(NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scan::Scanner::new(s.context.clone(), s.catalog.clone(), s.connections.clone())
        .scan(films.locations[0].id, || false)
        .await
        .unwrap();
    // Smart ones sorted by title, the order they share.
    let favorites = |library: Uuid| catalog::NewCollection {
        library,
        title: "Favorites".into(),
        summary: None,
        rule: Some(
            catalog::SmartRule::parse(&serde_json::json!({ "version": 1, "kind": "movie", "sort": { "by": "title" },
                "match": { "all": [ { "field": "title", "op": "is", "values": ["Ronin", "Heat", "Alien"] } ] } }))
            .unwrap(),
        ),
        works: Vec::new(),
        builtin: None,
        kept_by: None,
    };
    let ours = s.catalog.add_collection(favorites(s.library)).await.unwrap();
    let theirs = s.catalog.add_collection(favorites(films.library.id)).await.unwrap();
    s.catalog.set_rows(catalog::RowPlace::Home, &[ours.id, theirs.id]).await.unwrap();
    let row = async || {
        let home = s.json(ALEX, "/api/v1/home").await;
        let rows = home["rows"].as_array().unwrap().clone();
        let row = rows.into_iter().find(|r| r["title"] == "Favorites").expect("the row");
        titles(&row).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(row().await, ["Alien", "Heat", "Ronin"], "both by title: one order");
    let by_release = catalog::CollectionChange { sort: Some("release".into()), ..Default::default() };
    s.catalog.change_collection(ours.id, by_release).await.unwrap();
    assert_eq!(row().await, ["Heat", "Ronin", "Alien"], "orders of their own: one after the other");
}

impl Server {
    async fn exec(&self, sql: &'static str, ids: &[Uuid]) {
        let mut tx = self.db.write().await.unwrap();
        let mut query = sqlx::query(sql);
        for id in ids {
            query = query.bind(*id);
        }
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

/// A card says whether a title plays by every copy the profile sees
/// (catalog.md#availability-and-wants), on Home and a library's home too:
/// one with a drive away plays from another library, though Home hides it.
#[tokio::test]
async fn a_row_says_a_title_plays_when_it_does_from_another_library() {
    let s = server().await;
    let other = s
        .catalog
        .add_library(NewLibrary {
            name: "Movies 4K".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/Movies 4K".into() }],
        })
        .await
        .unwrap();
    s.exec("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', '949', ?1)", &[s.heat])
        .await;
    let file = FileFacts {
        path: "Heat (1995).mkv".into(),
        size: 9,
        modified: None,
        version: None,
        fingerprint: Some(vec![9]),
    };
    let heat = Guess {
        kind: "movie",
        title: "Heat".into(),
        year: Some(1995),
        ids: vec![("tmdb", "949".into())],
        edition: None,
        episode: None,
    };
    s.catalog.add_copy(other.locations[0].id, vec![NewPart { file, position: 0 }], &heat).await.unwrap();
    let away = s.catalog.library(s.library).await.unwrap().unwrap().locations[0].id;
    s.catalog.set_reachable(away, false).await.unwrap();
    s.catalog.set_hidden_libraries(SAM.profile, &Access::everything(), &[other.library.id]).await.unwrap();
    s.catalog.set_listed(SAM.profile, s.heat, true).await.unwrap();

    let library_home = format!("/api/v1/libraries/{}/home", s.library);
    for (uri, kinds) in [
        ("/api/v1/home", vec!["continue_watching", "my_list", "recently_added"]),
        (library_home.as_str(), vec!["continue_watching", "collection"]),
    ] {
        let home = s.json(SAM, uri).await;
        for kind in kinds {
            let row = home["rows"].as_array().unwrap().iter().find(|row| row["kind"] == kind);
            let items = row.unwrap_or_else(|| panic!("{kind} in {home}"))["items"].as_array().unwrap();
            let heat = items.iter().find(|item| item["title"] == "Heat").unwrap();
            assert_eq!((&heat["available"], &heat["copies"]), (&json!(true), &json!(2)), "{kind} in {uri}: {heat}");
            // Ronin's only copy is away.
            if let Some(ronin) = items.iter().find(|item| item["title"] == "Ronin") {
                assert_eq!(ronin["available"], false, "{kind} in {uri}: {ronin}");
            }
        }
    }
}

#[tokio::test]
async fn home_has_because_you_watched_and_coming_soon_before_my_list() {
    let s = server().await;
    // Sam finished Heat; TMDB recommends Ronin, which is here and isn't on
    // the carousel of arrivals.
    let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1")
        .bind(s.heat)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let played = PlayedTo {
        profile: SAM.profile,
        work: s.heat,
        copy,
        edition_key: String::new(),
        position: 590_000,
        duration: Some(600_000),
        credits: None,
    };
    s.catalog.played_to(&played).await.unwrap();
    s.exec("UPDATE library_works SET added = NULL WHERE work_id = ?1", &[s.ronin]).await;
    s.exec("INSERT INTO work_ids (provider, kind, value, work_id) VALUES ('tmdb', 'movie', '501', ?1)", &[s.ronin])
        .await;
    s.exec(
        "INSERT INTO work_related (work_id, list, position, provider, value) VALUES (?1, 'recommended', 0, 'tmdb', '501')",
        &[s.heat],
    )
    .await;
    // A show Sam follows, its next episode airing in two days.
    let (show, episode) = (Uuid::from_u128(900), Uuid::from_u128(901));
    s.exec(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'show', ?1, 'en', 'Severance', 'severance', 'provider', 0)",
        &[show],
    )
    .await;
    s.exec(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, date, \"index\", origin, seq)
         VALUES (?1, 'episode', ?2, ?2, 'en', 'Cold Harbor', 'cold harbor', '2026-11-20', 10, 'provider', 0)",
        &[episode, show],
    )
    .await;
    s.exec(
        "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable)
         VALUES (?1, ?2, ?2, 'show', 1, 1)",
        &[s.library, show],
    )
    .await;
    s.exec("INSERT INTO work_states (profile_id, work_id, listed, seq) VALUES (?1, ?2, 1, 1)", &[SAM.profile, show])
        .await;
    // Its backdrop: a Coming soon card is 16:9, so not its poster.
    s.exec(
        "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
         VALUES (?1, ?2, 'backdrop', 'provider', 'blob:0b', 1280, 720, 1)",
        &[Uuid::from_u128(902), show],
    )
    .await;

    let home = s.json(SAM, "/api/v1/home").await;
    let rows = home["rows"].as_array().unwrap();
    let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds[..3], ["because_you_watched", "coming_soon", "my_list"], "{home}");
    assert_eq!(rows[0]["title"], "Because you watched Heat");
    assert_eq!(rows[0]["from"], json!(s.heat));
    assert_eq!(titles(&rows[0]), ["Ronin"]);
    assert_eq!(rows[1]["title"], "Coming soon");
    assert_eq!(rows[1]["items"], json!([]));
    let coming = &rows[1]["episodes"][0];
    assert_eq!(coming["id"], json!(episode));
    assert_eq!(
        (&coming["title"], &coming["airs"], &coming["number"]),
        (&json!("Cold Harbor"), &json!("2026-11-20"), &json!(10))
    );
    assert_eq!(coming["show"]["title"], "Severance");
    assert_eq!(coming["show"]["backdrop"]["hash"], "0b", "{coming}");
    assert!(coming.get("still").is_none(), "no still yet: {coming}");
    // The episode's own still, once it has one, is the card's.
    s.exec(
        "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
         VALUES (?1, ?2, 'thumb', 'provider', 'blob:0c', 1280, 720, 1)",
        &[Uuid::from_u128(903), episode],
    )
    .await;
    let home = s.json(SAM, "/api/v1/home").await;
    assert_eq!(home["rows"][1]["episodes"][0]["still"]["hash"], "0c", "{home}");
    // Ronin arrives: it's on the carousel, so not on Because you watched,
    // which has nothing else to show.
    s.exec("UPDATE library_works SET added = 4102444800000 WHERE work_id = ?1", &[s.ronin]).await;
    let home = s.json(SAM, "/api/v1/home").await;
    assert_eq!(home["featured"][0]["work"]["title"], "Ronin", "{home}");
    let kinds: Vec<&str> = home["rows"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert!(!kinds.contains(&"because_you_watched"), "{kinds:?}");
    // Neither is another profile's.
    let other = s.json(ALEX, "/api/v1/home").await;
    let kinds: Vec<&str> = other["rows"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert!(!kinds.contains(&"because_you_watched") && !kinds.contains(&"coming_soon"), "{kinds:?}");
}

#[tokio::test]
async fn a_bokmal_library_reads_norwegian_as_its_own_language() {
    let s = server().await;
    s.exec("UPDATE works SET details = json_set(details, '$.original_language', 'no') WHERE id = ?1", &[s.heat]).await;
    s.exec("UPDATE libraries SET language = 'nb-NO'", &[]).await;
    let page = format!("/api/v1/works/{}", s.heat);
    assert_eq!(s.json(SAM, &page).await["original_language"], "nb");
    s.exec("UPDATE libraries SET language = 'nn'", &[]).await;
    assert_eq!(s.json(SAM, &page).await["original_language"], "no");
}

#[tokio::test]
async fn home_can_omit_the_carousel_but_not_a_failed_row() {
    let s = server().await;
    // Only the carousel asks SQLite for this index by name.
    s.exec("DROP INDEX library_works_by_added", &[]).await;
    let home = s.json(SAM, "/api/v1/home").await;
    assert!(home.get("featured").is_none());
    assert_eq!(titles(&home["rows"][0]), ["Heat"]);
    assert_eq!(titles(&home["rows"][1]).len(), 2);

    s.exec("ALTER TABLE collections RENAME COLUMN home_position TO unavailable", &[]).await;
    assert_eq!(s.get(Some(SAM), "/api/v1/home").await.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
