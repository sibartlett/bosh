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
    /// Paths answered only once let go.
    held: Arc<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>>,
}

impl Pictures {
    fn set(&self, path: &str, status: StatusCode, body: Vec<u8>) {
        self.answers.lock().unwrap().insert(path.to_owned(), (status, body));
    }

    /// Holds the answer for `path` until what's returned is told to go.
    fn hold(&self, path: &str) -> Arc<tokio::sync::Notify> {
        let go = Arc::new(tokio::sync::Notify::new());
        self.held.lock().unwrap().insert(path.to_owned(), go.clone());
        go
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
    let held = pictures.held.lock().unwrap().get(uri.path()).cloned();
    if let Some(go) = held {
        go.notified().await;
    }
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

/// A budget these tests don't wait on: the default 10 a second made a run
/// of 100 pictures take 10 s. A server asking to slow down still slows it.
fn roomy() -> Limits {
    Limits { per_window: 10_000, ..Limits::default() }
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
        Budget::new(system, roomy()),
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
        let pictures: Vec<NewArtwork> = pictures
            .iter()
            .map(|(kind, url)| NewArtwork { kind: (*kind).into(), url: (*url).into(), language: None, tier: None })
            .collect();
        self.matched_with(title, pictures, async |_| {}).await
    }

    /// A movie matched with `pictures`, `before` done to it first.
    async fn matched_with(&self, title: &str, pictures: Vec<NewArtwork>, before: impl AsyncFnOnce(Uuid)) -> Uuid {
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
        before(work).await;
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
            artwork: pictures,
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
    let library = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM locations WHERE id = ?")
        .bind(s.location)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    // Told of its library alone: only those who see it refresh.
    let told = metadata::WorksChange::Pictures { libraries: vec![library], elsewhere: false };
    assert_eq!(changes.try_recv().unwrap(), told, "pages showing it refresh");
    while let Ok(change) = changes.try_recv() {
        assert_eq!(change, told);
    }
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
        Budget::new(system, roomy()),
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
    let to_fetch = s.catalog.artwork_to_fetch(&[], 10).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE artwork SET url = 'http://pictures.test/new.png'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(!s.catalog.artwork_fetched(&to_fetch[0], &"a".repeat(64), Some(1), Some(1), None).await.unwrap());
    assert_eq!(s.catalog.fetch_later(&to_fetch[0], "why", false).await.unwrap().tries, 0);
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
    let heat = s.matched("Heat", &[("poster", "http://slow.test/poster.png")]).await;
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!(fetched.failed, 1, "{fetched:?}");
    assert_eq!(s.artwork(heat).await[0].3, 1, "tried once, and put off");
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

/// The order pictures are recorded in: ids that grow, as a scan's do.
struct Recorded {
    next: std::cell::Cell<u128>,
}

impl Recorded {
    fn new() -> Self {
        Self { next: std::cell::Cell::new(1_000) }
    }

    fn id(&self) -> Uuid {
        let n = self.next.get() + 1;
        self.next.set(n);
        Uuid::from_u128(n)
    }
}

impl Setup {
    /// A work of `kind` under `parent`, written straight to the catalog.
    async fn work(&self, ids: &Recorded, kind: &str, parent: Option<Uuid>, root: Option<Uuid>) -> Uuid {
        let id = ids.id();
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', 'provider', 0)",
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(root.unwrap_or(id))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// `work`'s chosen picture of `kind` from the provider, at `path`.
    async fn picture(&self, ids: &Recorded, work: Uuid, kind: &str, path: &str) {
        let id = ids.id();
        let url = format!("http://pictures.test{path}");
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, url, chosen) VALUES (?1, ?2, ?3, 'provider', ?4, 1)",
        )
        .bind(id)
        .bind(work)
        .bind(kind)
        .bind(url)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        self.pictures.set(path, StatusCode::OK, png(10, 10));
    }

    /// A show recorded as a scan does: its poster, backdrop, two seasons'
    /// posters and `episodes` episodes' stills, in that order. Its paths
    /// start with `/{name}`.
    async fn show(&self, ids: &Recorded, name: &str, episodes: usize) -> Uuid {
        let show = self.work(ids, "show", None, None).await;
        self.picture(ids, show, "poster", &format!("/{name}/poster.png")).await;
        self.picture(ids, show, "backdrop", &format!("/{name}/backdrop.png")).await;
        let mut seasons = Vec::new();
        for n in 1..=2 {
            let season = self.work(ids, "season", Some(show), Some(show)).await;
            self.picture(ids, season, "poster", &format!("/{name}/season{n}.png")).await;
            seasons.push(season);
        }
        for n in 0..episodes {
            let season = seasons[n % 2];
            let episode = self.work(ids, "episode", Some(season), Some(show)).await;
            self.picture(ids, episode, "thumb", &format!("/{name}/still{n:03}.png")).await;
        }
        show
    }

    /// The paths of the next `limit` pictures to fetch.
    async fn next_paths(&self, except: &[Uuid], limit: u32) -> Vec<String> {
        let to_fetch = self.catalog.artwork_to_fetch(except, limit).await.unwrap();
        to_fetch.into_iter().map(|p| p.url.trim_start_matches("http://pictures.test").to_owned()).collect()
    }
}

#[tokio::test]
async fn posters_come_before_episodes_stills() {
    let s = setup().await;
    let ids = Recorded::new();
    // More stills than a page, and a second show's poster recorded after
    // all of them.
    s.show(&ids, "a", 150).await;
    let b = s.work(&ids, "show", None, None).await;
    s.picture(&ids, b, "poster", "/b/poster.png").await;

    let order = s.next_paths(&[], 200).await;
    let mut expected: Vec<String> =
        ["/a/poster.png", "/b/poster.png", "/a/backdrop.png", "/a/season1.png", "/a/season2.png"]
            .map(str::to_owned)
            .to_vec();
    expected.extend((0..150).map(|n| format!("/a/still{n:03}.png")));
    assert_eq!(order, expected, "posters, then the rest of the shows', then seasons', then stills");

    // Stopped after two are started: both posters, none of the stills.
    let started = std::sync::atomic::AtomicUsize::new(0);
    let fetched =
        s.fetcher.fetch_all(|| started.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2).await.unwrap();
    assert!(fetched.stopped, "{fetched:?}");
    assert!(s.catalog.chosen_picture(b, "poster").await.unwrap().is_some(), "the second show's poster is fetched");
    let mut asked = s.pictures.asked();
    asked.sort();
    assert_eq!(asked, ["/a/poster.png", "/b/poster.png"], "the stills wait");
}

#[tokio::test]
async fn each_picture_is_fetched_once_across_pages() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 70).await;
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed, fetched.stale), (74, 0, 0), "{fetched:?}");
    let mut asked = s.pictures.asked();
    asked.sort();
    let mut expected: Vec<String> =
        ["/a/poster.png", "/a/backdrop.png", "/a/season1.png", "/a/season2.png"].map(str::to_owned).to_vec();
    expected.extend((0..70).map(|n| format!("/a/still{n:03}.png")));
    expected.sort();
    assert_eq!(asked, expected, "none skipped, none asked twice");
    assert!(s.next_paths(&[], 10).await.is_empty());
}

