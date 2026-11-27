//! Fetching works' chosen pictures into the blob store, with a local
//! server standing in for the provider's pictures and a real catalog.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use catalog::{
    Catalog, FETCH_AGAIN_FIRST, FETCH_AGAIN_FOR_GOOD, FileFacts, Guess, Metadata, NewArtwork, NewLibrary, NewLocation,
    NewPart,
};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Budget, Limits, OutsideClient, Reach, Redactor};
use metadata::{Blobs, Fetched, Fetcher};
use uuid::Uuid;

/// What each path answers.
type Answers = HashMap<String, (StatusCode, Vec<u8>)>;
/// A picture's row: kind, blob, width, tries and error.
type Row = (String, Option<String>, Option<i64>, i64, Option<String>);

/// The provider's pictures: what each path answers, and what was asked.
#[derive(Clone, Default)]
struct Pictures {
    answers: Arc<Mutex<Answers>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Pictures {
    fn set(&self, path: &str, status: StatusCode, body: Vec<u8>) {
        self.answers.lock().unwrap().insert(path.to_owned(), (status, body));
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    async fn serve(self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().fallback(answer).with_state(self);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    }
}

async fn answer(axum::extract::State(pictures): axum::extract::State<Pictures>, uri: Uri) -> Response {
    pictures.asked.lock().unwrap().push(uri.path().to_owned());
    match pictures.answers.lock().unwrap().get(uri.path()) {
        Some((status, body)) => (*status, body.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A PNG's start, `width` by `height`: all the fetcher reads.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png
}

struct Setup {
    dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    pictures: Pictures,
    fetcher: Arc<Fetcher>,
    location: Uuid,
    files: std::cell::Cell<i64>,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let catalog = Catalog::new(context, db.clone());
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
    let pictures = Pictures::default();
    let addr = pictures.clone().serve().await;
    // A public name standing for the local server; the client's budget
    // goes by the system's clock, as a manual one would never let a window
    // pass.
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, Limits::default()),
        Redactor::default(),
        &[("pictures.test", addr)],
    )
    .unwrap();
    let fetcher = Fetcher::new(catalog.clone(), Blobs::new(dir.path().join("blobs")), http);
    Setup {
        dir,
        db,
        clock,
        catalog,
        pictures,
        fetcher,
        location: added.locations[0].id,
        files: std::cell::Cell::new(0),
    }
}

impl Setup {
    /// A movie matched with `pictures`, each a kind and an address.
    async fn matched(&self, title: &str, pictures: &[(&str, &str)]) -> Uuid {
        let n = self.files.get() + 1;
        self.files.set(n);
        let part = NewPart {
            file: FileFacts {
                path: format!("{title}.mkv"),
                size: n,
                modified: None,
                version: None,
                fingerprint: Some(vec![u8::try_from(n).unwrap(); 8]),
            },
            position: 0,
        };
        let guess =
            Guess { kind: "movie", title: title.into(), year: None, ids: Vec::new(), edition: None, episode: None };
        let work = self.catalog.add_copy(self.location, vec![part], &guess).await.unwrap();
        let library = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM locations WHERE id = ?")
            .bind(self.location)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        let unmatched = self.catalog.unmatched_works(library, "movie", 0, None, 100).await.unwrap();
        let unmatched = unmatched.into_iter().find(|w| w.id == work).unwrap();
        let found = Metadata {
            ids: vec![("tmdb".into(), n.to_string())],
            title: title.into(),
            artwork: pictures
                .iter()
                .map(|(kind, url)| NewArtwork { kind: (*kind).into(), url: (*url).into(), language: None })
                .collect(),
            ..Metadata::default()
        };
        self.catalog.write_match(&unmatched, "tmdb", &found).await.unwrap();
        work
    }

    async fn run(&self) -> Fetched {
        self.fetcher.fetch_all(|| false).await.unwrap()
    }

    /// A work's pictures: kind, blob, width, tries and error, by kind and rank.
    async fn artwork(&self, work: Uuid) -> Vec<Row> {
        sqlx::query_as(
            "SELECT kind, blob, width, fetch_tries, fetch_error FROM artwork WHERE work_id = ? ORDER BY kind, rank",
        )
        .bind(work)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn the_chosen_pictures_are_fetched_once_into_the_blob_store() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::OK, png(780, 1170));
    s.pictures.set("/backdrop.png", StatusCode::OK, png(1280, 720));
    let work = s
        .matched(
            "Heat",
            &[
                ("poster", "http://pictures.test/poster.png"),
                ("poster", "http://pictures.test/other.png"),
                ("backdrop", "http://pictures.test/backdrop.png"),
            ],
        )
        .await;
    let mut changes = s.fetcher.changes();
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (2, 0), "{fetched:?}");
    assert_eq!(changes.try_recv().unwrap(), metadata::WorksChange::Pictures, "pages showing it refresh");
    let mut asked = s.pictures.asked();
    asked.sort();
    assert_eq!(asked, ["/backdrop.png", "/poster.png"], "only the chosen ones");

    let poster = s.catalog.chosen_picture(work, "poster").await.unwrap().unwrap();
    assert_eq!((poster.width, poster.height), (Some(780), Some(1170)));
    let blobs = Blobs::new(s.dir.path().join("blobs"));
    assert_eq!(blobs.read(&poster.hash).await.unwrap(), Some(png(780, 1170)));
    assert!(s.dir.path().join("blobs").join(&poster.hash[..2]).join(&poster.hash).is_file());
    let artwork = s.artwork(work).await;
    assert_eq!(artwork[1].1, Some(format!("blob:{}", poster.hash)), "kept as blob:<sha256>");
    assert_eq!(artwork[2].1, None, "the poster not chosen isn't fetched");

    assert_eq!(s.run().await, Fetched::default(), "nothing left to fetch");
    assert_eq!(s.pictures.asked().len(), 2, "and nothing asked");
    assert!(changes.try_recv().is_err(), "nor said");
}

#[tokio::test]
async fn the_same_picture_is_stored_once() {
    let s = setup().await;
    s.pictures.set("/a.png", StatusCode::OK, png(10, 10));
    s.pictures.set("/b.png", StatusCode::OK, png(10, 10));
    let one = s.matched("One", &[("poster", "http://pictures.test/a.png")]).await;
    let two = s.matched("Two", &[("poster", "http://pictures.test/b.png")]).await;
    assert_eq!(s.run().await.fetched, 2);
    let one = s.catalog.chosen_picture(one, "poster").await.unwrap().unwrap();
    let two = s.catalog.chosen_picture(two, "poster").await.unwrap().unwrap();
    assert_eq!(one.hash, two.hash);
    let shard = s.dir.path().join("blobs").join(&one.hash[..2]);
    assert_eq!(std::fs::read_dir(shard).unwrap().count(), 1);
}

#[tokio::test]
async fn what_isnt_a_picture_waits_a_week() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::OK, b"<html><script>alert(1)</script></html>".to_vec());
    let work = s.matched("Heat", &[("poster", "http://pictures.test/poster.png")]).await;
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (0, 1), "{fetched:?}");
    let artwork = s.artwork(work).await;
    assert_eq!(artwork[0].1, None);
    assert_eq!(artwork[0].3, 1);
    assert!(artwork[0].4.as_deref().unwrap().contains("isn't a JPEG"), "{artwork:?}");
    assert!(!s.dir.path().join("blobs").exists(), "nothing was stored");

    s.clock.advance(FETCH_AGAIN_FOR_GOOD - Duration::from_secs(1));
    assert_eq!(s.run().await, Fetched::default(), "not tried again yet");
    s.clock.advance(Duration::from_secs(1));
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    assert_eq!(s.run().await.fetched, 1, "tried again after a week");
    assert_eq!(s.artwork(work).await[0].3, 0, "its tries are cleared");
}

