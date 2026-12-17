//! Title logos from TMDB (catalog.md#artwork): a movie's and a show's
//! chosen in the library's language, then the work's own, then any, SVGs
//! asked for as PNGs, all at their full size, a local `clearlogo.png`
//! winning over them, each served with its see-through parts kept, and
//! its tone given with the work and on Home's carousel; an administrator
//! chooses one, or none. TMDB is a local stand-in.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::Response;
use catalog::{Catalog, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Role};
use metadata::Blobs;
use metadata_tmdb::fake::{FakeMovie, FakeShow, FakeTmdb, LOGOS};
use serde_json::json;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// The header a request is made as an administrator with.
const AS_ADMIN: &str = "x-test-admin";
const TMDB: &str = "https://image.tmdb.org/t/p/original/";
/// Logos with none in English.
const NO_ENGLISH: &[(&str, Option<&str>)] =
    &[("logo-fr.png", Some("fr")), ("logo-none.png", None), ("logo-ja.png", Some("ja"))];
/// Logos with none in French.
const NO_FRENCH: &[(&str, Option<&str>)] =
    &[("logo-en.png", Some("en")), ("logo-none.png", None), ("logo-ja.png", Some("ja"))];
/// Logos whose one in English is an SVG.
const SVG_IN_ENGLISH: &[(&str, Option<&str>)] = &[("logo-none.png", None), ("logo-en.svg", Some("en"))];

struct Signed;

impl Auth for Signed {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let admin = headers.contains_key(AS_ADMIN);
        Box::pin(std::future::ready(Some(Viewer { admin, ..MEMBER })))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    api: Api,
    catalog: Catalog,
    blobs: Blobs,
    fake: FakeTmdb,
    connections: Connections,
}

/// A PNG of `width` by `height` in gold, see-through on its left half.
fn see_through(width: u32, height: u32) -> Vec<u8> {
    see_through_in(width, height, [240, 200, 40])
}