#[tokio::test]
async fn a_poster_recorded_during_a_run_comes_before_the_stills_left() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 10).await;
    // A page fetched, down into the stills.
    for picture in s.catalog.artwork_to_fetch(&[], 6).await.unwrap() {
        assert!(s.catalog.artwork_fetched(&picture, &"a".repeat(64), Some(1), Some(1), None).await.unwrap());
    }
    let b = s.work(&ids, "show", None, None).await;
    s.picture(&ids, b, "poster", "/b/poster.png").await;
    assert_eq!(s.next_paths(&[], 2).await, ["/b/poster.png", "/a/still002.png"], "the next page starts with it");
}

#[tokio::test]
async fn pictures_waiting_to_be_tried_again_wait() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 40).await;
    s.pictures.set("/a/poster.png", StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (43, 1), "{fetched:?}");
    let asked = s.pictures.asked();
    assert_eq!(asked.iter().filter(|p| *p == "/a/poster.png").count(), 1, "asked once in the run, though first");

    assert_eq!(s.run().await, Fetched::default(), "it waits");
    assert_eq!(s.pictures.asked().len(), asked.len());
    s.pictures.set("/a/poster.png", StatusCode::OK, png(10, 10));
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.run().await.fetched, 1, "tried again after its wait");
}

#[tokio::test]
async fn a_picture_left_as_it_was_isnt_read_again() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 1).await;
    let first = s.catalog.artwork_to_fetch(&[], 1).await.unwrap().remove(0);
    assert_eq!(first.url, "http://pictures.test/a/poster.png");
    assert_eq!(s.next_paths(&[first.id], 1).await, ["/a/backdrop.png"]);
}

