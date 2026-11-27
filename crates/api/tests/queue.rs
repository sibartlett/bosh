//! The playback queue through the API (playback.md#the-queue): each
//! change, who may make it, the limits, the queue kept with a device, a
//! collection as the source, and autoplay with Still watching?.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

/// Whoever the test says is signed in, whether administration is
/// confirmed, and how many times its use extended it.
struct Signed(Arc<Mutex<Viewer>>, Arc<AtomicBool>, Arc<AtomicUsize>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(Some(*self.0.lock().unwrap())))
    }

    fn confirmed<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        let confirmed = self.1.load(Ordering::SeqCst);
        if confirmed {
            self.2.fetch_add(1, Ordering::SeqCst);
        }
        Box::pin(std::future::ready(confirmed))
    }

    fn confirmation_held<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(std::future::ready(self.1.load(Ordering::SeqCst)))
    }
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
/// Another profile of Sam's account.
const KIM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(3), admin: false };
/// Another account's.
const LEE: Viewer = Viewer { account: Uuid::from_u128(7), profile: Uuid::from_u128(8), admin: false };
const OWNER: Viewer = Viewer { account: Uuid::from_u128(5), profile: Uuid::from_u128(6), admin: true };
/// An administrator who isn't the owner.
const ADA: Viewer = Viewer { account: Uuid::from_u128(9), profile: Uuid::from_u128(10), admin: true };
/// A member of Ada's account.
const MAY: Viewer = Viewer { account: Uuid::from_u128(9), profile: Uuid::from_u128(11), admin: false };
const DEVICE: &str = "00000000-0000-0000-0000-00000000000a";

const FILMS: [&str; 5] = ["Alien (1979)", "Brazil (1985)", "Fargo (1996)", "Heat (1995)", "Ronin (1998)"];

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    api: Api,
    db: db::Db,
    signed: Arc<Mutex<Viewer>>,
    confirmed: Arc<AtomicBool>,
    /// How many times administration's use extended it.
    extended: Arc<AtomicUsize>,
    clock: Arc<ManualClock>,
    /// The films, as [`FILMS`] orders them.
    films: Vec<Uuid>,
    library: Uuid,
}

/// A server with five films, scanned and probed, and the accounts and
/// profiles of [`SAM`], [`KIM`], [`LEE`], [`OWNER`], [`ADA`] and [`MAY`].
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    for name in FILMS {
        // Each in its own folder: files side by side are one film's copies.
        std::fs::create_dir(media.path().join(name)).unwrap();
        let film = media.path().join(name).join(format!("{name}.mp4"));
        std::fs::write(&film, format!("{name}{}", "-".repeat(1000))).unwrap();
        let file = std::fs::File::options().write(true).open(&film).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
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
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(location, || false).await.unwrap();
    let info = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(600_000),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    };
    for file in catalog.files_to_probe(location, 10, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    // In the order of their titles, which is FILMS'.
    let films: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM works WHERE kind = 'movie' ORDER BY title")
        .fetch_all(db.read())
        .await
        .unwrap();
    assert_eq!(films.len(), FILMS.len());
    for (account, name) in [(SAM.account, "sam"), (LEE.account, "lee"), (OWNER.account, "owner"), (ADA.account, "ada")]
    {
        run(&db, sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)").bind(account).bind(name))
            .await;
    }
    for (viewer, role, main) in [(SAM, 3, 1), (KIM, 3, 0), (LEE, 3, 1), (OWNER, 1, 1), (ADA, 2, 1), (MAY, 3, 0)] {
        run(
            &db,
            sqlx::query(
                "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'p', ?3, ?4, 0)",
            )
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(role)
            .bind(main),
        )
        .await;
    }
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let signed = Arc::new(Mutex::new(SAM));
    let confirmed = Arc::new(AtomicBool::new(true));
    let extended = Arc::new(AtomicUsize::new(0));
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(Signed(signed.clone(), confirmed.clone(), extended.clone())),
    )
    .with_playback(playback::Playback::new(
        context,
        db.clone(),
        catalog,
        connections,
        playback::Transcoders::new(),
    ));
    Server { _dir: dir, _media: media, api, db, signed, confirmed, extended, clock, films, library: library.library.id }
}

