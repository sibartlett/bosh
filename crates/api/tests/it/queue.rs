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

use crate::Served;

/// Whoever the test says is signed in, whether administration is
/// confirmed, how many times its use extended it, and whether the
/// database answers when it's asked.
struct Signed(Arc<Mutex<Viewer>>, Arc<AtomicBool>, Arc<AtomicUsize>, Arc<AtomicBool>);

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

    fn confirmation_held<'a>(
        &'a self,
        _: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Result<bool, ()>> + Send + 'a>> {
        if self.3.load(Ordering::SeqCst) {
            return Box::pin(std::future::ready(Err(())));
        }
        Box::pin(std::future::ready(Ok(self.1.load(Ordering::SeqCst))))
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
    api: Served,
    db: db::Db,
    signed: Arc<Mutex<Viewer>>,
    confirmed: Arc<AtomicBool>,
    /// How many times administration's use extended it.
    extended: Arc<AtomicUsize>,
    /// The database doesn't answer the confirmation check.
    broken: Arc<AtomicBool>,
    playback: playback::Playback,
    clock: Arc<ManualClock>,
    /// The films, as [`FILMS`] orders them.
    films: Vec<Uuid>,
    library: Uuid,
}

/// A server with five films, scanned and probed, and the accounts and
/// profiles of [`SAM`], [`KIM`], [`LEE`], [`OWNER`], [`ADA`] and [`MAY`].
async fn server() -> Server {
    server_reading(None).await
}

/// [`server`], whose playback reads the profiles' limits with `limits`
/// in place of the server's own reader.
async fn server_reading(limits: Option<Arc<dyn playback::LimitsNow>>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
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
    let (films, library) = films(media.path(), &context, &db, &catalog, &connections, connection).await;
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
    let broken = Arc::new(AtomicBool::new(false));
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    if let Some(limits) = limits {
        // The first set stays.
        playback.set_limits(limits);
    }
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(Signed(signed.clone(), confirmed.clone(), extended.clone(), broken.clone())),
    )
    .with_playback(playback.clone())
    .with_downloads(playback::Downloads::new(playback.clone(), dir.path().join("conversions")));
    Server {
        _dir: dir,
        _media: media,
        api: api.into(),
        db,
        signed,
        confirmed,
        extended,
        broken,
        playback,
        clock,
        films,
        library,
    }
}