#[tokio::test]
async fn a_wait_that_ends_during_a_run_keeps_its_place() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 1).await;
    let poster = s.catalog.artwork_to_fetch(&[], 1).await.unwrap().remove(0);
    assert_eq!(s.catalog.fetch_later(&poster, "why", false).await.unwrap().tries, 1);
    assert_eq!(s.next_paths(&[], 1).await, ["/a/backdrop.png"], "it waits");
    s.clock.advance(FETCH_AGAIN_FIRST);
    assert_eq!(s.next_paths(&[], 1).await, ["/a/poster.png"], "then comes first again");
}

#[tokio::test]
async fn a_picture_that_changed_while_it_was_fetched_isnt_fetched_again_in_the_run() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 40).await;
    // Asked for the poster, the provider's address for it changes.
    let db = s.db.clone();
    let asked = Arc::new(Mutex::new(0));
    let counted = asked.clone();
    let changing = axum::Router::new().fallback(move || {
        let (db, counted) = (db.clone(), counted.clone());
        async move {
            *counted.lock().unwrap() += 1;
            let mut tx = db.write().await.unwrap();
            sqlx::query(
                "UPDATE artwork SET url = 'http://changing.test/new.png' WHERE url = 'http://changing.test/poster.png'",
            )
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            (StatusCode::OK, png(10, 10)).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, changing).await.unwrap() });
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE artwork SET url = 'http://changing.test/poster.png' WHERE url = 'http://pictures.test/a/poster.png'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, roomy()),
        Redactor::default(),
        &[("changing.test", addr), ("pictures.test", s.pictures.clone().serve().await)],
    )
    .unwrap();
    let fetcher = Fetcher::new(s.catalog.clone(), Blobs::new(s.dir.path().join("blobs")), http);
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!((fetched.fetched, fetched.stale), (43, 1), "{fetched:?}");
    assert_eq!(*asked.lock().unwrap(), 1, "asked once in the run, across pages");
    assert_eq!(s.next_paths(&[], 1).await, ["http://changing.test/new.png"], "its new address is left for the next");
}

#[tokio::test]
async fn what_fails_in_a_run_isnt_asked_again_in_it() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 100).await;
    // The poster fails for now; each still asked takes longer than its wait.
    let clock = s.clock.clone();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let server = axum::Router::new().fallback(move |uri: Uri| {
        let (clock, seen) = (clock.clone(), seen.clone());
        async move {
            seen.lock().unwrap().push(uri.path().to_owned());
            if uri.path() == "/a/poster.png" {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            clock.advance(FETCH_AGAIN_FIRST);
            (StatusCode::OK, png(10, 10)).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, roomy()),
        Redactor::default(),
        &[("pictures.test", addr)],
    )
    .unwrap();
    let fetcher = Fetcher::new(s.catalog.clone(), Blobs::new(s.dir.path().join("blobs")), http);
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!((fetched.fetched, fetched.failed), (103, 1), "{fetched:?}");
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.iter().filter(|p| *p == "/a/poster.png").count(), 1, "once, though its wait ended: {asked:?}");
    assert_eq!(s.next_paths(&[], 1).await, ["/a/poster.png"], "the next run tries it first");
}