#[tokio::test]
async fn a_picture_the_server_cant_give_now_is_tried_again_later_and_later() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
    let work = s.matched("Heat", &[("poster", "http://pictures.test/poster.png")]).await;
    assert_eq!(s.run().await.failed, 1);
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.run().await.failed, 1, "tried again after the first wait");
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.run().await, Fetched::default(), "the second wait is twice as long");
    assert_eq!(s.artwork(work).await[0].3, 2);
    s.clock.advance(FETCH_AGAIN_FIRST);
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    assert_eq!(s.run().await.fetched, 1);
}

#[tokio::test]
async fn a_picture_gone_from_the_provider_waits_a_week() {
    let s = setup().await;
    let work = s.matched("Heat", &[("poster", "http://pictures.test/gone.png")]).await;
    assert_eq!(s.run().await.failed, 1);
    s.clock.advance(FETCH_AGAIN_FIRST * 100);
    assert_eq!(s.run().await, Fetched::default());
    assert!(s.artwork(work).await[0].4.as_deref().unwrap().contains("404"));
}

#[tokio::test]
async fn addresses_outside_the_public_internet_are_never_asked() {
    let s = setup().await;
    let addr = s.pictures.clone().serve().await;
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    let local = format!("http://{addr}/poster.png");
    let work = s.matched("Heat", &[("poster", &local), ("backdrop", "file:///etc/passwd")]).await;
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (0, 2), "{fetched:?}");
    s.clock.advance(FETCH_AGAIN_FIRST * 100);
    assert_eq!(s.run().await, Fetched::default(), "they wait a week");
    assert!(s.pictures.asked().is_empty(), "{:?}", s.pictures.asked());
    assert!(s.artwork(work).await.iter().all(|a| a.1.is_none()));
}