fn browser() -> Value {
    json!({
        "containers": ["mp4"],
        "video": [{ "codec": "h264" }],
        "audio_decode": ["aac"],
        "hls": { "segments": ["ts", "fmp4"], "variants": true },
        "seamless_switch": false,
    })
}

impl Server {
    fn as_viewer(&self, viewer: Viewer) {
        *self.signed.lock().unwrap() = viewer;
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        };
        self.api.router().oneshot(body.unwrap()).await.unwrap()
    }

    /// Plays `work` on [`DEVICE`] with `more` in the body: its session.
    async fn play(&self, work: Uuid, more: Value) -> Value {
        let mut body = json!({ "work": work, "device": DEVICE, "profile": browser() });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let played = self.send(Method::POST, "/api/v1/play", Some(body)).await;
        assert_eq!(played.status(), StatusCode::OK);
        json(played).await
    }

    async fn queue(&self, session: &str) -> Value {
        let got = self.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None).await;
        assert_eq!(got.status(), StatusCode::OK);
        json(got).await
    }

    /// `session`'s queue, as `viewer` reads it (who stays signed in).
    async fn queue_as(&self, session: &str, viewer: Viewer) -> Value {
        self.as_viewer(viewer);
        self.queue(session).await
    }

    async fn add(&self, session: &str, works: &[Uuid], at: &str) -> Response {
        let body = json!({ "works": works, "at": at });
        self.send(Method::POST, &format!("/api/v1/playback/{session}/queue"), Some(body)).await
    }

    /// A report, 10 seconds after the last: one sooner changes nothing.
    async fn report(&self, session: &str, position_ms: i64, more: Value) -> Value {
        self.clock.advance(Duration::from_secs(10));
        let mut body = json!({ "position_ms": position_ms, "state": "playing" });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let reported = self.send(Method::POST, &format!("/api/v1/playback/{session}/report"), Some(body)).await;
        assert_eq!(reported.status(), StatusCode::OK);
        json(reported).await
    }
}

/// Runs `query` and commits it.
async fn run(db: &db::Db, query: sqlx::query::Query<'_, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>) {
    let mut tx = db.write().await.unwrap();
    query.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

/// Up next's works, in order.
fn next(queue: &Value) -> Vec<Uuid> {
    queue["next"].as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap().parse().unwrap()).collect()
}