pub(super) async fn films(
    media: &std::path::Path,
    context: &Context,
    db: &db::Db,
    catalog: &catalog::Catalog,
    connections: &integrations::Connections,
    connection: Uuid,
) -> (Vec<Uuid>, Uuid) {
    for name in FILMS {
        // Each in its own folder: files side by side are one film's copies.
        std::fs::create_dir(media.join(name)).unwrap();
        let film = media.join(name).join(format!("{name}.mp4"));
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
            locations: vec![NewLocation { connection, root: media.to_str().unwrap().to_owned() }],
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
    (films, library.library.id)
}

pub(super) fn browser() -> Value {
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
pub(crate) async fn run(db: &db::Db, query: sqlx::query::Query<'_, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>) {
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
async fn the_play_answer_gives_the_markers_and_up_next_and_watched_come_at_the_credits() {
    let s = server().await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    let file: Uuid =
        sqlx::query_scalar("SELECT p.file_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE c.work_id = ?1")
            .bind(alien)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    // The owner's intro over the chapters' and Plex's; the chapters'
    // credits over Plex's; ad breaks aren't given.
    for (kind, start, end, source) in [
        ("intro", 20_000, 80_000, "owner"),
        ("intro", 10_000, 70_000, "plex"),
        ("credits", 400_000, 590_000, "plex"),
        ("commercial", 200_000, 230_000, "plex"),
    ] {
        let insert = r#"INSERT INTO markers (file_id, kind, start, "end", source) VALUES (?1, ?2, ?3, ?4, ?5)"#;
        run(&s.db, sqlx::query(insert).bind(file).bind(kind).bind(start).bind(end).bind(source)).await;
    }
    let chapters = json!([
        { "start_ms": 0, "end_ms": 15_000, "title": "Prologue" },
        { "start_ms": 15_000, "end_ms": 75_000, "title": "Opening Credits" },
        { "start_ms": 75_000, "end_ms": 380_000 },
        { "start_ms": 380_000, "end_ms": 600_000, "title": "End Credits" },
    ]);
    let chaptered = "UPDATE files SET probe = json_set(probe, '$.chapters', json(?2)) WHERE id = ?1";
    run(&s.db, sqlx::query(chaptered).bind(file).bind(chapters.to_string())).await;

    let played = s.play(alien, json!({})).await;
    assert_eq!(
        played["markers"],
        json!([
            { "kind": "intro", "start_ms": 20_000, "end_ms": 80_000 },
            { "kind": "credits", "start_ms": 380_000, "end_ms": 600_000 },
        ])
    );
    assert_eq!(
        played["chapters"],
        json!([
            { "start_ms": 0, "name": "Prologue" },
            { "start_ms": 15_000, "name": "Opening Credits" },
            { "start_ms": 75_000, "name": "" },
            { "start_ms": 380_000, "name": "End Credits" },
        ])
    );
    let session = played["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil], "last").await;
    // Before the credits, nothing's next; at them, 3 minutes 40 from the
    // end, Up next comes.
    let before = s.report(&session, 370_000, json!({})).await;
    assert!(before["next"].is_null(), "{before}");
    let at = s.report(&session, 381_000, json!({})).await;
    assert_eq!(at["next"]["entry"]["work"], brazil.to_string(), "{at}");
    // And it's watched, at 64 %.
    s.playback.tick().await;
    let watched: bool = sqlx::query_scalar("SELECT watched FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
        .bind(SAM.profile)
        .bind(alien)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(watched);

    // A film without markers: Up next 30 seconds before the end.
    let played = s.play(brazil, json!({ "replaces": session })).await;
    assert_eq!(played["markers"], json!([]));
    let session = played["session"].as_str().unwrap().to_owned();
    s.add(&session, &[alien], "last").await;
    assert!(s.report(&session, 560_000, json!({})).await["next"].is_null());
    assert!(!s.report(&session, 571_000, json!({})).await["next"].is_null());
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
    // A built-in one not renamed is named in the asker's language, as its
    // page names it, not by the title it was kept with.
    run(&s.db, sqlx::query("DELETE FROM collections WHERE builtin = 'top_rated' AND library_id = ?1").bind(s.library))
        .await;
    run(&s.db, sqlx::query("UPDATE collections SET builtin = 'top_rated' WHERE id = ?1").bind(collection)).await;
    assert_eq!(s.queue(&session).await["source"]["title"], "Top Rated");
    run(&s.db, sqlx::query("UPDATE collections SET builtin = NULL WHERE id = ?1").bind(collection)).await;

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

#[tokio::test]
async fn an_administrator_is_refused_adding_before_being_asked_to_confirm() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let queue = json(s.add(&session, &[brazil, fargo], "last").await).await;
    let first = entry(&queue, 0);

    // Unconfirmed, an add, a shuffle or a move is refused for what it is,
    // on a session there is and one there isn't alike: confirming wouldn't
    // let it.
    s.as_viewer(ADA);
    s.confirmed.store(false, Ordering::SeqCst);
    let missing = Uuid::from_u128(99);
    for target in [session.clone(), missing.to_string()] {
        let add = json!({ "works": [alien], "at": "next" });
        for (path, body) in [
            (format!("{target}/queue"), Some(add)),
            (format!("{target}/queue/shuffle"), None),
            (format!("{target}/queue/{first}/move"), Some(json!({ "after": null }))),
        ] {
            let refused = s.send(Method::POST, &format!("/api/v1/playback/{path}"), body).await;
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(json(refused).await["code"], "forbidden", "{path}");
        }
    }

    // A confirmation that can't be read is the server's error, not one to
    // confirm.
    s.broken.store(true, Ordering::SeqCst);
    let failed = s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json(failed).await["code"], "internal");
    s.broken.store(false, Ordering::SeqCst);
    assert_eq!(next(&s.queue_as(&session, SAM).await), [brazil, fargo]);
}

#[tokio::test]
async fn a_full_queue_refuses_more_and_says_its_limit() {
    let s = server().await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    // A title can be in it many times: five adds of a hundred fill it.
    for _ in 0..5 {
        assert_eq!(s.add(&session, &[brazil; 100], "last").await.status(), StatusCode::OK);
    }
    let full = s.add(&session, &[brazil], "next").await;
    assert_eq!(full.status(), StatusCode::CONFLICT);
    let body = json(full).await;
    assert_eq!(body["code"], "queue_full", "{body}");
    assert_eq!(body["details"]["most"], 500);
    assert_eq!(next(&s.queue(&session).await).len(), 500);
}

#[tokio::test]
async fn nothing_to_add_or_shuffle_leaves_the_version() {
    let s = server().await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let version = s.queue(&session).await["version"].clone();
    let shuffled = s.send(Method::POST, &format!("/api/v1/playback/{session}/queue/shuffle"), None).await;
    assert_eq!(json(shuffled).await["version"], version, "nothing to shuffle");
    assert_eq!(json(s.add(&session, &[], "last").await).await["version"], version, "nothing added");
    let queue = json(s.add(&session, &[brazil], "last").await).await;
    let version = queue["version"].clone();
    let shuffled = s.send(Method::POST, &format!("/api/v1/playback/{session}/queue/shuffle"), None).await;
    assert_eq!(json(shuffled).await["version"], version, "one entry is in its only order");
}

/// Sam's playlist of `works`, in order.
async fn playlist(s: &Server, works: &[Uuid]) -> Uuid {
    let playlist = Uuid::from_u128(600);
    let made = sqlx::query("INSERT INTO playlists (id, profile_id, title, created, seq) VALUES (?1, ?2, 'Mine', 0, 0)");
    run(&s.db, made.bind(playlist).bind(SAM.profile)).await;
    for (position, work) in works.iter().enumerate() {
        let entry =
            sqlx::query("INSERT INTO playlist_entries (id, playlist_id, work_id, position) VALUES (?1, ?2, ?3, ?4)");
        run(&s.db, entry.bind(Uuid::from_u128(700 + position as u128)).bind(playlist).bind(work).bind(position as f64))
            .await;
    }
    playlist
}

/// Titles sent to follow a play (a list shuffled, cast) take the place of
/// the list it was played from, as many as Up next has room for, one that
/// can't be queued left out.
#[tokio::test]
async fn titles_to_follow_a_play_take_its_lists_place() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let list = playlist(&s, &[alien, brazil, fargo]).await;
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 0 } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let follow = async |works: &[Uuid]| {
        s.playback.queue_then(session.parse().unwrap(), &changer, works).await.unwrap();
        s.queue(&session).await
    };
    let queue = follow(&[fargo, Uuid::from_u128(77), brazil]).await;
    assert_eq!(next(&queue), [fargo, brazil]);
    assert_eq!(queue["source"], json!(null), "{queue}");
    for _ in 0..5 {
        assert_eq!(s.add(&session, &[fargo; 90], "last").await.status(), StatusCode::OK);
    }
    assert_eq!(next(&follow(&[brazil; 100]).await).len(), 500);
}

/// A second list shuffled takes the place of what the first put in, wherever
/// it was moved, and keeps what was added by hand, in its order and first. So
/// it does after a reload, on another player it moved to, and once a title of
/// the first was taken out and put back (#482, decision 155).
#[tokio::test]
async fn a_second_list_shuffled_takes_the_first_ones_place() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let marks = |queue: &Value| {
        let next = queue["next"].as_array().unwrap();
        next.iter().map(|e| e.get("from_list").cloned()).collect::<Vec<_>>()
    };
    let (by_list, by_hand) = (Some(json!(true)), None::<Value>);
    s.add(&session, &[heat], "last").await;
    s.add(&session, &[brazil, fargo], "then").await;
    let queue = json(s.add(&session, &[ronin], "last").await).await;
    assert_eq!(next(&queue), [heat, brazil, fargo, ronin]);
    assert_eq!(marks(&queue), [by_hand.clone(), by_list.clone(), by_list.clone(), by_hand.clone()]);

    // One of the list's moved first, and the other taken out and put back.
    let (brazils, fargos) = (entry(&queue, 1), entry(&queue, 2));
    let at = format!("/api/v1/playback/{session}/queue");
    s.send(Method::POST, &format!("{at}/{brazils}/move"), Some(json!({ "after": null }))).await;
    s.send(Method::DELETE, &format!("{at}/{fargos}"), None).await;
    s.clock.advance(Duration::from_secs(1));
    let back = json!({ "works": [fargo], "at": "last", "from_list": [0] });
    let queue = json(s.send(Method::POST, &at, Some(back)).await).await;
    assert_eq!(next(&queue), [brazil, heat, ronin, fargo]);
    assert_eq!(marks(&queue), [by_list.clone(), by_hand.clone(), by_hand.clone(), by_list.clone()]);

    // Reloaded, then replaced by a stream of another quality.
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let session = s.play(alien, json!({ "replaces": session })).await["session"].as_str().unwrap().to_owned();
    let queue = json(s.add(&session, &[fargo, brazil], "then").await).await;
    assert_eq!(next(&queue), [heat, ronin, fargo, brazil], "each once");
    // The list's, taken out, leaves nothing of it.
    let queue = json(s.add(&session, &[], "then").await).await;
    assert_eq!(next(&queue), [heat, ronin]);
}

/// Play on a list in its own order takes the place of what a shuffled one
/// left, and keeps what was added by hand; a film or a show's episode
/// played on its own leaves both (#482, decision 171).
#[tokio::test]
async fn play_on_a_list_takes_a_shuffled_ones_place() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let list = playlist(&s, &[alien, brazil, fargo]).await;
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 0 } });
    let played = async |work, more| s.play(work, more).await["session"].as_str().unwrap().to_owned();
    let session = played(heat, json!({})).await;
    s.add(&session, &[ronin], "last").await;
    s.add(&session, &[fargo, brazil], "then").await;

    let session = played(alien, json!({})).await;
    assert_eq!(next(&s.queue(&session).await), [ronin, fargo, brazil], "a film alone");
    // The same list once more at another quality is still the shuffled one.
    let session = played(alien, json!({ "replaces": session })).await;
    assert_eq!(next(&s.queue(&session).await), [ronin, fargo, brazil], "another quality");

    let session = played(alien, from.clone()).await;
    let queue = s.queue(&session).await;
    assert_eq!(next(&queue), [ronin]);
    assert_eq!(queue["source"]["title"], "Mine");

    // So it does from a device whose playback has ended: only what's kept is said.
    s.add(&session, &[fargo, brazil], "then").await;
    s.report(&session, 1000, json!({ "state": "stopped" })).await;
    let again = s.play(alien, from).await;
    assert_eq!(again["queue_kept"], 1, "{again}");
}