/// A PNG of `width` by `height` in `color`, see-through on its left half.
fn see_through_in(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let picture = image::RgbaImage::from_fn(width, height, |x, _| {
        image::Rgba([color[0], color[1], color[2], if x < width / 2 { 0 } else { 255 }])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// A movie library in English with Heat (a `clearlogo.png` in its folder,
/// and [`LOGOS`]), Sicario ([`SVG_IN_ENGLISH`]), Ronin and The Raid (with
/// [`NO_ENGLISH`]; The Raid's
/// Japanese logos can't be read), and a show library in French with
/// Severance ([`NO_FRENCH`]), Bluey ([`LOGOS`]) and Dark ([`NO_FRENCH`],
/// its Japanese logos can't be read), all matched on TMDB. Each is made in
/// Japanese, for the test, so the library's language never is.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(
        KEY,
        vec![
            FakeMovie { logos: LOGOS, original_language: "ja", ..FakeMovie::new(949, "Heat", "1995-12-15") },
            FakeMovie { logos: NO_ENGLISH, original_language: "ja", ..FakeMovie::new(8195, "Ronin", "1998-09-25") },
            FakeMovie { logos: NO_ENGLISH, original_language: "ja", ..FakeMovie::new(94329, "The Raid", "2011-09-08") },
            FakeMovie {
                logos: SVG_IN_ENGLISH,
                original_language: "ja",
                ..FakeMovie::new(273_481, "Sicario", "2015-09-18")
            },
        ],
    )
    .await;
    fake.garble_images("movie", "94329");
    fake.garble_images("tv", "70523");
    for (id, name, logos) in [(95396, "Severance", NO_FRENCH), (82728, "Bluey", LOGOS), (70523, "Dark", NO_FRENCH)] {
        fake.add_show(FakeShow {
            logos,
            original_language: "ja",
            ..FakeShow::new(id, name, "2018-10-01").with_season(1, 1)
        });
    }
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let local = sources_local::this_computer(&connections).await.unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let blobs = Blobs::new(dir.path().join("blobs"));

    let media = tempfile::tempdir().unwrap();
    std::fs::create_dir(media.path().join("Heat (1995)")).unwrap();
    std::fs::write(media.path().join("Heat (1995)/Heat (1995).mkv"), b"heat").unwrap();
    std::fs::write(media.path().join("Heat (1995)/clearlogo.png"), see_through(400, 155)).unwrap();
    std::fs::write(media.path().join("Ronin (1998).mkv"), b"ronin").unwrap();
    std::fs::write(media.path().join("The Raid (2011).mkv"), b"raid").unwrap();
    std::fs::write(media.path().join("Sicario (2015).mkv"), b"sicario").unwrap();
    let movies = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: local, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scan::Scanner::with_follow_ups(
        context.clone(),
        catalog.clone(),
        connections.clone(),
        Vec::new(),
        Some(blobs.clone()),
    )
    .scan(movies.locations[0].id, || false)
    .await
    .unwrap();

    let shows = catalog
        .add_library(NewLibrary {
            name: "Séries".into(),
            kind: "shows".into(),
            language: "fr".into(),
            country: "FR".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/shows".into() }],
        })
        .await
        .unwrap();
    for (n, show) in ["Severance", "Bluey", "Dark"].into_iter().enumerate() {
        let part = NewPart {
            file: FileFacts {
                path: format!("{show}/Season 1/{show} S01E01.mkv"),
                size: i64::try_from(n).unwrap() + 1,
                modified: None,
                version: None,
                fingerprint: None,
            },
            position: 0,
        };
        let guess = Guess {
            kind: "episode",
            title: show.into(),
            year: None,
            ids: Vec::new(),
            edition: None,
            episode: Some(catalog::EpisodeGuess { season: Some(1), numbers: vec![1], ..Default::default() }),
        };
        catalog.add_copy(shows.locations[0].id, vec![part], &guess).await.unwrap();
    }

    let matcher = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone());
    for library in [movies.library.id, shows.library.id] {
        let matched = matcher.match_library(library, || false).await.unwrap();
        assert!(matched.matched > 0, "{matched:?}");
    }
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let api = Api::new(context, db.clone(), accounts, catalog.clone(), connections.clone(), jobs, Arc::new(Signed))
        .with_blobs(blobs.clone());
    Server { _dir: dir, _media: media, db, api, catalog, blobs, fake, connections }
}