#[tokio::test]
async fn a_name_that_isnt_public_is_tried_again_soon() {
    let s = setup().await;
    // The client looks names up as the server would: this one is
    // loopback's.
    let work = s.matched("Heat", &[("poster", "http://localhost/poster.png")]).await;
    assert_eq!(s.run().await.failed, 1);
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.run().await.failed, 1, "tried again after the first wait");
    assert!(s.artwork(work).await[0].4.as_deref().unwrap().contains("may not reach"), "{:?}", s.artwork(work).await);
}

#[tokio::test]
async fn a_redirect_to_the_local_network_is_refused() {
    let s = setup().await;
    let addr = s.pictures.clone().serve().await;
    s.pictures.set("/secret.png", StatusCode::OK, png(10, 10));
    // A server of its own redirects to the local one.
    let redirect = axum::Router::new().fallback(move || async move {
        (StatusCode::FOUND, [("location", format!("http://{addr}/secret.png"))]).into_response()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirector = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, redirect).await.unwrap() });
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, Limits::default()),
        Redactor::default(),
        &[("redirects.test", redirector)],
    )
    .unwrap();
    let fetcher = Fetcher::new(s.catalog.clone(), Blobs::new(s.dir.path().join("blobs")), http);
    s.matched("Heat", &[("poster", "http://redirects.test/poster.png")]).await;
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!((fetched.fetched, fetched.failed), (0, 1), "{fetched:?}");
    assert!(!s.pictures.asked().contains(&"/secret.png".to_owned()));
    s.clock.advance(FETCH_AGAIN_FIRST * 100);
    assert_eq!(fetcher.fetch_all(|| false).await.unwrap(), Fetched::default(), "an address waits a week");
}

#[tokio::test]
async fn a_picture_replaced_while_it_was_fetched_keeps_nothing() {
    let s = setup().await;
    s.matched("Heat", &[("poster", "http://pictures.test/poster.png")]).await;
    let to_fetch = s.catalog.artwork_to_fetch(None, 10).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE artwork SET url = 'http://pictures.test/new.png'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(!s.catalog.artwork_fetched(&to_fetch[0], &"a".repeat(64), Some(1), Some(1)).await.unwrap());
    assert_eq!(s.catalog.fetch_later(&to_fetch[0], "why", false).await.unwrap(), 0);
}

#[tokio::test]
async fn a_blob_missing_from_the_data_folder_is_fetched_again() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    let work = s.matched("Heat", &[("poster", "http://pictures.test/poster.png")]).await;
    s.run().await;
    let poster = s.catalog.chosen_picture(work, "poster").await.unwrap().unwrap();
    std::fs::remove_dir_all(s.dir.path().join("blobs")).unwrap();
    let seq = || async {
        sqlx::query_scalar::<_, i64>("SELECT seq FROM works WHERE id = ?")
            .bind(work)
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    let before = seq().await;
    assert_eq!(s.catalog.blob_missing(&poster.hash).await.unwrap().works, 1);
    assert!(seq().await > before, "its listings change");
    assert_eq!(s.catalog.blob_missing(&poster.hash).await.unwrap().works, 0);
    assert_eq!(s.catalog.chosen_picture(work, "poster").await.unwrap(), None);
    assert_eq!(s.run().await.fetched, 1);
    let blobs = Blobs::new(s.dir.path().join("blobs"));
    assert_eq!(blobs.read(&poster.hash).await.unwrap(), Some(png(10, 10)));
}

#[tokio::test]
async fn a_wait_set_by_a_clock_since_put_back_is_over() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::OK, b"not a picture".to_vec());
    s.matched("Heat", &[("poster", "http://pictures.test/poster.png")]).await;
    assert_eq!(s.run().await.failed, 1);
    s.clock.set(std::time::UNIX_EPOCH + Duration::from_secs(1_795_000_000) - FETCH_AGAIN_FOR_GOOD * 2);
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    assert_eq!(s.run().await.fetched, 1);
}

