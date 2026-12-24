//! Works' pictures: their addresses in listings, and serving them from the
//! blob store with caching by hash.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::Response;
use catalog::{Catalog, FileFacts, Guess, Metadata, NewArtwork, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use metadata::Blobs;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    dir: tempfile::TempDir,
    accounts: accounts::Accounts,
    db: db::Db,
    limits: limits::ProfileLimits,
    api: Served,
    catalog: Catalog,
    blobs: Blobs,
    jobs: jobs::Jobs,
    library: Uuid,
    location: Uuid,
}

/// A PNG's start, `width` by `height`.
pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png
}

async fn server(viewer: Option<Viewer>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = Catalog::new(context.clone(), db.clone());
    // Nothing runs the queue: what's queued stays to be seen.
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let blobs = Blobs::new(dir.path().join("blobs"));
    blobs.on_missing(scan::artwork::BlobRepair::new(catalog.clone(), jobs.clone()), context.clone());
    let limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let api = Api::new(
        context,
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs.clone(),
        Arc::new(Signed(viewer)),
    )
    .with_blobs(blobs.clone());
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/movies".into() }],
        })
        .await
        .unwrap();
    Server {
        dir,
        accounts,
        db,
        limits,
        api: api.into(),
        catalog,
        blobs,
        jobs,
        library: added.library.id,
        location: added.locations[0].id,
    }
}

impl Server {
    /// A movie matched with a poster, fetched as `picture` when given.
    async fn movie(&self, title: &str, picture: Option<Vec<u8>>) -> Uuid {
        self.with_art(title, picture, "poster").await
    }

    async fn with_art(&self, title: &str, picture: Option<Vec<u8>>, kind: &str) -> Uuid {
        let part = NewPart {
            file: FileFacts { path: format!("{title}.mkv"), size: 1, modified: None, version: None, fingerprint: None },
            position: 0,
        };
        let guess =
            Guess { kind: "movie", title: title.into(), year: None, ids: Vec::new(), edition: None, episode: None };
        let work = self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
        let unmatched = self.catalog.unmatched_works(self.library, "movie", 0, None, 100).await.unwrap();
        let unmatched = unmatched.into_iter().find(|w| w.id == work).unwrap();
        let found = Metadata {
            ids: vec![("tmdb".into(), title.into())],
            title: title.into(),
            artwork: vec![NewArtwork {
                kind: kind.into(),
                url: format!("https://pictures.test/{title}.png"),
                language: None,
                tier: None,
            }],
            ..Metadata::default()
        };
        self.catalog.write_match(&unmatched, "tmdb", &found).await.unwrap();
        if let Some(picture) = picture {
            let to_fetch = self.catalog.artwork_to_fetch(&[], 100).await.unwrap();
            let to_fetch = to_fetch.into_iter().find(|p| p.owner == catalog::ArtworkOwner::Work(work)).unwrap();
            let hash = self.blobs.put(picture).await.unwrap();
            assert!(self.catalog.artwork_fetched(&to_fetch, &hash, Some(780), Some(1170), None).await.unwrap());
        }
        work
    }

    async fn get(&self, uri: &str, etag: Option<&str>) -> Response {
        let mut request = Request::builder().uri(uri);
        if let Some(etag) = etag {
            request = request.header(header::IF_NONE_MATCH, etag);
        }
        self.api.router().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
    }