/// Undo after another list was played: the older list's titles stay out,
/// and what was added by hand comes back (#482).
#[tokio::test]
async fn a_lists_titles_arent_put_back_once_another_list_was_played() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let at = format!("/api/v1/playback/{session}/queue");
    s.add(&session, &[ronin], "last").await;
    let before = json(s.add(&session, &[brazil, fargo], "then").await).await["version"].clone();
    s.send(Method::DELETE, &at, None).await;
    let back = |works: &[Uuid], lists: &[usize]| {
        let body = json!({ "works": works, "at": "last", "from_list": lists, "version": before });
        s.send(Method::POST, &at, Some(body))
    };
    // Nothing played since: back as they were.
    let queue = json(back(&[ronin, brazil], &[1]).await).await;
    assert_eq!(next(&queue), [ronin, brazil]);

    s.add(&session, &[heat], "then").await;
    let refused = back(&[brazil, fargo], &[0, 1]).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let refused = json(refused).await;
    assert_eq!(refused["code"], "conflict");
    assert_eq!(next(&refused["details"]["queue"]), [ronin, heat]);
    let mixed = json(back(&[brazil, alien], &[0]).await).await;
    assert_eq!(next(&mixed), [ronin, heat, alien], "what was added by hand alone");
}

/// Undo of a removal puts the title back where it was, in one step, by the
/// entries it was between, whichever of them are still there (#482).
#[tokio::test]
async fn a_title_put_back_goes_where_it_was() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let at = format!("/api/v1/playback/{session}/queue");
    let queue = json(s.add(&session, &[brazil, fargo, heat], "last").await).await;
    let ids = [entry(&queue, 0), entry(&queue, 1), entry(&queue, 2)];
    let gone = Uuid::from_u128(77);
    let back = async |place: Value| {
        let body = json!({ "works": [ronin], "at": "last", "place": place });
        let answer = json(s.send(Method::POST, &at, Some(body)).await).await;
        let put = next(&answer).iter().position(|work| *work == ronin).unwrap();
        s.send(Method::DELETE, &format!("{at}/{}", entry(&answer, put)), None).await;
        put
    };
    assert_eq!(back(json!({ "after": null, "before": ids[0] })).await, 0, "it was first");
    assert_eq!(back(json!({ "after": ids[0], "before": ids[1] })).await, 1);
    assert_eq!(back(json!({ "after": ids[2], "before": null })).await, 3, "it was last");
    // The one before it was played or taken out meanwhile, and then both were.
    assert_eq!(back(json!({ "after": gone, "before": ids[1] })).await, 1);
    assert_eq!(back(json!({ "after": gone, "before": gone })).await, 3);
    let body = json!({ "works": [ronin], "at": "next", "place": { "after": null } });
    assert_eq!(s.send(Method::POST, &at, Some(body)).await.status(), StatusCode::BAD_REQUEST);
}

