//! Searching works by their names, through the API.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::Response;
use catalog::{Catalog, FileFacts, Guess, Metadata, NewArtwork, NewLibrary, NewLocation, NewPart};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use metadata::Blobs;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    api: Api,
    catalog: Catalog,
    blobs: Blobs,
    library: Uuid,
    location: Uuid,
}

async fn server(viewer: Option<Viewer>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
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
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let blobs = Blobs::new(dir.path().join("blobs"));
    let api = Api::new(context, db, accounts, catalog.clone(), connections, jobs, Arc::new(Signed(viewer)))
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
    Server { _dir: dir, api, catalog, blobs, library: added.library.id, location: added.locations[0].id }
}

impl Server {
    /// A movie as a scan finds it, matched as `title` with its poster when
    /// `matched`.
    async fn movie(&self, file: &str, year: i32, matched: Option<(&str, &str)>) -> Uuid {
        let part = NewPart {
            file: FileFacts { path: format!("{file}.mkv"), size: 1, modified: None, version: None, fingerprint: None },
            position: 0,
        };
        let guess = Guess {
            kind: "movie",
            title: file.into(),
            year: Some(year),
            ids: Vec::new(),
            edition: None,
            episode: None,
        };
        let work = self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
        if let Some((title, original)) = matched {
            let unmatched = self.catalog.unmatched_works(self.library, "movie", 0, None, 100).await.unwrap();
            let unmatched = unmatched.into_iter().find(|w| w.id == work).unwrap();
            let found = Metadata {
                ids: vec![("tmdb".into(), title.into())],
                title: title.into(),
                original_title: Some(original.into()),
                year: Some(year.into()),
                artwork: vec![NewArtwork {
                    kind: "poster".into(),
                    url: format!("https://pictures.test/{title}.png"),
                    language: None,
                    tier: None,
                }],
                ..Metadata::default()
            };
            self.catalog.write_match(&unmatched, "tmdb", &found).await.unwrap();
            let to_fetch = self.catalog.artwork_to_fetch(&[], 100).await.unwrap();
            let to_fetch = to_fetch.into_iter().find(|p| p.owner == catalog::ArtworkOwner::Work(work)).unwrap();
            let hash = self.blobs.put(b"\x89PNG\r\n\x1a\n".to_vec()).await.unwrap();
            assert!(self.catalog.artwork_fetched(&to_fetch, &hash, Some(780), Some(1170), None).await.unwrap());
        }
        work
    }

    async fn get(&self, uri: &str) -> Response {
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        self.api.router().oneshot(request).await.unwrap()
    }

    async fn search(&self, query: &str) -> Value {
        let query: String = query.bytes().map(|b| format!("%{b:02X}")).collect();
        let response = self.get(&format!("/api/v1/search?q={query}")).await;
        assert_eq!(response.status(), StatusCode::OK);
        json(response).await
    }
}

async fn json(response: Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

fn titles(found: &Value) -> Vec<&str> {
    found["titles"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn works_are_found_by_their_titles_once_matched_and_before() {
    let s = server(Some(MEMBER)).await;
    let heat = s.movie("Heat", 1995, Some(("Heat", "Heat"))).await;
    s.movie("Amelie", 2001, Some(("Amélie", "Le Fabuleux Destin d'Amélie Poulain"))).await;
    s.movie("Some Home Movie", 2020, None).await;

    let found = s.search("heat").await;
    assert_eq!(titles(&found), ["Heat"]);
    let first = &found["titles"][0];
    assert_eq!(first["id"], heat.to_string());
    assert_eq!(first["kind"], "movie");
    assert_eq!(first["year"], 1995);
    assert_eq!(first["available"], true);
    assert_eq!(first["watched"], false);
    assert!(first["poster"]["address"].as_str().unwrap().starts_with(&format!("/api/v1/works/{heat}/artwork/poster")));

    assert_eq!(titles(&s.search("poulain").await), ["Amélie"], "by its original title");
    assert_eq!(titles(&s.search("home movie").await), ["Some Home Movie"], "titled as its file's name says");
    assert_eq!(titles(&s.search("amelie 2002").await), ["Amélie"], "a year one either side");
    assert!(titles(&s.search("nothing like it").await).is_empty());
}

#[tokio::test]
async fn slips_are_found_once_the_index_is_built() {
    let s = server(Some(MEMBER)).await;
    s.movie("The Matrix", 1999, Some(("The Matrix", "The Matrix"))).await;
    // The first search starts building the index; until then, words as
    // typed.
    let mut found = Vec::new();
    for _ in 0..200 {
        found = titles(&s.search("matirx").await).into_iter().map(str::to_owned).collect();
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(found, ["The Matrix"]);
}

#[tokio::test]
async fn a_search_needs_someone_signed_in_and_a_query_it_can_use() {
    let s = server(None).await;
    assert_eq!(s.get("/api/v1/search?q=heat").await.status(), StatusCode::UNAUTHORIZED);

    let s = server(Some(MEMBER)).await;
    for uri in [
        "/api/v1/search".to_owned(),
        "/api/v1/search?q=heat&limit=0".to_owned(),
        "/api/v1/search?q=heat&limit=201".to_owned(),
        format!("/api/v1/search?q={}", "a".repeat(201)),
    ] {
        let response = s.get(&uri).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(json(response).await["code"], "bad_request");
    }
    assert!(titles(&s.search("").await).is_empty());
    for n in 0..3 {
        s.movie(&format!("Saw {n}"), 2004 + n, None).await;
    }
    let response = s.get("/api/v1/search?q=saw&limit=2").await;
    assert_eq!(titles(&json(response).await).len(), 2);
}