fn entry(queue: &Value, at: usize) -> String {
    queue["next"][at]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn each_change_to_the_queue_answers_it_as_it_is_now() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let played = s.play(alien, json!({})).await;
    let session = played["session"].as_str().unwrap();
    let queue = s.queue(session).await;
    assert_eq!(queue["now"]["work"], alien.to_string(), "{queue}");
    assert_eq!(queue["kind"], "video");
    assert_eq!(queue["held_by"], "server");
    assert_eq!(queue["autoplay"], true);
    assert!(next(&queue).is_empty());
    let version = queue["version"].as_u64().unwrap();

    // Add to queue goes last, Play next first.
    let added = s.add(session, &[brazil, fargo], "last").await;
    assert_eq!(added.status(), StatusCode::OK);
    let queue = json(added).await;
    assert_eq!(next(&queue), [brazil, fargo]);
    assert!(queue["version"].as_u64().unwrap() > version);
    assert_eq!(queue["next"][0]["title"], "Brazil");
    assert_eq!(queue["next"][0]["kind"], "film");
    assert_eq!(queue["next"][0]["added_by"]["profile"], SAM.profile.to_string());
    let queue = json(s.add(session, &[heat], "next").await).await;
    assert_eq!(next(&queue), [heat, brazil, fargo]);

    // A move after an entry, or to the top.
    let (heat_entry, fargo_entry) = (entry(&queue, 0), entry(&queue, 2));
    let uri = format!("/api/v1/playback/{session}/queue/{heat_entry}/move");
    let moved = s.send(Method::POST, &uri, Some(json!({ "after": fargo_entry }))).await;
    assert_eq!(moved.status(), StatusCode::OK);
    assert_eq!(next(&json(moved).await), [brazil, fargo, heat]);
    let uri = format!("/api/v1/playback/{session}/queue/{fargo_entry}/move");
    let queue = json(s.send(Method::POST, &uri, Some(json!({ "after": null }))).await).await;
    assert_eq!(next(&queue), [fargo, brazil, heat]);

    // A removal, twice: the second finds it gone and answers the queue.
    let uri = format!("/api/v1/playback/{session}/queue/{heat_entry}");
    for _ in 0..2 {
        let removed = s.send(Method::DELETE, &uri, None).await;
        assert_eq!(removed.status(), StatusCode::OK);
        assert_eq!(next(&json(removed).await), [fargo, brazil]);
    }

    // A move after an entry that's gone: the queue as it is now.
    let uri = format!("/api/v1/playback/{session}/queue/{fargo_entry}/move");
    let conflict = s.send(Method::POST, &uri, Some(json!({ "after": heat_entry }))).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let body = json(conflict).await;
    assert_eq!(body["code"], "conflict", "{body}");
    assert_eq!(body["details"]["queue"]["next"].as_array().unwrap().len(), 2, "{body}");

    // Shuffled, the same entries in some order.
    let queue = json(s.add(session, &[ronin, heat], "last").await).await;
    let shuffled = s.send(Method::POST, &format!("/api/v1/playback/{session}/queue/shuffle"), None).await;
    assert_eq!(shuffled.status(), StatusCode::OK);
    let mut works = next(&json(shuffled).await);
    works.sort();
    let mut was = next(&queue);
    was.sort();
    assert_eq!(works, was);

    // Cleared.
    let cleared = s.send(Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(cleared.status(), StatusCode::OK);
    assert!(next(&json(cleared).await).is_empty());
}

#[tokio::test]
async fn only_the_sessions_profile_changes_its_queue_and_administrators_only_take_out() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let queue = json(s.add(&session, &[brazil, fargo], "last").await).await;
    let first = entry(&queue, 0);

    // Another profile of the account is told it's another's.
    s.as_viewer(KIM);
    let refused = s.add(&session, &[brazil], "last").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["code"], "other_profile");
    let read = s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(read.status(), StatusCode::FORBIDDEN);

    // Another account's profile finds no such queue.
    s.as_viewer(LEE);
    let hidden = s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let hidden = s.send(Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);

    // An administrator reads it, takes out and clears, and adds nothing.
    s.as_viewer(OWNER);
    assert_eq!(next(&s.queue(&session).await), [brazil, fargo]);
    let refused = s.add(&session, &[alien], "next").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let shuffled = s.send(Method::POST, &format!("/api/v1/playback/{session}/queue/shuffle"), None).await;
    assert_eq!(shuffled.status(), StatusCode::FORBIDDEN);
    let removed = s.send(Method::DELETE, &format!("/api/v1/playback/{session}/queue/{first}"), None).await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(next(&json(removed).await), [fargo]);
    let cleared = s.send(Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(cleared.status(), StatusCode::OK);

    // A session there isn't.
    s.as_viewer(SAM);
    let none = s.send(Method::GET, &format!("/api/v1/playback/{}/queue", Uuid::from_u128(99)), None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_administrator_reaches_another_queue_as_activitys_stop_does() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ..] = s.films[..] else { unreachable!() };
    let member = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&member, &[brazil, fargo], "last").await;
    s.as_viewer(OWNER);
    let owners = s.play(heat, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&owners, &[brazil], "last").await;

    // Without administration confirmed, an administrator neither reads nor
    // clears a member's queue.
    s.as_viewer(ADA);
    s.confirmed.store(false, Ordering::SeqCst);
    let first = entry(&s.queue_as(&member, SAM).await, 0);
    s.as_viewer(ADA);
    let missing = Uuid::from_u128(99);
    for (method, path) in [
        (Method::GET, format!("{member}/queue")),
        (Method::DELETE, format!("{member}/queue")),
        (Method::DELETE, format!("{member}/queue/{first}")),
        // The owner's, and one there isn't, answer alike until confirmed.
        (Method::GET, format!("{owners}/queue")),
        (Method::GET, format!("{missing}/queue")),
    ] {
        let refused = s.send(method, &format!("/api/v1/playback/{path}"), None).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(json(refused).await["code"], "confirmation_required");
    }
    assert_eq!(next(&s.queue_as(&member, SAM).await), [brazil, fargo]);

    // Confirmed, they read it, which doesn't extend administration, and
    // clear it, which does.
    s.as_viewer(ADA);
    s.confirmed.store(true, Ordering::SeqCst);
    assert_eq!(next(&s.queue(&member).await), [brazil, fargo]);
    assert_eq!(s.extended.load(Ordering::SeqCst), 0);
    let cleared = s.send(Method::DELETE, &format!("/api/v1/playback/{member}/queue"), None).await;
    assert_eq!(cleared.status(), StatusCode::OK);
    assert_eq!(s.extended.load(Ordering::SeqCst), 1);

    // The owner's queue isn't there for them, read, cleared or thinned.
    let hidden = s.send(Method::GET, &format!("/api/v1/playback/{owners}/queue"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let hidden = s.send(Method::DELETE, &format!("/api/v1/playback/{owners}/queue"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let first = entry(&s.queue_as(&owners, OWNER).await, 0);
    s.as_viewer(ADA);
    let hidden = s.send(Method::DELETE, &format!("/api/v1/playback/{owners}/queue/{first}"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    // A change refused as not there isn't administration's use.
    assert_eq!(s.extended.load(Ordering::SeqCst), 1);

    // A member finds another account's queue isn't there.
    s.as_viewer(LEE);
    let hidden = s.send(Method::GET, &format!("/api/v1/playback/{owners}/queue"), None).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);

    // The owner's own queue is theirs, confirmed or not, as is a member's.
    s.as_viewer(OWNER);
    s.confirmed.store(false, Ordering::SeqCst);
    assert_eq!(next(&s.queue(&owners).await), [brazil]);
    let cleared = s.send(Method::DELETE, &format!("/api/v1/playback/{owners}/queue"), None).await;
    assert_eq!(cleared.status(), StatusCode::OK);
    s.as_viewer(SAM);
    assert_eq!(s.add(&member, &[heat], "last").await.status(), StatusCode::OK);

    // An account holding an administrator is reached by its own account's
    // administrators and the owner.
    s.as_viewer(MAY);
    let mays = s.play(fargo, json!({})).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.add(&mays, &[alien], "last").await.status(), StatusCode::OK);
    s.confirmed.store(true, Ordering::SeqCst);
    for viewer in [ADA, OWNER] {
        assert_eq!(next(&s.queue_as(&mays, viewer).await), [alien]);
    }
}

#[tokio::test]
async fn titles_not_seen_or_never_queued_are_refused_and_never_named() {
    let s = server().await;
    let [alien, brazil, fargo, heat, _] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();

    // A title there isn't, or one not seen, is no such title.
    let missing = s.add(&session, &[Uuid::from_u128(77)], "last").await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // An extra plays on its own.
    run(&s.db, sqlx::query("UPDATE works SET kind = 'extra', extra_type = 'trailer' WHERE id = ?1").bind(heat)).await;
    let extra = s.add(&session, &[heat], "last").await;
    assert_eq!(extra.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // More than one add takes is refused whole.
    let many: Vec<Uuid> = (0..101).map(|n| Uuid::from_u128(1000 + n)).collect();
    let refused = s.add(&session, &many, "last").await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);

    // A title queued, then hidden from the profile by a label its limits
    // hide, is left out of the queue, and can't be added again.
    let queue = json(s.add(&session, &[brazil, fargo], "last").await).await;
    assert_eq!(next(&queue), [brazil, fargo]);
    run(&s.db, sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')").bind(fargo))
        .await;
    let limits = r#"{"hidden": ["scary"]}"#;
    let hide = sqlx::query("INSERT INTO profile_limits (profile_id, limits, updated) VALUES (?1, ?2, 0)");
    run(&s.db, hide.bind(SAM.profile).bind(limits)).await;
    assert_eq!(s.add(&session, &[fargo], "last").await.status(), StatusCode::NOT_FOUND);
    let queue = s.queue(&session).await;
    assert_eq!(next(&queue), [brazil]);
    assert!(!queue.to_string().contains("Fargo"), "{queue}");
}

#[tokio::test]
async fn a_profile_makes_at_most_ten_changes_a_second() {
    let s = server().await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    for _ in 0..10 {
        assert_eq!(s.add(&session, &[brazil], "last").await.status(), StatusCode::OK);
    }
    let refused = s.add(&session, &[brazil], "last").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()["retry-after"], "1");
}

#[tokio::test]
async fn a_queue_carries_on_with_the_devices_next_session() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let queue = json(s.add(&session, &[brazil, fargo], "last").await).await;
    let brazil_entry = entry(&queue, 0);
    let stopped = s.report(&session, 1_000, json!({ "state": "stopped" })).await;
    assert!(stopped["next"].is_null());

    // The device plays Up next's first: the queue goes on without it.
    let played = s.play(brazil, json!({ "entry": brazil_entry })).await;
    assert_eq!(played["queue_kept"], json!(null), "{played}");
    let session = played["session"].as_str().unwrap();
    let queue = s.queue(session).await;
    assert_eq!(queue["now"]["work"], brazil.to_string());
    assert_eq!(next(&queue), [fargo]);

    // Ended and started again with another title: the queue from earlier,
    // said once.
    s.report(session, 1_000, json!({ "state": "stopped" })).await;
    let played = s.play(alien, json!({})).await;
    assert_eq!(played["queue_kept"], 1, "{played}");
    let session = played["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&session).await), [fargo]);
}

#[tokio::test]
async fn a_collection_carries_on_after_up_next() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let collection = Uuid::from_u128(500);
    run(
        &s.db,
        sqlx::query(
            "INSERT INTO collections (id, library_id, title, sort_title, kind, sort, created, seq)
         VALUES (?1, ?2, 'Picks', 'picks', 'manual', 'custom', 0, 0)",
        )
        .bind(collection)
        .bind(s.library),
    )
    .await;
    for (position, work) in [alien, heat, fargo, ronin].iter().enumerate() {
        run(
            &s.db,
            sqlx::query(
                "INSERT INTO collection_works (collection_id, work_id, position, source) VALUES (?1, ?2, ?3, 'owner')",
            )
            .bind(collection)
            .bind(work)
            .bind(position as f64),
        )
        .await;
    }
    let from = json!({ "from": { "kind": "collection", "id": collection } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    let queue = s.queue(&session).await;
    assert_eq!(queue["source"]["title"], "Picks", "{queue}");
    let source: Vec<&str> =
        queue["source"]["next"].as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap()).collect();
    assert_eq!(source, [heat.to_string(), fargo.to_string(), ronin.to_string()]);

    // Up next plays first; the collection after, from where it was.
    s.add(&session, &[brazil], "last").await;
    let near = s.report(&session, 590_000, json!({})).await;
    assert_eq!(near["next"]["entry"]["work"], brazil.to_string(), "{near}");
    assert_eq!(near["next"]["from_source"], false);
    let body = json!({ "entry": near["next"]["entry"]["id"], "replaces": session });
    let session = s.play(brazil, body).await["session"].as_str().unwrap().to_owned();
    let near = s.report(&session, 595_000, json!({})).await;
    assert_eq!(near["next"]["entry"]["work"], heat.to_string(), "{near}");
    assert_eq!(near["next"]["from_source"], true);

    // A step of quality, the same title again: the source stays.
    let session = s.play(brazil, json!({ "replaces": session })).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.queue(&session).await["source"]["title"], "Picks");

    // One of the collection's titles played from Up next isn't its next.
    let queue = json(s.add(&session, &[fargo], "last").await).await;
    let body = json!({ "entry": entry(&queue, 0), "replaces": session });
    let session = s.play(fargo, body).await["session"].as_str().unwrap().to_owned();
    let source = s.queue(&session).await["source"]["next"].clone();
    let works: Vec<&str> = source.as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap()).collect();
    assert_eq!(works, [heat.to_string(), ronin.to_string()]);

    // A collection's titles go in together.
    let added = json(s.add(&session, &[collection], "last").await).await;
    assert_eq!(next(&added), [alien, heat, fargo, ronin]);
}

#[tokio::test]
async fn a_playlist_with_a_title_twice_carries_on_from_its_place() {
    let s = server().await;
    let [alien, _, _, heat, ronin] = s.films[..] else { unreachable!() };
    let playlist = Uuid::from_u128(600);
    let made = sqlx::query("INSERT INTO playlists (id, profile_id, title, created, seq) VALUES (?1, ?2, 'Mine', 0, 0)");
    run(&s.db, made.bind(playlist).bind(SAM.profile)).await;
    for (position, work) in [alien, heat, alien, ronin].iter().enumerate() {
        let entry =
            sqlx::query("INSERT INTO playlist_entries (id, playlist_id, work_id, position) VALUES (?1, ?2, ?3, ?4)");
        run(&s.db, entry.bind(Uuid::from_u128(700 + position as u128)).bind(playlist).bind(work).bind(position as f64))
            .await;
    }
    let from = json!({ "from": { "kind": "playlist", "id": playlist } });
    let mut session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    for (now, then) in [(heat, vec![alien, ronin]), (alien, vec![ronin])] {
        let queue = s.queue(&session).await;
        let first = &queue["source"]["next"][0];
        assert_eq!(first["work"], now.to_string(), "{queue}");
        let body = json!({ "entry": first["id"], "replaces": session });
        session = s.play(now, body).await["session"].as_str().unwrap().to_owned();
        let source = s.queue(&session).await["source"]["next"].clone();
        let works: Vec<Uuid> =
            source.as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap().parse().unwrap()).collect();
        assert_eq!(works, then);
    }
}

