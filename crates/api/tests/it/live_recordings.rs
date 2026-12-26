//! Live TV's recordings through the API: a rule made from an airing, the
//! schedule it makes, a recording skipped and put back, and who sees what. A member sees only its own
//! rules and recordings; an administrator sees everyone's; a profile its
//! limits keep from recording is refused every route.

#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::get;
use context::{Context, ManualClock, SystemRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;
use crate::told::told_until;

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
const KIM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };
const GRAN: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(6), admin: false };

/// The clock's start: 2027-01-15 08:00 UTC.
const T0: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kim") => Some(KIM),
            Some("gran") => Some(GRAN),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

fn xmltv_time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap().strftime("%Y%m%d%H%M%S +0000").to_string()
}

/// Two programs on one channel: a quiz in an hour, a film after it.
fn guide() -> String {
    let mut xml =
        String::from("<?xml version=\"1.0\"?><tv><channel id=\"one\"><display-name>One</display-name></channel>");
    for (at, long, title, more) in [
        (60, 30, "Quiz Night", "<sub-title>Round One</sub-title><episode-num system=\"onscreen\">S01E01</episode-num>"),
        (120, 90, "The Long Film", "<category>Movie</category><date>1999</date>"),
    ] {
        let _ = write!(
            xml,
            "<programme start=\"{}\" stop=\"{}\" channel=\"one\"><title>{title}</title>{more}</programme>",
            xmltv_time(T0 + at * MINUTE),
            xmltv_time(T0 + (at + long) * MINUTE),
        );
    }
    xml.push_str("</tv>");
    xml
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    api: Served,
    recordings: live::recordings::Recordings,
    channel: Uuid,
    shows: Uuid,
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = format!(
        "#EXTM3U url-tvg=\"{base}/guide.xml\"\n#EXTINF:-1 tvg-id=\"one\" group-title=\"All\",One\n{base}/s/1.ts\n"
    );
    let xml = guide();
    let app = Router::new()
        .route("/list.m3u", get(move || std::future::ready(playlist.clone())))
        .route("/guide.xml", get(move || std::future::ready(xml.clone())));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(u64::try_from(T0 / 1000).unwrap()));
    let context = Context::new(clock, Arc::new(SystemRandom));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in
        [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KIM, "Kim", 3, 0), (GRAN, "Gran", 3, 0)]
    {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, ?5, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let no_recording =
        limits::Limits { live_tv: limits::LiveTv { watch: true, record: false }, ..limits::Limits::default() };
    limits::ProfileLimits::new(context.clone(), db.clone()).set(GRAN.profile, no_recording).await.unwrap();

    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let local = sources_local::this_computer(&connections).await.unwrap();
    let root = dir.path().join("Shows");
    std::fs::create_dir_all(&root).unwrap();
    let shows = catalog
        .add_library(catalog::NewLibrary {
            name: "Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "GB".into(),
            locations: vec![catalog::NewLocation { connection: local, root: root.to_string_lossy().into_owned() }],
        })
        .await
        .unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let live = live::Live::new(context.clone(), db.clone(), connections.clone());
    let tuning =
        live::tuning::Tuning::new(live.clone(), dir.path().join("cache/live"), None, live::tuning::Timings::default());
    let recordings = live::recordings::Recordings::new(
        tuning.clone(),
        catalog.clone(),
        None,
        None,
        dir.path().join("recordings"),
        live::recordings::RecordTimings::default(),
    );
    let api = Api::new(context, db.clone(), accounts, catalog, connections.clone(), jobs, Arc::new(As))
        .with_live(live.clone())
        .with_tuning(tuning)
        .with_recordings(recordings.clone());

    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let info =
        connections.store().create(m3u.as_ref(), "IPTV", &[integrations::Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    for guide in live.all_guides().await.unwrap() {
        live.refresh_guide(guide).await.unwrap();
        live.refresh_guide(guide).await.unwrap();
    }
    let seeing = live::Seeing { profile: OWNER.profile, groups: None };
    let page = live.channels_for(&seeing, &live::Filter::default(), None, 10).await.unwrap();
    let channel = page.items.into_iter().find(|c| c.name == "One").unwrap().id;
    Server { _dir: dir, db, api: api.into(), recordings, channel, shows: shows.library.id }
}

impl Server {
    async fn json(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        let response = self.api.router().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn events(&self, who: &str) -> Body {
        let request = Request::builder().uri("/api/v1/events").header("x-as", who).body(Body::empty()).unwrap();
        self.api.router().oneshot(request).await.unwrap().into_body()
    }

    /// A recording of `who`'s that has ended, as `state`, started at `start`.
    async fn ended(&self, n: u128, who: Viewer, start: i64, state: &str) -> String {
        let id = Uuid::from_u128(n);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, channel_id, channel_name,
                                          program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, hex(?1), ?4, 'One', ?5, ?5 + 1800000, ?5, ?5 + 1800000, 'Quiz', ?6, 0)",
        )
        .bind(id)
        .bind(who.profile)
        .bind(self.shows)
        .bind(self.channel)
        .bind(start)
        .bind(state)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id.to_string()
    }

    /// The ids on each page of the recordings `who` sees, `limit` a page,
    /// from `after`: each page counts `total`, each but the last is full.
    async fn recordings(&self, who: &str, limit: usize, mut after: Option<String>, total: usize) -> Vec<String> {
        let mut seen = Vec::new();
        loop {
            let mut uri = format!("/api/v1/live/recordings?limit={limit}");
            if let Some(after) = &after {
                write!(uri, "&after={after}").unwrap();
            }
            let (status, page) = self.json(who, Method::GET, &uri, None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            assert_eq!(page["total"].as_u64(), Some(total as u64), "{uri}: {page}");
            let items = page["items"].as_array().unwrap();
            seen.extend(items.iter().map(|r| r["id"].as_str().unwrap().to_owned()));
            match page.get("next").and_then(Value::as_str) {
                Some(next) => {
                    assert_eq!(items.len(), limit, "{page}");
                    after = Some(next.to_owned());
                }
                None => return seen,
            }
        }
    }

    fn quiz(&self, kind: &str) -> Value {
        json!({ "kind": kind, "channel": self.channel, "start": T0 + 60 * MINUTE, "library": self.shows })
    }
}

#[tokio::test]
async fn a_rule_makes_the_schedule_each_profile_sees_its_own() {
    let s = server().await;

    let (_, made) = s.json("sam", Method::POST, "/api/v1/live/rules", Some(s.quiz("series"))).await;
    assert_eq!(made["kind"], "series", "{made}");
    assert_eq!(made["title"], "Quiz Night");
    assert_eq!(made["priority"], "normal");
    assert_eq!(made["profile_name"], "Sam", "whose it is, named in the answer: {made}");
    let rule = made["id"].as_str().unwrap().to_owned();

    // The schedule has its episode; the owner sees it too, Kim doesn't.
    let (status, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(status, StatusCode::OK, "{schedule}");
    let items = schedule["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{schedule}");
    assert_eq!(items[0]["state"], "scheduled");
    assert_eq!(items[0]["season"], 1);
    assert_eq!(items[0]["start"], T0 + 60 * MINUTE);
    assert_eq!(items[0]["profile_name"], "Sam");
    let recording = items[0]["id"].as_str().unwrap().to_owned();
    // The owner sees whose it is without reading the accounts (an administration route).
    let (_, all) = s.json("owner", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 1);
    assert_eq!(all["items"][0]["profile_name"], "Sam", "{all}");
    let (_, none) = s.json("kim", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(none["items"], json!([]));
    let (_, rules) = s.json("kim", Method::GET, "/api/v1/live/rules", None).await;
    assert_eq!(rules["items"], json!([]));
    let (_, rules) = s.json("owner", Method::GET, "/api/v1/live/rules", None).await;
    assert_eq!(rules["items"].as_array().unwrap().len(), 1);
    assert_eq!(rules["items"][0]["profile_name"], "Sam", "{rules}");
    for uri in [format!("/api/v1/live/rules/{rule}"), format!("/api/v1/live/recordings/{recording}")] {
        assert_eq!(s.json("sam", Method::GET, &uri, None).await.0, StatusCode::OK, "{uri}");
        assert_eq!(s.json("kim", Method::GET, &uri, None).await.0, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(s.json("kim", Method::DELETE, &uri, None).await.0, StatusCode::NOT_FOUND, "{uri}");
    }

    // Changed: its padding moves the recording's start.
    let uri = format!("/api/v1/live/rules/{rule}");
    let (status, changed) = s.json("sam", Method::PATCH, &uri, Some(json!({ "padding_before": 120 }))).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(schedule["items"][0]["start"], T0 + 58 * MINUTE, "{schedule}");

    // A film isn't a series; a padding past three hours isn't kept.
    let film = json!({ "kind": "series", "channel": s.channel, "start": T0 + 120 * MINUTE, "library": s.shows });
    let (status, refused) = s.json("sam", Method::POST, "/api/v1/live/rules", Some(film)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let mut long = s.quiz("program");
    long["padding_after"] = json!(20_000);
    assert_eq!(s.json("sam", Method::POST, "/api/v1/live/rules", Some(long)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let mut nowhere = s.quiz("program");
    nowhere["start"] = json!(T0 + 61 * MINUTE);
    assert_eq!(s.json("sam", Method::POST, "/api/v1/live/rules", Some(nowhere)).await.0, StatusCode::NOT_FOUND);

    // Skipped, then put back: only by whoever may see it, and only once.
    let restore = format!("/api/v1/live/recordings/{recording}/restore");
    let skipped = s.json("sam", Method::DELETE, &format!("/api/v1/live/recordings/{recording}"), None).await;
    assert_eq!(skipped, (StatusCode::OK, json!({ "rule": null })), "the series' stays");
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(schedule["items"], json!([]), "{schedule}");
    assert_eq!(s.json("kim", Method::POST, &restore, None).await.0, StatusCode::NOT_FOUND);
    let (status, back) = s.json("sam", Method::POST, &restore, None).await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(back["recording"]["state"], "scheduled", "{back}");
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(schedule["items"][0]["id"], back["recording"]["id"], "{schedule}");
    assert_eq!(s.json("sam", Method::POST, &restore, None).await.0, StatusCode::NOT_FOUND, "the skip is gone");
    let again = format!("/api/v1/live/recordings/{}/restore", back["recording"]["id"].as_str().unwrap());
    let (status, refused) = s.json("sam", Method::POST, &again, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not skipped: {refused}");

    // Deleted, the rule's recordings go with it.
    assert_eq!(s.json("sam", Method::DELETE, &uri, None).await.0, StatusCode::NO_CONTENT);
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(schedule["items"], json!([]), "{schedule}");
}

#[tokio::test]
async fn a_library_removed_takes_what_was_to_record_into_it_from_the_schedule_at_once() {
    let s = server().await;
    let (_, made) = s.json("sam", Method::POST, "/api/v1/live/rules", Some(s.quiz("program"))).await;
    assert_eq!((made["movie"].as_bool(), made["reason"].as_str()), (Some(false), None), "{made}");
    tokio::spawn(s.api.send_recording_changes(s.recordings.changes()));
    let mut sams = s.events("sam").await;

    let uri = format!("/api/v1/libraries/{}", s.shows);
    assert_eq!(s.json("owner", Method::DELETE, &uri, None).await.0, StatusCode::NO_CONTENT);
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    assert_eq!(schedule["items"], json!([]), "{schedule}");
    let (_, rules) = s.json("sam", Method::GET, "/api/v1/live/rules", None).await;
    assert_eq!(rules["items"][0]["reason"], "library_gone", "{rules}");
    assert_eq!(rules["items"][0]["movie"], false, "{rules}");
    // The pages open on them ask again.
    told_until(&mut sams, "event: schedule_changed\n").await;
}

#[tokio::test]
async fn what_recordings_change_in_a_library_is_told_to_those_who_see_it() {
    let s = server().await;
    let blind = limits::Limits { libraries: Some(Vec::new()), ..Default::default() };
    s.api.seer().limits().set(KIM.profile, blind).await.unwrap();
    let (tell, changes) = tokio::sync::broadcast::channel(8);
    let sending = tokio::spawn(s.api.send_recording_changes(changes));
    let mut owners = s.events("owner").await;
    let mut kims = s.events("kim").await;
    tell.send(live::recordings::RecordingChange::Folder { library: s.shows }).unwrap();
    tell.send(live::recordings::RecordingChange::Copies { libraries: vec![s.shows] }).unwrap();
    tell.send(live::recordings::RecordingChange::Schedule { profiles: vec![KIM.profile] }).unwrap();
    drop(tell);
    sending.await.unwrap();
    let told = told_until(&mut owners, "event: works_changed\n").await;
    assert!(told.contains(&format!(r#""libraries":["{0}"],"library":"{0}""#, s.shows)), "{told}");
    assert!(told.contains(&format!(r#""files":true,"library":"{}""#, s.shows)), "{told}");
    let told = told_until(&mut kims, "event: schedule_changed\n").await;
    assert!(!told.contains("library_changed") && !told.contains("works_changed"), "a library Kim doesn't see: {told}");
}

#[tokio::test]
async fn a_profile_that_doesnt_record_is_refused() {
    let s = server().await;
    for (method, uri, body) in [
        (Method::GET, "/api/v1/live/rules", None),
        (Method::POST, "/api/v1/live/rules", Some(s.quiz("program"))),
        (Method::GET, "/api/v1/live/schedule", None),
        (Method::GET, "/api/v1/live/recordings", None),
    ] {
        let (status, refused) = s.json("gran", method, uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(refused["code"], "forbidden", "{refused}");
    }
    assert_eq!(s.json("nobody", Method::GET, "/api/v1/live/rules", None).await.0, StatusCode::UNAUTHORIZED);
    // A window past 15 days isn't read.
    let uri = format!("/api/v1/live/schedule?from={T0}&to={}", T0 + 16 * 86_400_000);
    assert_eq!(s.json("sam", Method::GET, &uri, None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn stopping_a_one_programs_recording_takes_its_rule_in_the_same_request() {
    let s = server().await;
    let (status, rule) = s.json("sam", Method::POST, "/api/v1/live/rules", Some(s.quiz("program"))).await;
    assert_eq!(status, StatusCode::CREATED, "{rule}");
    let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
    let stop = format!("/api/v1/live/recordings/{}", schedule["items"][0]["id"].as_str().unwrap());
    // Sent again, it's stopped already: its rule went the first time.
    for went in [rule["id"].clone(), Value::Null] {
        let (status, stopped) = s.json("sam", Method::DELETE, &stop, None).await;
        assert_eq!((status, &stopped["rule"]["id"]), (StatusCode::OK, &went), "{stopped}");
        let (_, rules) = s.json("sam", Method::GET, "/api/v1/live/rules", None).await;
        assert_eq!(rules["items"], json!([]), "{rules}");
        let (_, schedule) = s.json("sam", Method::GET, "/api/v1/live/schedule", None).await;
        assert_eq!(schedule["items"], json!([]), "{schedule}");
    }
}

#[tokio::test]
async fn one_that_has_ended_is_deleted_only_when_thats_asked() {
    let s = server().await;
    for (n, state) in [(11, "recorded"), (12, "missed"), (13, "failed")] {
        let uri = format!("/api/v1/live/recordings/{}", s.ended(n, SAM, T0 - 60 * MINUTE, state).await);
        // As a stop asks, on a page that hasn't heard that it ended.
        for stop in [uri.clone(), format!("{uri}?ended=false")] {
            let (status, refused) = s.json("sam", Method::DELETE, &stop, None).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{state}: {refused}");
            assert_eq!(refused["code"], "invalid", "{refused}");
            assert_eq!(refused["details"]["reason"], "recording_ended", "{refused}");
            assert_eq!(
                refused["details"]["fields"]["id"],
                "This recording has already ended, so there's nothing to stop."
            );
        }
        let (status, unread) = s.json("sam", Method::DELETE, &format!("{uri}?ended=perhaps"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{unread}");
        let (_, kept) = s.json("sam", Method::GET, &uri, None).await;
        assert_eq!(kept["state"], state, "it stays: {kept}");

        let delete = format!("{uri}?ended=true");
        assert_eq!(s.json("kim", Method::DELETE, &delete, None).await.0, StatusCode::NOT_FOUND);
        let deleted = s.json("sam", Method::DELETE, &delete, None).await;
        assert_eq!(deleted, (StatusCode::OK, json!({ "rule": null })));
        assert_eq!(s.json("sam", Method::GET, &uri, None).await.0, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn ended_recordings_page_the_latest_first_as_they_come_and_go() {
    let s = server().await;
    // Sam's six and Kim's two, ties on when each started; one still to come
    // isn't listed.
    let hour = 60 * MINUTE;
    let mut sams = Vec::new();
    for (n, start, state) in [
        (11, 1, "recorded"),
        (12, 2, "missed"),
        (13, 2, "failed"),
        (14, 3, "recorded"),
        (15, 2, "recorded"),
        (16, 4, "recorded"),
    ] {
        sams.push((T0 - start * hour, s.ended(n, SAM, T0 - start * hour, state).await));
    }
    s.ended(21, KIM, T0 - 2 * hour, "recorded").await;
    s.ended(22, KIM, T0 - 5 * hour, "missed").await;
    s.ended(23, SAM, T0 + hour, "scheduled").await;
    sams.sort_by(|a, b| b.cmp(a));
    let sams: Vec<String> = sams.into_iter().map(|(_, id)| id).collect();
    assert_eq!(s.recordings("sam", 200, None, 6).await, sams, "the latest first, then by id");
    for limit in [1, 2, 4] {
        assert_eq!(s.recordings("sam", limit, None, 6).await, sams, "by {limit}");
    }
    assert_eq!(s.recordings("owner", 3, None, 8).await.len(), 8, "an administrator sees everyone's");
    assert_eq!(s.recordings("kim", 1, None, 2).await.len(), 2);

    // The one a page ends on is deleted, as is one not seen yet; one comes
    // before the place and one after.
    let (status, first) = s.json("sam", Method::GET, "/api/v1/live/recordings?limit=2", None).await;
    assert_eq!(status, StatusCode::OK);
    let seen: Vec<String> =
        first["items"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(seen, sams[..2]);
    for id in [&seen[1], &sams[4]] {
        let uri = format!("/api/v1/live/recordings/{id}?ended=true");
        let (status, _) = s.json("sam", Method::DELETE, &uri, None).await;
        assert!(status.is_success(), "{status}");
    }
    let early = s.ended(17, SAM, T0 - 10 * hour, "missed").await;
    s.ended(18, SAM, T0 - 30 * MINUTE, "recorded").await;
    let rest = s.recordings("sam", 2, first["next"].as_str().map(str::to_owned), 6).await;
    let mut expected: Vec<String> = sams[2..].iter().filter(|id| **id != sams[4]).cloned().collect();
    expected.push(early);
    assert_eq!(rest, expected);

    // `limit` and `after`.
    for limit in ["1", "200"] {
        assert_eq!(
            s.json("sam", Method::GET, &format!("/api/v1/live/recordings?limit={limit}"), None).await.0,
            StatusCode::OK
        );
    }
    for limit in ["0", "201", "-1"] {
        let (status, refused) =
            s.json("sam", Method::GET, &format!("/api/v1/live/recordings?limit={limit}"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{limit}");
        assert_eq!(refused["message"], "`limit` must be a number from 1 to 200.");
    }
    let shaped = format!("{}{}", "0".repeat(32), "227822"); // "x" as JSON: a box set's place.
    for after in ["zz", "abc", "", &shaped] {
        let (status, refused) =
            s.json("sam", Method::GET, &format!("/api/v1/live/recordings?after={after}"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{after}");
        assert_eq!(refused["message"], "That page's place can't be read: start from the first page.");
    }
}