/// Limits read this many times more, holding nothing back, and then not.
struct Unreadable(AtomicUsize);

impl playback::LimitsNow for Unreadable {
    fn access<'a>(&'a self, _: Uuid) -> Pin<Box<dyn Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        let left = self.0.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1));
        let read = left.map(|_| catalog::Access::everything()).map_err(|_| "the household can't be read".into());
        Box::pin(std::future::ready(read))
    }
}

/// Up next saved as a playlist while the profile's limits can't be read says
/// that, as the queue's other actions do, not that it's gone (#482).
#[tokio::test]
async fn saving_up_next_says_when_limits_cant_be_read() {
    let limits = Arc::new(Unreadable(AtomicUsize::new(usize::MAX)));
    let s = server_reading(Some(limits.clone())).await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil], "last").await;
    limits.0.store(0, Ordering::SeqCst);
    let queue = format!("/api/v1/playback/{session}/queue");
    let shuffled = s.send(Method::POST, &format!("{queue}/shuffle"), None).await;
    let saved = s.send(Method::POST, &format!("{queue}/playlist"), None).await;
    assert_eq!((saved.status(), shuffled.status()), (StatusCode::SERVICE_UNAVAILABLE, StatusCode::SERVICE_UNAVAILABLE));
    let saved = json(saved).await;
    assert_eq!(saved["details"]["why"], "limits_unreadable");
    assert_eq!(saved["message"], json(shuffled).await["message"]);

    // Nor is a change made that's then answered so: Up next is as it was.
    let cleared = s.send(Method::DELETE, &queue, None).await;
    assert_eq!(cleared.status(), StatusCode::SERVICE_UNAVAILABLE);
    // What an undo put back is never answered as refused, though they can't be read again.
    let body = json!({ "works": [brazil], "at": "last", "place": { "after": null } });
    let back = s.send(Method::POST, &queue, Some(body.clone())).await;
    assert_eq!(back.status(), StatusCode::SERVICE_UNAVAILABLE);
    limits.0.store(1, Ordering::SeqCst);
    let back = s.send(Method::POST, &queue, Some(body)).await;
    assert_eq!(back.status(), StatusCode::OK);
    assert_eq!(next(&json(back).await), [brazil, brazil]);
}