#[tokio::test]
async fn autoplay_counts_down_and_asks_after_three_in_a_row() {
    let s = server().await;
    let films = s.films.clone();
    let mut session = s.play(films[0], json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &films[1..], "last").await;
    // Not near the end: nothing named.
    assert!(s.report(&session, 10_000, json!({})).await["next"].is_null());
    for (played, film) in films[1..].iter().enumerate() {
        let near = s.report(&session, 590_000, json!({})).await;
        assert_eq!(near["next"]["entry"]["work"], film.to_string(), "{near}");
        assert_eq!(near["next"]["count_s"], 10);
        // Three autoplayed in a row, nothing touched: Still watching?
        let asks = played == 3;
        assert_eq!(near["next"]["still_watching"], asks, "after {played}: {near}");
        assert_eq!(near["next"]["autoplay"], !asks, "after {played}: {near}");
        let entry = near["next"]["entry"]["id"].clone();
        let body = json!({ "entry": entry, "autoplayed": true, "replaces": session });
        session = s.play(*film, body).await["session"].as_str().unwrap().to_owned();
        if asks {
            break;
        }
    }

    // A key pressed: the run starts again.
    s.add(&session, &[films[0]], "last").await;
    let near = s.report(&session, 590_000, json!({ "touched": true })).await;
    assert_eq!(near["next"]["still_watching"], false, "{near}");
    assert_eq!(near["next"]["autoplay"], true);

    // Autoplay off, in the profile (households.rs changes it): named, but
    // not played on its own.
    run(&s.db, sqlx::query("UPDATE profiles SET autoplay = 0 WHERE id = ?1").bind(SAM.profile)).await;
    let near = s.report(&session, 595_000, json!({})).await;
    assert_eq!(near["next"]["autoplay"], false, "{near}");
    assert_eq!(near["next"]["still_watching"], false);
    assert_eq!(s.queue(&session).await["autoplay"], false);
}