#[tokio::test]
async fn a_blob_store_that_cant_take_a_picture_ends_the_run_after_its_page() {
    let s = setup().await;
    let elsewhere = tempfile::tempdir().unwrap();
    let hash = Blobs::new(elsewhere.path()).put(png(10, 10)).await.unwrap();
    let mut other = png(20, 20);
    let mut n = 20;
    while Blobs::new(elsewhere.path()).put(other.clone()).await.unwrap()[..2] == hash[..2] {
        n += 1;
        other = png(n, n);
    }
    // A file where the picture's folder should be.
    std::fs::create_dir_all(s.dir.path().join("blobs")).unwrap();
    std::fs::write(s.dir.path().join("blobs").join(&hash[..2]), b"in the way").unwrap();
    s.pictures.set("/a.png", StatusCode::OK, png(10, 10));
    s.pictures.set("/b.png", StatusCode::OK, other);
    let a = s.matched("One", &[("poster", "http://pictures.test/a.png")]).await;
    let b = s.matched("Two", &[("poster", "http://pictures.test/b.png")]).await;
    let ended = s.fetcher.fetch_all(|| false).await;
    assert!(matches!(ended, Err(metadata::FetchError::Blobs(_))), "{ended:?}");
    assert!(s.catalog.chosen_picture(b, "poster").await.unwrap().is_some(), "the page is written whole");
    assert!(s.artwork(a).await[0].4.as_deref().unwrap().contains("blob store"));
    assert_eq!(s.run().await, Fetched::default(), "it waits");
    std::fs::remove_file(s.dir.path().join("blobs").join(&hash[..2])).unwrap();
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.run().await.fetched, 1, "tried again after the first wait");
}

#[tokio::test]
async fn a_server_that_asks_to_slow_down_leaves_the_rest_for_later() {
    let s = setup().await;
    let slow = axum::Router::new()
        .fallback(|| async { (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "3600")]).into_response() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, slow).await.unwrap() });
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, Limits::default()),
        Redactor::default(),
        &[("slow.test", addr), ("pictures.test", s.pictures.clone().serve().await)],
    )
    .unwrap();
    let fetcher = Fetcher::new(s.catalog.clone(), Blobs::new(s.dir.path().join("blobs")), http);
    s.matched("Heat", &[("poster", "http://slow.test/poster.png")]).await;
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!(fetched.failed, 1, "{fetched:?}");
    s.pictures.set("/poster.png", StatusCode::OK, png(10, 10));
    let dune = s.matched("Dune", &[("poster", "http://pictures.test/poster.png")]).await;
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert!(fetched.slowed && fetched.failed == 0, "{fetched:?}");
    assert!(s.pictures.asked().is_empty(), "nothing is asked while the budget waits");
    assert_eq!(s.artwork(dune).await[0].3, 0, "and nothing counts as a try");
}

#[tokio::test]
async fn peoples_photos_are_fetched_after_the_works_pictures() {
    let s = setup().await;
    s.pictures.set("/pacino.png", StatusCode::OK, png(185, 278));
    let work = s.matched("Heat", &[]).await;
    let unmatched = catalog::Unmatched {
        id: work,
        kind: "movie".into(),
        title: "Heat".into(),
        year: None,
        ids: vec![("tmdb".into(), "1".into())],
        revision: s.catalog.work_revision(work).await.unwrap().unwrap(),
        added: 0,
    };
    let credit = |person: &str, name: &str, url: &str| catalog::NewCredit {
        person: person.into(),
        name: name.into(),
        role: "cast".into(),
        character: None,
        order: 0,
        photo_url: Some(url.into()),
    };
    let found = Metadata {
        ids: vec![("tmdb".into(), "1".into())],
        title: "Heat".into(),
        credits: vec![
            credit("1158", "Al Pacino", "http://pictures.test/pacino.png"),
            credit("380", "Robert De Niro", "http://pictures.test/missing.png"),
        ],
        ..Metadata::default()
    };
    s.catalog.write_metadata(unmatched.id, unmatched.revision, "tmdb", &found, false).await.unwrap();
    let mut changes = s.fetcher.changes();
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (1, 1), "{fetched:?}");
    assert!(changes.try_recv().is_err(), "people's photos aren't on the pages of works");
    let credits = s.catalog.credits(work).await.unwrap();
    let pacino = credits.iter().find(|c| c.name == "Al Pacino").unwrap();
    let photo = pacino.photo.as_ref().unwrap();
    assert!(Blobs::new(s.dir.path().join("blobs")).read(&photo.hash).await.unwrap().is_some());
    assert!(credits.iter().find(|c| c.name == "Robert De Niro").unwrap().photo.is_none());

    let asked = s.pictures.asked().len();
    assert_eq!(s.run().await, Fetched::default(), "one that failed waits before it's tried again");
    assert_eq!(s.pictures.asked().len(), asked);
}