/// A change sent just as another stream took the session's place (a
/// quality, Automatic's step) is made to the queue where it is now (#482).
#[tokio::test]
async fn a_change_sent_as_the_stream_changes_goes_to_the_one_that_took_over() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let first = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    let second = s.play(alien, json!({ "replaces": first })).await["session"].as_str().unwrap().to_owned();
    let third = s.play(alien, json!({ "replaces": second })).await["session"].as_str().unwrap().to_owned();
    for (session, work, at) in [(&first, brazil, "last"), (&second, fargo, "next"), (&first, heat, "last")] {
        let added = s.add(session, &[work], at).await;
        assert_eq!(added.status(), StatusCode::OK, "{at}");
        assert_eq!(json(added).await["session"], third.as_str());
    }
    let queue = s.queue(&third).await;
    assert_eq!(next(&queue), [fargo, brazil, heat]);
    let uri = format!("/api/v1/playback/{first}/queue/{}", entry(&queue, 0));
    let removed = s.send(Method::DELETE, &uri, None).await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(next(&json(removed).await), [brazil, heat]);

    // Reading it says it's gone from there, and no one else's reach it.
    let old = format!("/api/v1/playback/{first}/queue");
    assert_eq!(s.send(Method::GET, &old, None).await.status(), StatusCode::NOT_FOUND);
    s.as_viewer(LEE);
    assert_eq!(s.add(&first, &[brazil], "last").await.status(), StatusCode::NOT_FOUND);
    s.as_viewer(SAM);

    // With another title playing too; but the rest of a list, which
    // follows the title it began with, is the new session's to be sent.
    assert_eq!(s.add(&second, &[fargo], "then").await.status(), StatusCode::NOT_FOUND);
    let film = s.play(ronin, json!({})).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.add(&third, &[fargo], "then").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.add(&third, &[alien], "last").await.status(), StatusCode::OK);
    assert_eq!(next(&s.queue(&film).await), [brazil, heat, alien]);
    // Saved as a playlist, it's found there too.
    let saved = s.send(Method::POST, &format!("/api/v1/playback/{third}/queue/playlist"), None).await;
    assert_eq!(saved.status(), StatusCode::CREATED);

    // Moved to another device, it's there.
    let there = json!({ "device": Uuid::from_u128(11), "queue_from": film });
    let moved = s.play(ronin, there).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.add(&film, &[fargo], "last").await.status(), StatusCode::OK);
    assert_eq!(next(&s.queue(&moved).await), [brazil, heat, alien, fargo]);
}

/// A browser that takes a queue moved to it, and left one of its own
/// earlier, carries on the one it took once that's left too (#482).
#[tokio::test]
async fn a_browser_picks_up_the_queue_it_left_last() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let there = Uuid::from_u128(11);
    let own = s.play(alien, json!({ "device": there })).await["session"].as_str().unwrap().to_owned();
    s.add(&own, &[brazil], "last").await;
    s.report(&own, 1_000, json!({ "state": "stopped" })).await;
    s.clock.advance(Duration::from_secs(60));

    let here = s.play(heat, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&here, &[fargo], "last").await;
    s.report(&here, 1_000, json!({ "state": "stopped" })).await;
    let moved = s.play(heat, json!({ "device": there, "queue_from": here })).await;
    let moved = moved["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&moved).await), [fargo]);
    // The browser it came from has none to carry on.
    let after = s.play(ronin, json!({})).await;
    assert_eq!(after["queue_kept"], json!(null), "{after}");
    s.report(&moved, 1_000, json!({ "state": "stopped" })).await;

    let again = s.play(ronin, json!({ "device": there })).await;
    assert_eq!(next(&s.queue(again["session"].as_str().unwrap()).await), [fargo], "not the one before it");
}

/// One moved to it with nothing in it isn't what it carries on.
#[tokio::test]
async fn a_browser_picks_up_no_empty_queue_over_its_own() {
    let s = server().await;
    let [alien, brazil, _, heat, ronin] = s.films[..] else { unreachable!() };
    let there = Uuid::from_u128(11);
    let own = s.play(alien, json!({ "device": there })).await["session"].as_str().unwrap().to_owned();
    s.add(&own, &[brazil], "last").await;
    s.report(&own, 1_000, json!({ "state": "stopped" })).await;
    s.clock.advance(Duration::from_secs(60));

    let here = s.play(heat, json!({})).await["session"].as_str().unwrap().to_owned();
    s.report(&here, 1_000, json!({ "state": "stopped" })).await;
    let moved = s.play(heat, json!({ "device": there, "queue_from": here })).await;
    s.report(moved["session"].as_str().unwrap(), 1_000, json!({ "state": "stopped" })).await;

    let again = s.play(ronin, json!({ "device": there })).await;
    assert_eq!(next(&s.queue(again["session"].as_str().unwrap()).await), [brazil]);
}