#[tokio::test]
async fn a_server_down_for_long_is_passed_over_and_the_others_fetched() {
    let s = setup().await;
    let ids = Recorded::new();
    s.show(&ids, "a", 100).await;
    // Another server's still, last in the order.
    let work = s.work(&ids, "movie", None, None).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO artwork (id, work_id, kind, source, url, chosen)
         VALUES (?1, ?2, 'thumb', 'provider', 'http://up.test/still.png', 1)",
    )
    .bind(ids.id())
    .bind(work)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // pictures.test fails every picture, for now; up.test answers.
    let asked = Arc::new(Mutex::new(0_usize));
    let seen = asked.clone();
    let down = axum::Router::new().fallback(move || {
        let seen = seen.clone();
        async move {
            *seen.lock().unwrap() += 1;
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let down_at = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, down).await.unwrap() });
    s.pictures.set("/still.png", StatusCode::OK, png(10, 10));
    let up_at = s.pictures.clone().serve().await;
    let system = Context::system();
    let http = OutsideClient::pinned(
        system.clone(),
        Reach::Public,
        Budget::new(system, roomy()),
        Redactor::default(),
        &[("pictures.test", down_at), ("up.test", up_at)],
    )
    .unwrap();
    let fetcher = Fetcher::new(s.catalog.clone(), Blobs::new(s.dir.path().join("blobs")), http);
    let fetched = fetcher.fetch_all(|| false).await.unwrap();
    let tried = *asked.lock().unwrap();
    assert!(
        (metadata::OUTAGE_IN_A_ROW..=metadata::OUTAGE_IN_A_ROW + 32).contains(&tried),
        "the down server is asked until it's taken as down, a page at most past it: {tried}"
    );
    assert_eq!(fetched.failed, tried, "{fetched:?}");
    assert_eq!(fetched.down, 104 - tried, "the rest wait for it, passed over: {fetched:?}");
    assert_eq!(fetched.fetched, 1, "the other server's picture is fetched");
    // Not put off one by one: the rest still wait to be fetched.
    assert_eq!(s.catalog.artwork_to_fetch(&[], 200).await.unwrap().len(), 104 - tried);

    // The next run, within the half hour, doesn't ask the down server: one
    // queued again while a run is under way (as matching does) and started
    // at once cuts no outage's wait short.
    let again = fetcher.fetch_all(|| false).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), tried, "{again:?}");
    assert_eq!((again.fetched, again.failed, again.down), (0, 0, 104 - tried), "they still wait for it: {again:?}");
    // And it waits only what's left of the outage's wait, not a new one.
    let held = fetcher.held_for();
    assert!(held <= metadata::OUTAGE_WAIT && held > metadata::OUTAGE_WAIT - Duration::from_secs(60), "{held:?}");
    // With no server down (none, or every wait over), a held run is
    // started again in a minute.
    let fresh = Fetcher::new(
        s.catalog.clone(),
        Blobs::new(s.dir.path().join("blobs")),
        OutsideClient::new(
            Context::system(),
            Reach::Public,
            Budget::new(Context::system(), roomy()),
            Redactor::default(),
        )
        .unwrap(),
    );
    assert_eq!(fresh.held_for(), Duration::from_secs(60));
}