impl Server {
    async fn work(&self, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE title = ?1 AND parent_id IS NULL")
            .bind(title)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// A work's logos: source, address and whether it's chosen, best first.
    async fn logos(&self, work: Uuid) -> Vec<(String, Option<String>, bool)> {
        sqlx::query_as(
            "SELECT source, url, chosen FROM artwork WHERE work_id = ?1 AND kind = 'logo'
             ORDER BY source = 'provider', rank",
        )
        .bind(work)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }

    /// Fetches `work`'s chosen logo as `bytes`, as the artwork job would.
    async fn fetch_logo(&self, work: Uuid, bytes: Vec<u8>) {
        let to_fetch = self.catalog.artwork_to_fetch(&[], 100).await.unwrap();
        let logo =
            to_fetch.into_iter().find(|p| p.owner == catalog::ArtworkOwner::Work(work) && p.kind == "logo").unwrap();
        let hash = self.blobs.put(bytes).await.unwrap();
        assert!(self.catalog.artwork_fetched(&logo, &hash, Some(1000), Some(387), None).await.unwrap());
    }

    /// Reads the tone of the logos kept without one, as the artwork job
    /// does.
    async fn read_tones(&self) {
        metadata::tone::read_kept(&self.catalog, &self.blobs, || false, &mut Default::default()).await.unwrap();
    }

    async fn json(&self, uri: &str) -> serde_json::Value {
        let answer = self.get(uri).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        serde_json::from_slice(&bytes(answer).await).unwrap()
    }

    async fn get(&self, uri: &str) -> Response {
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        self.api.router().oneshot(request).await.unwrap()
    }

    /// `uri`'s JSON, asked for by an administrator.
    async fn admin_json(&self, uri: &str) -> serde_json::Value {
        let request = Request::builder().uri(uri).header(AS_ADMIN, "1").body(Body::empty()).unwrap();
        let answer = self.api.router().oneshot(request).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        serde_json::from_slice(&bytes(answer).await).unwrap()
    }

    async fn patch(&self, uri: &str, body: serde_json::Value) -> StatusCode {
        let request = Request::builder()
            .method("PATCH")
            .uri(uri)
            .header("x-requested-with", "web")
            .header(AS_ADMIN, "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.api.router().oneshot(request).await.unwrap().status()
    }
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

/// The provider's logos' addresses, best first.
fn tmdb(names: &[&str]) -> Vec<(String, Option<String>, bool)> {
    names.iter().enumerate().map(|(n, name)| ("provider".to_owned(), Some(format!("{TMDB}{name}")), n == 0)).collect()
}

/// Serves `work`'s logo as it is and made smaller: a PNG each time, its
/// see-through half kept.
async fn served_with_its_see_through_parts(s: &Server, work: Uuid) {
    for uri in [format!("/api/v1/works/{work}/artwork/logo"), format!("/api/v1/works/{work}/artwork/logo?width=300")] {
        let served = s.get(&uri).await;
        assert_eq!(served.status(), StatusCode::OK, "{uri}");
        assert_eq!(served.headers()[header::CONTENT_TYPE], "image/png", "{uri}");
        let picture = image::load_from_memory(&bytes(served).await).unwrap().into_rgba8();
        assert_eq!(picture.get_pixel(0, 0).0[3], 0, "{uri}: see-through still");
        assert_eq!(picture.get_pixel(picture.width() - 1, 0).0[3], 255, "{uri}");
    }
}

#[tokio::test]
async fn a_movies_logo_comes_in_the_librarys_language_then_its_own_and_is_served() {
    let s = server().await;
    let ronin = s.work("Ronin").await;
    // No English one, so Japanese (asked for apart), then the one without
    // words; the French one is left out.
    assert_eq!(s.logos(ronin).await, tmdb(&["logo-ja.png", "logo-none.png"]));
    assert!(s.fake.paths().contains(&"/3/movie/8195/images".to_owned()), "its own language's logos asked for");
    let heat = s.work("Heat").await;
    assert!(!s.fake.paths().contains(&"/3/movie/949/images".to_owned()), "it has an English one");
    // The Raid's Japanese logos can't be read: it comes without them.
    let raid = s.work("The Raid").await;
    assert!(s.fake.paths().contains(&"/3/movie/94329/images".to_owned()));
    assert_eq!(s.logos(raid).await, tmdb(&["logo-none.png"]));

    let missing = s.get(&format!("/api/v1/works/{ronin}/artwork/logo")).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND, "not fetched yet");
    let work = s.json(&format!("/api/v1/works/{ronin}")).await;
    assert!(work.get("logo").is_none() && work.get("logo_tone").is_none(), "{work}");
    s.fetch_logo(ronin, see_through(1000, 387)).await;
    served_with_its_see_through_parts(&s, ronin).await;
    // Its tone is read from the copy kept, and given with the work.
    let work = s.json(&format!("/api/v1/works/{ronin}")).await;
    assert!(work["logo"]["address"].as_str().unwrap().starts_with(&format!("/api/v1/works/{ronin}/artwork/logo")));
    assert!(work.get("logo_tone").is_none(), "not read yet: {work}");
    s.read_tones().await;
    assert_eq!(s.json(&format!("/api/v1/works/{ronin}")).await["logo_tone"], "light");

    // Heat's own clearlogo.png is chosen over TMDB's, and served.
    let logos = s.logos(heat).await;
    assert_eq!((logos[0].0.as_str(), logos[0].2), ("local", true), "{logos:?}");
    assert!(logos[1..].iter().all(|(source, _, chosen)| source == "provider" && !chosen), "{logos:?}");
    served_with_its_see_through_parts(&s, heat).await;
}

#[tokio::test]
async fn an_svg_logo_is_asked_for_as_a_png_at_full_size_and_a_dark_one_is_told() {
    let s = server().await;
    let sicario = s.work("Sicario").await;
    // Its SVG, asked for as a PNG, is English: its own language's aren't
    // asked for.
    assert_eq!(s.logos(sicario).await, tmdb(&["logo-en.png", "logo-none.png"]));
    assert!(!s.fake.paths().contains(&"/3/movie/273481/images".to_owned()));
    // As large as TMDB makes it, and served smaller with its see-through
    // parts.
    s.fetch_logo(sicario, see_through_in(2000, 774, [20, 20, 24])).await;
    served_with_its_see_through_parts(&s, sicario).await;
    s.read_tones().await;
    let work = s.json(&format!("/api/v1/works/{sicario}")).await;
    assert_eq!(work["logo_tone"], "dark", "{work}");
    // Dark, so the next in its tier would be tried; it has none.
    assert_eq!(s.logos(sicario).await, tmdb(&["logo-en.png", "logo-none.png"]));
}

#[tokio::test]
async fn a_shows_logo_comes_in_the_librarys_language_then_its_own_then_any() {
    let s = server().await;
    let severance = s.work("Severance").await;
    // No French one, so Japanese, then the rest as TMDB ranks them.
    assert_eq!(s.logos(severance).await, tmdb(&["logo-ja.png", "logo-en.png", "logo-none.png"]));
    assert!(s.fake.paths().contains(&"/3/tv/95396/images".to_owned()));
    // Bluey has a French one, so its Japanese ones aren't asked for; its
    // English SVG is asked for as a PNG.
    let bluey = s.work("Bluey").await;
    assert!(!s.fake.paths().contains(&"/3/tv/82728/images".to_owned()));
    assert_eq!(s.logos(bluey).await, tmdb(&["logo-fr.png", "logo-none.png", "logo-en-vector.png", "logo-en.png"]));
    // Dark's Japanese ones can't be read: it comes without them.
    let dark = s.work("Dark").await;
    assert!(s.fake.paths().contains(&"/3/tv/70523/images".to_owned()));
    assert_eq!(s.logos(dark).await, tmdb(&["logo-en.png", "logo-none.png"]));
    s.fetch_logo(severance, see_through(1000, 387)).await;
    served_with_its_see_through_parts(&s, severance).await;
    s.read_tones().await;
    let show = s.json(&format!("/api/v1/shows/{severance}")).await;
    assert_eq!(show["logo_tone"], "light", "{show}");
}

#[tokio::test]
async fn homes_carousel_gives_each_work_its_logo_and_tone() {
    let s = server().await;
    let heat = s.work("Heat").await;
    s.read_tones().await;
    let home = s.json("/api/v1/home").await;
    let featured = home["featured"].as_array().unwrap();
    let card = featured.iter().find(|f| f["work"]["id"] == heat.to_string()).unwrap_or_else(|| panic!("{home}"));
    let logo = &card["work"]["logo"];
    assert!(logo["address"].as_str().unwrap().starts_with(&format!("/api/v1/works/{heat}/artwork/logo")), "{card}");
    assert_eq!((logo["width"].as_i64(), logo["height"].as_i64()), (Some(400), Some(155)), "laid out before it comes");
    assert_eq!(card["work"]["logo_tone"], "light");
    // A grid of posters has no title over art: no logo.
    let movies: Uuid =
        sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'Movies'").fetch_one(s.db.read()).await.unwrap();
    let grid = s.json(&format!("/api/v1/libraries/{movies}/works")).await;
    let heat_card = grid["items"].as_array().unwrap().iter().find(|w| w["id"] == heat.to_string()).unwrap();
    assert!(heat_card.get("logo").is_none() && heat_card.get("logo_tone").is_none(), "{heat_card}");
}

#[tokio::test]
async fn an_administrator_chooses_a_logo_or_none_and_the_title_shows_as_text() {
    let s = server().await;
    let ronin = s.work("Ronin").await;
    s.fetch_logo(ronin, see_through(1000, 387)).await;
    s.read_tones().await;
    let uri = format!("/api/v1/works/{ronin}/artwork");
    // A member may not see them.
    assert_eq!(s.get(&uri).await.status(), StatusCode::FORBIDDEN);
    let choices = s.admin_json(&uri).await;
    let logos = &choices["kinds"][2];
    assert_eq!(logos["kind"], "logo", "{choices}");
    assert!(logos.get("none").is_none(), "{logos}");
    let options = logos["options"].as_array().unwrap();
    assert_eq!(options.len(), 2, "{logos}");
    assert_eq!((options[0]["chosen"].as_bool(), options[0]["tone"].as_str()), (Some(true), Some("light")));
    assert!(options[1].get("tone").is_none(), "not fetched, so not read: {logos}");
    let second = options[1]["id"].as_str().unwrap().to_owned();

    // None: the title shows as text, and the artwork job fetches none.
    assert_eq!(s.patch(&uri, json!({ "choose": { "logo": "none" } })).await, StatusCode::NO_CONTENT);
    let work = s.json(&format!("/api/v1/works/{ronin}")).await;
    assert!(work.get("logo").is_none() && work.get("logo_tone").is_none(), "{work}");
    let logos = s.admin_json(&uri).await["kinds"][2].clone();
    assert_eq!((logos["none"].as_bool(), logos["by_owner"].as_bool()), (Some(true), Some(true)), "{logos}");
    assert!(logos["options"].as_array().unwrap().iter().all(|o| o["chosen"] == false), "{logos}");
    let to_fetch = s.catalog.artwork_to_fetch(&[], 100).await.unwrap();
    assert!(!to_fetch.iter().any(|p| p.owner == catalog::ArtworkOwner::Work(ronin) && p.kind == "logo"));

    // Only a logo may be none, and a choice is an id.
    assert_eq!(s.patch(&uri, json!({ "choose": { "poster": "none" } })).await, StatusCode::BAD_REQUEST);
    assert_eq!(s.patch(&uri, json!({ "choose": { "logo": "nonsense" } })).await, StatusCode::BAD_REQUEST);

    // Another of its logos, then the automatic choice again.
    assert_eq!(s.patch(&uri, json!({ "choose": { "logo": second } })).await, StatusCode::NO_CONTENT);
    let logos = s.admin_json(&uri).await["kinds"][2].clone();
    assert!(logos.get("none").is_none(), "{logos}");
    let chosen: Vec<_> = logos["options"].as_array().unwrap().iter().filter(|o| o["chosen"] == true).collect();
    assert_eq!(chosen.len(), 1, "{logos}");
    assert_eq!(s.patch(&uri, json!({ "choose": { "logo": null } })).await, StatusCode::NO_CONTENT);
    let work = s.json(&format!("/api/v1/works/{ronin}")).await;
    assert_eq!(work["logo_tone"], "light", "{work}");
}

#[tokio::test]
async fn a_refresh_whose_logos_dont_come_keeps_those_it_has() {
    let s = server().await;
    let ronin = s.work("Ronin").await;
    s.fetch_logo(ronin, see_through(1000, 387)).await;
    let before = s.logos(ronin).await;
    assert_eq!(before, tmdb(&["logo-ja.png", "logo-none.png"]));
    let library = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM library_works WHERE work_id = ?1")
        .bind(ronin)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    // Its logos in its own language fail, as a server in trouble does: the
    // refresh fails, to try again, rather than write Ronin without them.
    s.fake.fail_images("movie", "8195");
    let refresher = metadata::refresh::Refresher::new(s.catalog.clone(), s.connections.clone());
    let mut refreshed = metadata::refresh::Refreshed::default();
    let result = refresher.refresh_library(library, None, || false, &mut refreshed).await;
    assert!(matches!(result, Err(metadata::refresh::RefreshError::Provider(_))), "{result:?}");
    assert_eq!(s.logos(ronin).await, before, "its logos are kept");
    let work = s.json(&format!("/api/v1/works/{ronin}")).await;
    assert!(work["logo"]["address"].is_string(), "and still shown: {work}");
}