/// An app is sent a hundred titles at most: what's after them isn't lost.
#[tokio::test]
async fn what_an_app_wasnt_sent_of_a_long_queue_stays() {
    let s = server().await;
    let [alien, _, fargo, heat, _] = s.films[..] else { unreachable!() };
    for (last, left) in [(None, vec![]), (Some(fargo), vec![fargo])] {
        let here = s.play(heat, json!({})).await["session"].as_str().unwrap().to_owned();
        s.add(&here, &[alien; 100], "last").await;
        s.add(&here, last.as_slice(), "last").await;
        s.report(&here, 1_000, json!({ "state": "stopped" })).await;
        let moving = s.playback.queue_moving(here.parse().unwrap(), SAM.profile, heat).await.unwrap().unwrap();
        assert_eq!(moving.works, [alien; 100]);
        s.playback.queue_moved(&moving);
        let after = s.play(heat, json!({})).await["session"].as_str().unwrap().to_owned();
        assert_eq!(next(&s.queue(&after).await), left);
        s.report(&after, 1_000, json!({ "state": "stopped" })).await;
    }
}

/// A browser that shuffles a list sends what follows with `then`: the title
/// playing, first in the new order too, leaves its old list, and one that
/// can't be queued (gone, or still to air) is left out alone.
#[tokio::test]
async fn a_browsers_shuffled_list_follows_what_plays() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let list = playlist(&s, &[alien, brazil, fargo, heat, ronin]).await;
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 0 } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[heat], "next").await;
    // The title playing opened again, as a player does that starts afresh: the list is still its own.
    let session = s.play(alien, json!({ "start_ms": 0 })).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.queue(&session).await["source"]["title"], "Mine");

    let followed = s.add(&session, &[ronin, Uuid::from_u128(77), brazil], "then").await;
    assert_eq!(followed.status(), StatusCode::OK);
    let queue = json(followed).await;
    assert_eq!(next(&queue), [heat, ronin, brazil], "after what was added by hand");
    assert_eq!(queue["source"], json!(null), "{queue}");
    assert_eq!(queue["now"]["work"], alien.to_string());

    // Nothing that follows: the old list goes all the same.
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 0 } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    assert_eq!(json(s.add(&session, &[], "then").await).await["source"], json!(null));
    // Too many at once, as any add.
    assert_eq!(s.add(&session, &[brazil; 101], "then").await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_playlist_added_keeps_its_repeated_titles_and_starts_from_the_copy_played() {
    let s = server().await;
    let [alien, brazil, _, heat, ronin] = s.films[..] else { unreachable!() };
    let list = playlist(&s, &[alien, heat, alien, ronin]).await;
    let session = s.play(brazil, json!({})).await["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&json(s.add(&session, &[list], "last").await).await), [alien, heat, alien, ronin]);
    // Cleared, so none of its titles is passed over as queued already.
    s.send(Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;

    // Played from its second Alien, it carries on after that one.
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 2 } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    let source = s.queue(&session).await["source"]["next"].clone();
    let works: Vec<&str> = source.as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap()).collect();
    assert_eq!(works, [ronin.to_string()]);
    // A place that isn't the title's is its first.
    let from = json!({ "from": { "kind": "playlist", "id": list, "at": 3 } });
    let session = s.play(alien, from).await["session"].as_str().unwrap().to_owned();
    let source = s.queue(&session).await["source"]["next"].clone();
    let works: Vec<&str> = source.as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap()).collect();
    assert_eq!(works, [heat.to_string(), alien.to_string(), ronin.to_string()]);
}

#[tokio::test]
async fn nothing_plays_on_its_own_after_an_extra() {
    let s = server().await;
    let [alien, brazil, ..] = s.films[..] else { unreachable!() };
    run(&s.db, sqlx::query("UPDATE works SET kind = 'extra', extra_type = 'trailer' WHERE id = ?1").bind(alien)).await;
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    assert_eq!(s.add(&session, &[brazil], "last").await.status(), StatusCode::OK);
    let near = s.report(&session, 590_000, json!({})).await;
    assert!(near["next"].is_null(), "{near}");
    // The next title played takes Up next up again.
    let session = s.play(s.films[2], json!({})).await["session"].as_str().unwrap().to_owned();
    let near = s.report(&session, 590_000, json!({})).await;
    assert_eq!(near["next"]["entry"]["work"], brazil.to_string(), "{near}");
}