    async fn works(&self) -> Value {
        let response = self.get(&format!("/api/v1/libraries/{}/works", self.library), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
    }
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[tokio::test]
async fn sign_in_art_requires_opt_in_and_access_for_every_profile() {
    let s = server(None).await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let owner =
        s.accounts.setup(&code, "Sam", "correct horse battery", None, &accounts::Device::default()).await.unwrap();
    s.with_art("Orbit", Some(png(10, 10)), "backdrop").await;
    let path = "/api/v1/server/sign-in-art";
    assert_eq!(s.get(path, None).await.status(), StatusCode::NO_CONTENT);
    let mut tx = s.db.write().await.unwrap();
    accounts::Accounts::set_sign_in_art_in(&mut tx, true).await.unwrap();
    tx.commit().await.unwrap();
    let response = s.get(path, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let id = Uuid::from_u128(777);
    s.accounts.add_moved_profile(id, owner.me.account, "Alex").await.unwrap();
    s.limits.set(id, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    assert_eq!(s.get(path, None).await.status(), StatusCode::NO_CONTENT);
    s.limits.set(id, limits::Limits::default()).await.unwrap();
    assert_eq!(s.get(path, None).await.status(), StatusCode::OK);
    std::fs::remove_dir_all(s.dir.path().join("blobs")).unwrap();
    assert_eq!(s.get(path, None).await.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn sign_in_art_never_gives_a_picture_that_cant_be_made_small() {
    let s = server(None).await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    s.accounts.setup(&code, "Sam", "correct horse battery", None, &accounts::Device::default()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    accounts::Accounts::set_sign_in_art_in(&mut tx, true).await.unwrap();
    tx.commit().await.unwrap();
    let path = "/api/v1/server/sign-in-art";
    // Another title's is given in place of the newer ones: past what's resized, and cut short.
    s.with_art("Heat", Some(jpeg(1000, 500)), "backdrop").await;
    let mut cut = jpeg(1200, 600);
    cut.truncate(700);
    s.with_art("Dune", Some(cut), "backdrop").await;
    s.with_art("Orbit", Some(png(7680, 4320)), "backdrop").await;
    // Cut short too, and narrow only as it's stored: its EXIF turns it.
    let mut turned = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut turned);
    let exif = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    image::ImageEncoder::set_exif_metadata(&mut encoder, exif.to_vec()).unwrap();
    let pixels = vec![128; 300 * 1000 * 3];
    image::ImageEncoder::write_image(encoder, &pixels, 300, 1000, image::ExtendedColorType::Rgb8).unwrap();
    turned.truncate(turned.len() - 60);
    assert_eq!(metadata::resize::seen(&turned).map(|(_, width, height)| (width, height)), Some((1000, 300)));
    s.with_art("Alien", Some(turned), "backdrop").await;
    let response = s.get(path, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_, width, _) = metadata::resize::seen(&bytes(response).await).unwrap();
    assert_eq!(width, 320);
}

#[tokio::test]
async fn a_listing_gives_the_poster_and_it_is_served_with_its_hash() {
    let s = server(Some(MEMBER)).await;
    let work = s.movie("Heat", Some(png(780, 1170))).await;
    s.movie("Dune", None).await;
    let works = s.works().await;
    let items = works["items"].as_array().unwrap();
    assert!(items[0].get("poster").is_none(), "Dune's isn't fetched yet: {items:?}");
    let poster = &items[1]["poster"];
    let hash = poster["hash"].as_str().unwrap();
    assert_eq!(hash.len(), 64);
    assert_eq!((poster["width"].as_i64(), poster["height"].as_i64()), (Some(780), Some(1170)));
    let address = poster["address"].as_str().unwrap();
    assert_eq!(address, format!("/api/v1/works/{work}/artwork/poster?v={hash}"));

    let served = s.get(address, None).await;
    assert_eq!(served.status(), StatusCode::OK);
    let headers = served.headers().clone();
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=31536000, immutable");
    assert_eq!(headers[header::ETAG], format!("\"{hash}\"").as_str());
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("sandbox"));
    assert_eq!(bytes(served).await, png(780, 1170));

    // Without its hash, or an old one, it's checked each time.
    for uri in [format!("/api/v1/works/{work}/artwork/poster"), format!("/api/v1/works/{work}/artwork/poster?v=old")] {
        let served = s.get(&uri, None).await;
        assert_eq!(served.status(), StatusCode::OK);
        assert_eq!(served.headers()[header::CACHE_CONTROL], "private, no-cache");
    }
    let unchanged = s.get(address, Some(&format!("W/\"x\", \"{hash}\""))).await;
    assert_eq!(unchanged.status(), StatusCode::NOT_MODIFIED);
    assert!(bytes(unchanged).await.is_empty());
    let weak = s.get(address, Some(&format!("W/\"{hash}\""))).await;
    assert_eq!(weak.status(), StatusCode::NOT_MODIFIED, "compared weakly");
    let changed = s.get(address, Some("\"other\"")).await;
    assert_eq!(changed.status(), StatusCode::OK);
}

/// A real JPEG of `width` by `height`.
fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 60]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&picture).unwrap();
    out
}

#[tokio::test]
async fn a_picture_is_served_as_wide_as_asked_from_a_few_widths() {
    let s = server(Some(MEMBER)).await;
    let poster = jpeg(1000, 1500);
    let work = s.movie("Heat", Some(poster.clone())).await;
    let hash = s.works().await["items"][0]["poster"]["hash"].as_str().unwrap().to_owned();
    let address = format!("/api/v1/works/{work}/artwork/poster?v={hash}&width=300");
    let served = s.get(&address, None).await;
    assert_eq!(served.status(), StatusCode::OK);
    let headers = served.headers().clone();
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=31536000, immutable");
    let etag = headers[header::ETAG].to_str().unwrap().to_owned();
    assert_ne!(etag, format!("\"{hash}\""), "it names the width too");
    let made = bytes(served).await;
    // Rounded up to 320, its shape kept.
    let made = image::load_from_memory(&made).unwrap();
    assert_eq!((made.width(), made.height()), (320, 480));
    assert_eq!(s.get(&address, Some(&etag)).await.status(), StatusCode::NOT_MODIFIED);
    // Each card width the web client asks for is cached for a year at its
    // own address, with a tag of its own.
    let mut tags = vec![etag];
    for width in metadata::CARD_WIDTHS {
        let card = s.get(&format!("/api/v1/works/{work}/artwork/poster?v={hash}&width={width}"), None).await;
        assert_eq!(card.headers()[header::CACHE_CONTROL], "private, max-age=31536000, immutable");
        let tag = card.headers()[header::ETAG].to_str().unwrap().to_owned();
        assert!(!tags.contains(&tag), "{tag}");
        tags.push(tag);
        let made = image::load_from_memory(&bytes(card).await).unwrap();
        assert_eq!(made.width(), *width);
    }
    // Never wider than it is.
    let whole = s.get(&format!("/api/v1/works/{work}/artwork/poster?width=4000"), None).await;
    assert_eq!(bytes(whole).await, poster);
}

#[tokio::test]
async fn what_isnt_there_is_not_found() {
    let s = server(Some(MEMBER)).await;
    let heat = s.movie("Heat", Some(png(10, 10))).await;
    let dune = s.movie("Dune", None).await;
    for uri in [
        format!("/api/v1/works/{dune}/artwork/poster"),
        format!("/api/v1/works/{heat}/artwork/backdrop"),
        format!("/api/v1/works/{heat}/artwork/nonsense"),
        format!("/api/v1/works/{}/artwork/poster", Uuid::from_u128(99)),
        "/api/v1/works/not-an-id/artwork/poster".to_owned(),
    ] {
        let response = s.get(&uri, None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store", "{uri}");
    }
}

#[tokio::test]
async fn pictures_need_a_sign_in() {
    let s = server(None).await;
    let work = s.movie("Heat", Some(png(10, 10))).await;
    let response = s.get(&format!("/api/v1/works/{work}/artwork/poster"), None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_blob_gone_from_the_data_folder_is_fetched_again() {
    let s = server(Some(MEMBER)).await;
    let work = s.movie("Heat", Some(png(10, 10))).await;
    std::fs::remove_dir_all(s.dir.path().join("blobs")).unwrap();
    let response = s.get(&format!("/api/v1/works/{work}/artwork/poster"), None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.catalog.chosen_picture(work, "poster").await.unwrap(), None, "it's to be fetched");
    assert_eq!(s.catalog.artwork_to_fetch(&[], 10).await.unwrap().len(), 1);
    let jobs = s.jobs.list(10).await.unwrap();
    assert!(jobs.iter().any(|j| j.kind == metadata::FETCH), "{jobs:?}");
}

#[tokio::test]
async fn a_blob_cut_short_is_never_served_and_is_fetched_again() {
    let s = server(Some(MEMBER)).await;
    let work = s.movie("Heat", Some(png(780, 1170))).await;
    let hash = s.catalog.chosen_picture(work, "poster").await.unwrap().unwrap().hash;
    let path = s.dir.path().join("blobs").join(&hash[..2]).join(&hash);
    std::fs::write(&path, &png(780, 1170)[..20]).unwrap();
    let response = s.get(&format!("/api/v1/works/{work}/artwork/poster?v={hash}"), None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.catalog.chosen_picture(work, "poster").await.unwrap(), None, "it's fetched again");
}

#[tokio::test]
async fn a_blob_that_isnt_a_picture_is_never_served() {
    let s = server(Some(MEMBER)).await;
    let work = s.movie("Heat", Some(b"<svg onload=alert(1)>".to_vec())).await;
    let response = s.get(&format!("/api/v1/works/{work}/artwork/poster"), None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.catalog.chosen_picture(work, "poster").await.unwrap(), None, "it's fetched again");
}