#[tokio::test]
async fn the_posters_home_and_library_grids_show_first_come_first() {
    let s = setup().await;
    // More movies than Home's row and a grid's first screen show: each
    // arrives a second after the one before, its title in order.
    let n = 2 * catalog::SHOWN_FIRST + 24;
    for i in 0..n {
        s.clock.advance(Duration::from_secs(1));
        let path = format!("/p{i:03}.png");
        s.pictures.set(&path, StatusCode::OK, png(780, 1170));
        s.matched(&format!("Film {i:03}"), &[("poster", &format!("http://pictures.test{path}"))]).await;
    }
    let shown = catalog::SHOWN_FIRST;
    // The first by title, and the latest to arrive.
    let mut expected: Vec<String> = (0..shown).chain(n - shown..n).map(|i| format!("/p{i:03}.png")).collect();
    expected.sort();
    let first = s.catalog.artwork_shown_first_past(&[], &[], 500).await.unwrap();
    let mut paths: Vec<String> =
        first.iter().map(|p| p.url.trim_start_matches("http://pictures.test").to_owned()).collect();
    paths.sort();
    assert_eq!(paths, expected);

    // A run starts them before the rest of the posters.
    let started = std::sync::atomic::AtomicUsize::new(0);
    let limit = expected.len();
    let fetched =
        s.fetcher.fetch_all(|| started.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= limit).await.unwrap();
    assert!(fetched.stopped, "{fetched:?}");
    let mut asked = s.pictures.asked();
    asked.sort();
    assert_eq!(asked, expected, "the others wait");
    assert!(s.catalog.artwork_shown_first_past(&[], &[], 500).await.unwrap().is_empty());
    // The rest come next.
    assert_eq!(s.run().await.fetched, usize::try_from(n).unwrap() - limit);
}

#[tokio::test]
async fn pictures_are_told_of_as_they_come_not_when_the_run_ends() {
    let s = setup().await;
    s.pictures.set("/poster.png", StatusCode::OK, png(780, 1170));
    s.pictures.set("/backdrop.png", StatusCode::OK, png(1280, 720));
    let go = s.pictures.hold("/backdrop.png");
    s.matched(
        "Heat",
        &[("poster", "http://pictures.test/poster.png"), ("backdrop", "http://pictures.test/backdrop.png")],
    )
    .await;
    let library = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM locations WHERE id = ?")
        .bind(s.location)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let mut changes = s.fetcher.changes();
    let run = tokio::spawn({
        let fetcher = s.fetcher.clone();
        async move { fetcher.fetch_all(|| false).await.unwrap() }
    });
    // The poster is told of while the backdrop is still on its way.
    let change = tokio::time::timeout(Duration::from_secs(60), changes.recv()).await.unwrap().unwrap();
    assert_eq!(change, metadata::WorksChange::Pictures { libraries: vec![library], elsewhere: false });
    assert!(!run.is_finished(), "the backdrop is held");
    go.notify_one();
    let fetched = run.await.unwrap();
    assert_eq!((fetched.fetched, fetched.failed), (2, 0), "{fetched:?}");
}

#[tokio::test]
async fn pictures_in_several_libraries_and_in_none_are_told_of_once() {
    let s = setup().await;
    for path in ["/lead.png", "/heat.png", "/ronin.png", "/alien.png"] {
        s.pictures.set(path, StatusCode::OK, png(780, 1170));
    }
    // The first picture is told of as it comes; those that come in the
    // next moments, together.
    let held: Vec<_> = ["/heat.png", "/ronin.png", "/alien.png"].iter().map(|p| s.pictures.hold(p)).collect();
    let lead = s.matched("Lead", &[("poster", "http://pictures.test/lead.png")]).await;
    s.matched("Heat", &[("poster", "http://pictures.test/heat.png")]).await;
    let ronin = s.matched("Ronin", &[("poster", "http://pictures.test/ronin.png")]).await;
    let alien = s.matched("Alien", &[("poster", "http://pictures.test/alien.png")]).await;
    let first = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM library_works WHERE work_id = ?")
        .bind(lead)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let other = s
        .catalog
        .add_library(NewLibrary {
            name: "More movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection: Uuid::from_u128(1), root: "/more".into() }],
        })
        .await
        .unwrap()
        .library
        .id;
    // Ronin in the other library, Alien in none (a film credited to
    // someone, say).
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE library_works SET library_id = ? WHERE work_id = ?")
        .bind(other)
        .bind(ronin)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?").bind(alien).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let mut changes = s.fetcher.changes();
    let run = tokio::spawn({
        let fetcher = s.fetcher.clone();
        async move { fetcher.fetch_all(|| false).await.unwrap() }
    });
    let change = tokio::time::timeout(Duration::from_secs(60), changes.recv()).await.unwrap().unwrap();
    assert_eq!(change, metadata::WorksChange::Pictures { libraries: vec![first], elsewhere: false });
    for go in &held {
        go.notify_one();
    }
    let fetched = run.await.unwrap();
    assert_eq!(fetched.fetched, 4, "{fetched:?}");
    let mut libraries = vec![first, other];
    libraries.sort();
    assert_eq!(
        changes.try_recv().unwrap(),
        metadata::WorksChange::Pictures { libraries, elsewhere: true },
        "one change, naming both libraries, and pages showing works in none refresh too"
    );
    assert!(changes.try_recv().is_err(), "told once");
}