#[tokio::test]
async fn an_idle_players_queue_takes_titles_first_or_last_and_says_nothing() {
    let s = server().await;
    let [alien, brazil, fargo, heat, _] = s.films[..] else { unreachable!() };
    let device: Uuid = DEVICE.parse().unwrap();
    let everything = catalog::Access::everything();
    // A queue left by the device's last session.
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil], "last").await;
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;

    // A Jellyfin app's Play next and Add to queue, to it idle.
    for (work, at) in [(fargo, playback::At::Last), (heat, playback::At::Next)] {
        let added = s.playback.queue_for_device(SAM.profile, device, "Pixel", &[work], everything.clone(), at).await;
        drop(added.unwrap());
    }

    // Its next session takes them up with what it's sent to play, quietly.
    let played = s.play(alien, json!({})).await;
    assert_eq!(played["queue_kept"], json!(null), "{played}");
    let session = played["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&session).await), [heat, brazil, fargo]);
}

#[tokio::test]
async fn titles_of_both_kinds_to_follow_a_play_go_each_in_their_kinds_queue() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let device: Uuid = DEVICE.parse().unwrap();
    let everything = catalog::Access::everything;
    // Heat and Ronin, tracks for this test.
    for track in [heat, ronin] {
        run(&s.db, sqlx::query("UPDATE works SET kind = 'track' WHERE id = ?1").bind(track)).await;
    }

    // Sent to an idle player, a film with a track and a film after it: the
    // film's session picks the film up, and the track stays for the next
    // track played.
    let works = [ronin, brazil];
    let next_to = playback::At::Next;
    let undo = s.playback.queue_for_device(SAM.profile, device, "Pixel", &works, everything(), next_to).await.unwrap();
    // Taken out of both when it can't be sent.
    s.playback.queue_undo(undo);
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    assert!(next(&s.queue(&session).await).is_empty());
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;
    let undo = s.playback.queue_for_device(SAM.profile, device, "Pixel", &works, everything(), next_to).await.unwrap();
    drop(undo);
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&session).await), [brazil]);

    // To one that plays, likewise.
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let undo = s.playback.queue_to_follow(session.parse().unwrap(), &changer, &[fargo, heat]).await.unwrap();
    drop(undo);
    assert_eq!(next(&s.queue(&session).await), [fargo, brazil]);
    let played = s.play(heat, json!({ "replaces": session })).await;
    assert_eq!(next(&s.queue(played["session"].as_str().unwrap()).await), [heat, ronin]);
    // Added by hand to one that plays, the other kind is still refused.
    let refused = s.add(played["session"].as_str().unwrap(), &[fargo], "last").await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn play_shuffled_of_the_other_kind_starts_a_new_queue_on_a_live_session() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    // Heat and Ronin, tracks for this test.
    for track in [heat, ronin] {
        run(&s.db, sqlx::query("UPDATE works SET kind = 'track' WHERE id = ?1").bind(track)).await;
    }
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil, fargo], "last").await;
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let shuffled = s.playback.queue_replace_shuffled(session.parse().unwrap(), &changer, &[heat, ronin]).await;
    let (first, undo) = shuffled.unwrap();
    drop(undo);
    // The films' queue is left as it was, and the tracks' is their
    // session's.
    assert_eq!(next(&s.queue(&session).await), [brazil, fargo]);
    let other = if first == heat { ronin } else { heat };
    let session = s.play(first, json!({ "replaces": session })).await["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&session).await), [other]);
}

#[tokio::test]
async fn what_a_command_put_in_is_taken_out_when_it_cant_be_sent() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let device: Uuid = DEVICE.parse().unwrap();
    let everything = catalog::Access::everything();
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil], "last").await;

    // Added, then taken out: what was there stays.
    let undo = s
        .playback
        .queue_for_device(SAM.profile, device, "Pixel", &[fargo, heat], everything.clone(), playback::At::Next)
        .await
        .unwrap();
    assert_eq!(next(&s.queue(&session).await), [fargo, heat, brazil]);
    s.playback.queue_undo(undo);
    assert_eq!(next(&s.queue(&session).await), [brazil]);

    // Replaced by Play shuffled, then put back.
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let (first, undo) =
        s.playback.queue_replace_shuffled(session.parse().unwrap(), &changer, &[heat, ronin]).await.unwrap();
    assert!([heat, ronin].contains(&first));
    assert_eq!(next(&s.queue(&session).await).len(), 1);
    s.playback.queue_undo(undo);
    assert_eq!(next(&s.queue(&session).await), [brazil]);

    // Given more while kept for the idle device, then taken out: its next
    // session still says the queue from earlier is there.
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;
    let undo = s
        .playback
        .queue_for_device(SAM.profile, device, "Pixel", &[fargo], everything.clone(), playback::At::Next)
        .await
        .unwrap();
    s.playback.queue_undo(undo);
    let played = s.play(heat, json!({})).await;
    assert_eq!(played["queue_kept"], 1, "{played}");
    assert_eq!(next(&s.queue(played["session"].as_str().unwrap()).await), [brazil]);
}

#[tokio::test]
async fn play_shuffled_to_an_idle_player_takes_a_playlists_titles() {
    let s = server().await;
    let [alien, brazil, _, heat, ronin] = s.films[..] else { unreachable!() };
    let device: Uuid = DEVICE.parse().unwrap();
    let list = playlist(&s, &[alien, heat, alien, ronin]).await;
    let (first, undo) = s
        .playback
        .queue_shuffled_for_device(SAM.profile, device, "Pixel", &[list], catalog::Access::everything())
        .await
        .unwrap();
    drop(undo);
    let mut expected = vec![alien, heat, alien, ronin];
    let at = expected.iter().position(|w| *w == first).expect("one of the playlist's titles");
    expected.remove(at);
    let played = s.play(first, json!({})).await;
    let session = played["session"].as_str().unwrap().to_owned();
    let mut got = next(&s.queue(&session).await);
    got.sort();
    expected.sort();
    assert_eq!(got, expected);
    assert!(!got.contains(&brazil));
}

#[tokio::test]
async fn a_kept_queue_hides_what_limits_changed_meanwhile_hide() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil, fargo], "last").await;
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;

    // Fargo is hidden while the queue is kept for the device.
    run(&s.db, sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')").bind(fargo))
        .await;
    let limits = sqlx::query("INSERT INTO profile_limits (profile_id, limits, updated) VALUES (?1, ?2, 0)");
    run(&s.db, limits.bind(SAM.profile).bind(r#"{"hidden": ["scary"]}"#)).await;
    let rule = catalog::Rule { hidden: vec!["scary".into()], ..catalog::Rule::default() };
    s.playback.end_unseen(SAM.profile, &catalog::Access::new(None, vec![rule])).await;

    // The device's next session's bar counts only what it sees, before
    // the queue is read.
    let played = s.play(alien, json!({})).await;
    let session: Uuid = played["session"].as_str().unwrap().parse().unwrap();
    let summary = s.playback.queue_summary(session).unwrap();
    assert_eq!(summary.count, 1);
    assert_eq!(summary.first.map(|e| e.work), Some(brazil));
}

#[tokio::test]
async fn an_idle_players_queue_is_said_unless_what_was_put_in_is_meant_to_be_quiet() {
    let s = server().await;
    let [alien, brazil, fargo, heat, ronin] = s.films[..] else { unreachable!() };
    let device: Uuid = DEVICE.parse().unwrap();
    let everything = catalog::Access::everything();
    let add = |work: Uuid| {
        let access = everything.clone();
        let playback = s.playback.clone();
        async move { playback.queue_for_device(SAM.profile, device, "Pixel", &[work], access, playback::At::Next).await }
    };
    let session = s.play(alien, json!({})).await["session"].as_str().unwrap().to_owned();
    s.add(&session, &[brazil], "last").await;
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;

    // One add taken out after another was made: the other's stays quiet.
    let first = add(fargo).await.unwrap();
    // At the same moment: each change is told apart all the same.
    drop(add(heat).await.unwrap());
    s.playback.queue_undo(first);
    let played = s.play(alien, json!({})).await;
    assert_eq!(played["queue_kept"], json!(null), "{played}");
    let session = played["session"].as_str().unwrap().to_owned();
    assert_eq!(next(&s.queue(&session).await), [heat, brazil]);

    // Put in for a play the device never answered: it stays, and is said.
    s.report(&session, 1_000, json!({ "state": "stopped" })).await;
    let unanswered = add(ronin).await.unwrap();
    s.playback.queue_unanswered(unanswered);
    let played = s.play(alien, json!({})).await;
    assert_eq!(played["queue_kept"], 3, "{played}");
    assert_eq!(next(&s.queue(played["session"].as_str().unwrap()).await), [ronin, heat, brazil]);
}

#[tokio::test]
async fn an_entry_added_from_a_browser_the_person_named_says_its_name() {
    let s = server().await;
    let [alien, brazil, fargo, ..] = s.films[..] else { unreachable!() };
    let laptop = Uuid::from_u128(41);
    run(
        &s.db,
        sqlx::query(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, chosen) VALUES (?1, ?2, 'x', 0, 0, 'Studio Mac')",
        )
        .bind(SAM.account)
        .bind(laptop),
    )
    .await;
    let played = s.play(alien, json!({})).await;
    let session = played["session"].as_str().unwrap();
    let uri = format!("/api/v1/playback/{session}/queue");
    let from = |device: Uuid, work: Uuid| {
        Request::builder()
            .method(Method::POST)
            .uri(&uri)
            .header("x-requested-with", "web")
            .header("x-bosh-device", device.to_string())
            .header("user-agent", "Mozilla/5.0 (Macintosh) Firefox/140.0")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "works": [work], "at": "last" }).to_string()))
            .unwrap()
    };
    s.api.router().oneshot(from(laptop, brazil)).await.unwrap();
    let added = json(s.api.router().oneshot(from(Uuid::from_u128(42), fargo)).await.unwrap()).await;
    assert_eq!(added["next"][0]["added_by"]["device"], "Studio Mac", "{added}");
    assert_eq!(added["next"][1]["added_by"]["device"], "Firefox on Mac", "not named: its browser and system");
}