/// A real PNG logo in `color`, see-through around it.
fn logo(color: [u8; 3]) -> Vec<u8> {
    let picture = image::RgbaImage::from_fn(40, 16, |x, y| {
        let inside = (4..36).contains(&x) && (4..12).contains(&y);
        image::Rgba([color[0], color[1], color[2], if inside { 255 } else { 0 }])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

const WHITE: [u8; 3] = [250, 250, 250];
const BLACK: [u8; 3] = [10, 10, 12];

/// Logos on the picture server, by name, each `(name, tier, color)`; the
/// provider's in that order.
fn logos(s: &Setup, logos: &[(&str, u8, [u8; 3])]) -> Vec<NewArtwork> {
    logos
        .iter()
        .map(|(name, tier, color)| {
            s.pictures.set(&format!("/{name}.png"), StatusCode::OK, logo(*color));
            NewArtwork {
                kind: "logo".into(),
                url: format!("http://pictures.test/{name}.png"),
                language: Some(if *tier == 0 { "en" } else { "ja" }.into()),
                tier: Some(*tier),
            }
        })
        .collect()
}

impl Setup {
    /// The work's chosen logo's address and tone.
    async fn chosen_logo(&self, work: Uuid) -> (Option<String>, Option<String>) {
        sqlx::query_as("SELECT url, tone FROM artwork WHERE work_id = ? AND kind = 'logo' AND chosen = 1")
            .bind(work)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// Runs until there's nothing left to fetch.
    async fn run_out(&self) {
        for _ in 0..8 {
            let fetched = self.run().await;
            if fetched.fetched + fetched.failed + fetched.toned == 0 {
                return;
            }
        }
        panic!("still fetching");
    }
}

#[tokio::test]
async fn a_light_logo_takes_over_from_a_dark_one_ranked_above_it_in_its_tier() {
    let s = setup().await;
    let pictures = logos(&s, &[("dark", 0, BLACK), ("light", 0, WHITE), ("other", 1, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/light.png".into()), Some("light".into())));
    let mut asked = s.pictures.asked();
    asked.sort();
    assert_eq!(asked, ["/dark.png", "/light.png"], "the other tier's isn't tried");
}

#[tokio::test]
async fn a_dark_logo_in_the_librarys_language_beats_a_light_one_in_another() {
    let s = setup().await;
    let pictures = logos(&s, &[("dark", 0, BLACK), ("light", 1, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/dark.png".into()), Some("dark".into())));
    assert_eq!(s.pictures.asked(), ["/dark.png"]);
}

#[tokio::test]
async fn when_the_first_three_of_a_tier_are_dark_the_first_stays() {
    let s = setup().await;
    let pictures = logos(&s, &[("a", 0, BLACK), ("b", 0, BLACK), ("c", 0, BLACK), ("d", 0, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/a.png".into()), Some("dark".into())));
    let mut asked = s.pictures.asked();
    asked.sort();
    assert_eq!(asked, ["/a.png", "/b.png", "/c.png"], "no more than three tried");
}

#[tokio::test]
async fn a_local_logo_wins_whatever_its_tone() {
    let s = setup().await;
    let blobs = Blobs::new(s.dir.path().join("blobs"));
    let hash = blobs.put(logo(BLACK)).await.unwrap();
    let pictures = logos(&s, &[("light", 0, WHITE)]);
    let db = s.db.clone();
    let work = s
        .matched_with("Heat", pictures, async |work| {
            let mut tx = db.write().await.unwrap();
            sqlx::query(
                "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
                 VALUES (?1, ?2, 'logo', 'local', ?3, 40, 16, 1)",
            )
            .bind(Uuid::from_u128(77))
            .bind(work)
            .bind(format!("blob:{hash}"))
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        })
        .await;
    s.run_out().await;
    // Its tone is read from its copy; the provider's isn't fetched.
    assert_eq!(s.chosen_logo(work).await, (None, Some("dark".into())));
    assert!(s.pictures.asked().is_empty(), "{:?}", s.pictures.asked());
}

#[tokio::test]
async fn a_logo_that_doesnt_come_makes_way_for_the_next_of_its_tier() {
    let s = setup().await;
    let pictures = logos(&s, &[("gone", 0, WHITE), ("light", 0, WHITE)]);
    s.pictures.set("/gone.png", StatusCode::NOT_FOUND, Vec::new());
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/light.png".into()), Some("light".into())));
}

#[tokio::test]
async fn a_logo_past_the_third_fetched_for_the_owner_to_see_isnt_chosen() {
    let s = setup().await;
    let pictures = logos(&s, &[("a", 0, BLACK), ("b", 0, BLACK), ("c", 0, BLACK), ("d", 0, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    // Fetched as the owner looks at the logos to choose from, then read.
    let hash = Blobs::new(s.dir.path().join("blobs")).put(logo(WHITE)).await.unwrap();
    assert!(s.catalog.option_fetched(work, "http://pictures.test/d.png", &hash, 40, 16).await.unwrap());
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/a.png".into()), Some("dark".into())));
}

#[tokio::test]
async fn a_light_logo_that_stops_coming_makes_way_too() {
    let s = setup().await;
    let pictures = logos(&s, &[("a", 0, WHITE), ("b", 0, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/a.png".into()), Some("light".into())));
    // Its copy gone (a restore without it), and no longer to be had.
    let hash = s.catalog.chosen_picture(work, "logo").await.unwrap().unwrap().hash;
    s.catalog.blob_missing(&hash).await.unwrap();
    s.pictures.set("/a.png", StatusCode::NOT_FOUND, Vec::new());
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/b.png".into()), Some("light".into())));
}

#[tokio::test]
async fn a_logo_that_fails_for_now_stays_the_best() {
    let s = setup().await;
    let pictures = logos(&s, &[("a", 0, WHITE), ("b", 0, WHITE)]);
    s.pictures.set("/a.png", StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run().await;
    assert_eq!(s.pictures.asked(), ["/a.png"], "the next isn't tried for a passing failure");
    s.pictures.set("/a.png", StatusCode::OK, logo(WHITE));
    s.clock.advance(FETCH_AGAIN_FIRST);
    s.run_out().await;
    assert_eq!(s.chosen_logo(work).await, (Some("http://pictures.test/a.png".into()), Some("light".into())));
}

#[tokio::test]
async fn pages_are_told_when_a_logo_that_stops_coming_makes_way_for_one_here() {
    let s = setup().await;
    let pictures = logos(&s, &[("a", 0, WHITE), ("b", 0, WHITE)]);
    let work = s.matched_with("Heat", pictures, async |_| {}).await;
    s.run_out().await;
    // The next is here already, fetched as the owner looked at the logos.
    let hash = Blobs::new(s.dir.path().join("blobs")).put(logo([240, 240, 240])).await.unwrap();
    assert!(s.catalog.option_fetched(work, "http://pictures.test/b.png", &hash, 40, 16).await.unwrap());
    s.run_out().await;
    let library = sqlx::query_scalar::<_, Uuid>("SELECT library_id FROM library_works WHERE work_id = ?")
        .bind(work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    // The one shown goes, and won't come again.
    let shown = s.catalog.chosen_picture(work, "logo").await.unwrap().unwrap().hash;
    s.catalog.blob_missing(&shown).await.unwrap();
    s.pictures.set("/a.png", StatusCode::NOT_FOUND, Vec::new());
    let mut changes = s.fetcher.changes();
    let fetched = s.run().await;
    assert_eq!((fetched.fetched, fetched.failed), (0, 1), "nothing is fetched: {fetched:?}");
    assert_eq!(s.chosen_logo(work).await.0.as_deref(), Some("http://pictures.test/b.png"));
    assert_eq!(
        changes.try_recv().unwrap(),
        metadata::WorksChange::Pictures { libraries: vec![library], elsewhere: false },
        "pages showing it are told"
    );
}

#[tokio::test]
async fn a_picture_of_any_kind_that_wont_come_makes_way_for_the_next() {
    let s = setup().await;
    s.pictures.set("/gone.jpg", StatusCode::NOT_FOUND, Vec::new());
    s.pictures.set("/next.jpg", StatusCode::OK, png(100, 50));
    s.pictures.set("/gone-poster.jpg", StatusCode::OK, png(10, 15));
    let work = s
        .matched(
            "Heat",
            &[
                ("backdrop", "http://pictures.test/gone.jpg"),
                ("backdrop", "http://pictures.test/next.jpg"),
                ("poster", "http://pictures.test/gone-poster.jpg"),
            ],
        )
        .await;
    s.run_out().await;
    let backdrop = s.catalog.chosen_picture(work, "backdrop").await.unwrap().expect("the next backdrop shows");
    assert_eq!(backdrop.width, Some(100));
    // A passing failure doesn't: the first stays the best.
    s.pictures.set("/poster.jpg", StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
    s.pictures.set("/poster-next.jpg", StatusCode::OK, png(10, 15));
    let other = s
        .matched(
            "Ronin",
            &[("poster", "http://pictures.test/poster.jpg"), ("poster", "http://pictures.test/poster-next.jpg")],
        )
        .await;
    s.run().await;
    assert_eq!(s.catalog.chosen_picture(other, "poster").await.unwrap(), None, "it waits for the first");
    let asked: Vec<String> = s.pictures.asked().into_iter().filter(|p| p.starts_with("/poster")).collect();
    assert_eq!(asked, ["/poster.jpg"]);
}

#[tokio::test]
async fn a_picture_shown_no_longer_listed_goes_once_one_here_takes_over() {
    let s = setup().await;
    let backdrop = |name: &str| NewArtwork {
        kind: "backdrop".into(),
        url: format!("http://pictures.test/{name}.jpg"),
        language: None,
        tier: None,
    };
    s.pictures.set("/old.jpg", StatusCode::OK, png(100, 50));
    let work = s.matched_with("Heat", vec![backdrop("old")], async |_| {}).await;
    s.run_out().await;
    // A refresh lists others: the one shown stays until the best is here.
    s.pictures.set("/gone.jpg", StatusCode::NOT_FOUND, Vec::new());
    let revision = s.catalog.work_revision(work).await.unwrap().unwrap();
    let found = Metadata {
        ids: vec![("tmdb".into(), "1".into())],
        title: "Heat".into(),
        artwork: vec![backdrop("gone"), backdrop("next")],
        ..Metadata::default()
    };
    s.catalog.write_metadata(work, revision, "tmdb", &found, false).await.unwrap();
    // The next is here already, fetched as the owner looked at them.
    let hash = Blobs::new(s.dir.path().join("blobs")).put(png(120, 60)).await.unwrap();
    assert!(s.catalog.option_fetched(work, "http://pictures.test/next.jpg", &hash, 120, 60).await.unwrap());
    // The best won't come: the next takes over, and the old one goes.
    s.run().await;
    let backdrops: Vec<(String, bool)> =
        sqlx::query_as("SELECT url, chosen FROM artwork WHERE work_id = ? AND kind = 'backdrop' ORDER BY rank")
            .bind(work)
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(
        backdrops,
        [("http://pictures.test/next.jpg".to_owned(), true), ("http://pictures.test/gone.jpg".to_owned(), false)]
    );
}
