//! What background work did, through the API (web.md#activity): each kind
//! summed up, the runs a page at a time and filtered, each kind's numbers,
//! the minutes it ran against the minutes something played; for
//! administrators only.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Clock, Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const PASSWORD: &str = "correct horse battery";
const KIND: &str = "test.work";

/// Does as each subject says.
struct Work;

impl Handler for Work {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            if job.subject.starts_with("bad") {
                return Err(JobError::give_up("it isn't media"));
            }
            job.done(4);
            job.summary("4 made");
            Ok(Done::Finished)
        })
    }
}

struct Server {
    dir: tempfile::TempDir,
    db: db::Db,
    api: Served,
    accounts: Accounts,
    jobs: jobs::Jobs,
    live: live::Live,
    clock: Arc<ManualClock>,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let previews = playback::Previews::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
        dir.path().join("generated"),
    );
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let machine = playback::Machine::new(playback.clone(), dir.path().to_path_buf());
    let check = Schedule {
        name: "test.check".into(),
        every: Duration::from_secs(300),
        kind: KIND,
        subject: "check".into(),
        class: Class::Upkeep,
        check: true,
    };
    let daily = Schedule {
        name: "test.daily".into(),
        every: Duration::from_secs(86_400),
        kind: KIND,
        subject: "daily".into(),
        class: Class::Upkeep,
        check: false,
    };
    let live = live::Live::new(context.clone(), db.clone(), connections.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(Arc::new(Work)).handler(previews);
    let jobs = live
        .handlers()
        .into_iter()
        .fold(jobs, |jobs, handler| jobs.handler(handler))
        .schedule(check)
        .schedule(daily)
        .cpu(jobs::CpuPool::new(1))
        .build();
    let api = Api::new(
        context,
        db.clone(),
        accounts.clone(),
        catalog,
        connections,
        jobs.clone(),
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback)
    .with_machine(machine)
    .with_live(live.clone());
    Server { dir, db, api: api.into(), accounts, jobs, live, clock }
}

impl Server {
    fn now(&self) -> i64 {
        let since = self.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap();
        i64::try_from(since.as_millis()).unwrap()
    }
}

async fn send(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
    let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    s.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
}

async fn call(s: &Server, uri: &str, cookie: Option<&str>) -> (StatusCode, Value) {
    read(send(s, Method::GET, uri, cookie, None).await).await
}

async fn post(s: &Server, uri: &str, cookie: &str) -> (StatusCode, Value) {
    read(send(s, Method::POST, uri, Some(cookie), None).await).await
}

async fn read(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sam, the owner, and Priya, a member: their cookies.
async fn household(s: &Server) -> (String, String) {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let sam = cookie(&response);
    let body = json!({ "role": "member", "note": "Priya" });
    let response = send(s, Method::POST, "/api/v1/invitations", Some(&sam), Some(body)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let made: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let body = json!({ "code": made["code"], "name": "Priya", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    (sam, cookie(&response))
}

/// Runs the queue until `runs` runs are kept, then stops it.
async fn run_until(s: &Server, runs: usize) {
    let runner = s.jobs.clone();
    let task = tokio::spawn(async move { runner.run().await.unwrap() });
    for _ in 0..500 {
        if s.jobs.runs(&jobs::RunFilter::default(), 200).await.unwrap().len() >= runs {
            s.jobs.stop();
            task.await.unwrap();
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the runs weren't kept");
}

#[tokio::test]
async fn only_administrators_read_what_background_work_did() {
    let s = server().await;
    let (_, priya) = household(&s).await;
    for uri in ["/api/v1/jobs/kinds", "/api/v1/jobs/runs", "/api/v1/jobs/stats", "/api/v1/jobs/busy"] {
        assert_eq!(call(&s, uri, None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(call(&s, uri, Some(&priya)).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
}

#[tokio::test]
async fn runs_come_a_page_at_a_time_filtered_by_kind_and_failures() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    for subject in ["a", "b", "c", "bad-1", "bad-2"] {
        s.jobs.queue(KIND, subject, Class::New, false).await.unwrap();
    }
    run_until(&s, 5).await;

    let (status, page) = call(&s, "/api/v1/jobs/runs?limit=2", Some(&sam)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let first = &page["items"][0];
    assert_eq!(first["kind"], KIND);
    assert!(first["started"].is_string() && first["ended"].is_string());
    let mut seen: Vec<String> = Vec::new();
    let mut page = page;
    loop {
        for item in page["items"].as_array().unwrap() {
            seen.push(item["id"].as_str().unwrap().to_owned());
        }
        let Some(next) = page["next"].as_str() else { break };
        let (status, again) = call(&s, &format!("/api/v1/jobs/runs?limit=2&after={next}"), Some(&sam)).await;
        assert_eq!(status, StatusCode::OK);
        page = again;
    }
    assert_eq!(seen.len(), 5, "every run once: {seen:?}");
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 5);

    let (_, failures) = call(&s, "/api/v1/jobs/runs?failures=true", Some(&sam)).await;
    let failures = failures["items"].as_array().unwrap();
    assert_eq!(failures.len(), 2);
    assert!(failures.iter().all(|r| r["outcome"] == "gave_up" && r["error"] == "it isn't media"));
    let (_, done) = call(&s, &format!("/api/v1/jobs/runs?kind={KIND}&failures=false"), Some(&sam)).await;
    let ok = done["items"].as_array().unwrap().iter().find(|r| r["outcome"] == "finished").unwrap();
    assert_eq!((ok["done"].as_u64(), ok["summary"].as_str()), (Some(4), Some("4 made")));
    let (_, other) = call(&s, "/api/v1/jobs/runs?kind=other.kind", Some(&sam)).await;
    assert!(other["items"].as_array().unwrap().is_empty());

    for bad in ["/api/v1/jobs/runs?limit=0", "/api/v1/jobs/runs?after=zz", "/api/v1/jobs/runs?failures=maybe"] {
        assert_eq!(call(&s, bad, Some(&sam)).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
}

/// A run of seek previews' backlog, kept as if its job had made it: when it
/// ended, and the items it named, `true` for one it couldn't do.
async fn backlog_run(s: &Server, id: u128, ended: i64, items: &[(u128, bool)]) {
    previews_run(s, id, Class::Idle, &BACKLOG.to_string(), ended, items).await;
}

/// The location whose previews are made, and its backlog's job.
const BACKLOG: Uuid = Uuid::from_u128(9);

/// As [`backlog_run`], at `class`, of the job for `subject`: a location's
/// backlog, or a title opened's, `{location}/{file}`.
async fn previews_run(s: &Server, id: u128, class: Class, subject: &str, ended: i64, items: &[(u128, bool)]) {
    let of = |failed: bool| i64::try_from(items.iter().filter(|i| i.1 == failed).count()).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO job_runs (id, job_id, kind, subject, class, started, ended, outcome, done, failed, skipped)
         VALUES (?1, ?2, ?3, ?8, ?4, ?5, ?5, 'finished', ?6, ?7, 0)",
    )
    .bind(Uuid::from_u128(id))
    // One job for the backlog, and one for each title opened, as the queue has them.
    .bind(if subject.contains('/') { Uuid::from_u128(id) } else { BACKLOG })
    .bind(playback::previews::PREVIEWS)
    .bind(class.number())
    .bind(ended)
    .bind(of(false))
    .bind(of(true))
    .bind(subject)
    .execute(&mut *tx)
    .await
    .unwrap();
    for (n, (item, failed)) in (0_i64..).zip(items) {
        sqlx::query("INSERT INTO job_run_items (run_id, item, n, error) VALUES (?1, ?2, ?3, ?4)")
            .bind(Uuid::from_u128(id))
            .bind(Uuid::from_u128(*item))
            .bind(n)
            .bind(failed.then_some("unreadable"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_run_says_how_much_of_it_the_same_nights_later_runs_named_again() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    backlog_run(&s, 1, s.now() - 3 * 3_600_000, &[(1, false), (2, false)]).await;
    backlog_run(&s, 2, s.now() - 3_600_000, &[(2, false), (4, false)]).await;
    // The later one is on the page before.
    let (_, page) = call(&s, "/api/v1/jobs/runs?limit=1", Some(&sam)).await;
    assert!(page["items"][0].get("done_again").is_none(), "{page}");
    let after = page["next"].as_str().unwrap();
    let (_, page) = call(&s, &format!("/api/v1/jobs/runs?limit=1&after={after}"), Some(&sam)).await;
    let first = &page["items"][0];
    assert_eq!((&first["done"], &first["done_again"]), (&json!(2), &json!(1)), "{page}");
    assert!(first.get("failed_again").is_none(), "{page}");
}

/// A library of films, and its one location, both `id`.
async fn films_location(s: &Server, id: Uuid, position: i64, root: &str) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Films', 'movies', ?2, 'en', 'US', 0, 0)",
    )
    .bind(id)
    .bind(position)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?1, ?1, ?1, ?2, 0)")
        .bind(id)
        .bind(root)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// File `n` in `location`, whose seek previews were made, or failed with `code`.
async fn previewed_file(s: &Server, location: Uuid, n: u128, path: &str, code: Option<&str>) {
    let file = Uuid::from_u128(n);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO files (id, location_id, path, size, fingerprint, change_seq, added)
         VALUES (?1, ?2, ?3, 1, ?1, 0, 0)",
    )
    .bind(file)
    .bind(location)
    .bind(path)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO previews (fingerprint, size, version, made, error_code) VALUES (?1, 1, 1, 0, ?2)")
        .bind(file)
        .bind(code)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Files are kept with `/` between their names whatever the system. They're
/// shown as their location's writes paths, those that failed before too.
#[tokio::test]
async fn a_files_path_is_written_as_its_locations_system_writes_it() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    for (n, root, shown) in
        [(1_u128, r"D:\Films", r"Heat (1995)\Heat.mkv"), (2, "/media/films", "Heat (1995)/Heat.mkv")]
    {
        let (library, file) = (Uuid::from_u128(10 * n), Uuid::from_u128(n));
        films_location(&s, library, i64::try_from(n).unwrap(), root).await;
        previewed_file(&s, library, n, "Heat (1995)/Heat.mkv", Some("unreadable")).await;
        backlog_run(&s, 100 + n, s.now(), &[(n, true)]).await;

        let (_, run) = call(&s, &format!("/api/v1/jobs/runs/{}/items", Uuid::from_u128(100 + n)), Some(&sam)).await;
        assert_eq!(run["items"][0]["path"], shown, "{run}");
        assert_eq!(run["items"][0]["still_failed"], true, "{run}");
        let (_, failed) = call(&s, "/api/v1/libraries/background/previews/failed", Some(&sam)).await;
        let failed = failed["items"].as_array().unwrap();
        let failed = failed.iter().find(|f| f["file"] == json!(file)).unwrap();
        assert_eq!((&failed["root"], &failed["path"]), (&json!(root), &json!(shown)));
    }
}

/// A file put right since isn't offered to be tried again, however the page
/// that lists it was opened: the server says so, not the page's memory.
#[tokio::test]
async fn an_item_done_since_or_gone_no_longer_waits_on_its_failure() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    films_location(&s, BACKLOG, 0, "/films").await;
    // Films 1 and 2 are there, of which 2 was made since; 3 is gone.
    previewed_file(&s, BACKLOG, 1, "1.mkv", Some("unreadable")).await;
    previewed_file(&s, BACKLOG, 2, "2.mkv", None).await;
    backlog_run(&s, 101, s.now(), &[(1, true), (2, true), (3, true)]).await;

    let (_, run) = call(&s, &format!("/api/v1/jobs/runs/{}/items", Uuid::from_u128(101)), Some(&sam)).await;
    let still: Vec<_> = run["items"].as_array().unwrap().iter().map(|i| i["still_failed"].clone()).collect();
    assert_eq!(still, [true, false, false], "{run}");
}

impl Server {
    /// A guide or a lineup read from `file` in the data folder.
    async fn source(&self, integration: &str, role: integrations::Role, file: &str, holds: &str) -> Uuid {
        let path = self.holds(file, holds);
        let connections = self.live.connections();
        let kind = connections.registry().get(integration).unwrap().clone();
        let settings = json!({ "file": path });
        let info = connections.store().create(kind.as_ref(), file, &[role], settings).await.unwrap();
        connections.open(info.id).await.unwrap();
        self.live.adopt().await.unwrap();
        info.id
    }

    fn holds(&self, file: &str, holds: &str) -> std::path::PathBuf {
        let path = self.dir.path().join(file);
        std::fs::write(&path, holds).unwrap();
        path
    }

    /// Runs the job of `kind` for `source`, a second after the one before,
    /// and waits for its run to be kept.
    async fn read(&self, kind: &str, source: Uuid) {
        let runs = async || self.jobs.runs(&jobs::RunFilter::default(), 200).await.unwrap().len();
        let before = runs().await;
        self.clock.advance(Duration::from_secs(1));
        self.jobs.queue(kind, &source.to_string(), Class::Live, true).await.unwrap();
        for _ in 0..1_000 {
            if runs().await > before {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{kind} never ran");
    }
}

const GUIDE: &str = "<tv><channel id=\"one\"><display-name>One</display-name></channel></tv>";
const LINEUP: &str = "#EXTM3U\n#EXTINF:-1 tvg-id=\"one\",One\nhttp://127.0.0.1:1/one.ts\n";

/// Each guide and each lineup is read by runs of its own, so one that
/// couldn't be read is still said once others were read after it, until it's
/// read itself, or removed.
#[tokio::test]
async fn a_source_that_could_not_be_read_is_said_until_it_is_read_or_removed() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let runner = s.jobs.clone();
    tokio::spawn(async move { runner.run().await.unwrap() });
    // Why each source of `kind` that couldn't be read couldn't, the latest
    // first; and whether the kind's last run read its own.
    let said = async |kind: &str| {
        let (status, kinds) = call(&s, "/api/v1/jobs/kinds", Some(&sam)).await;
        assert_eq!(status, StatusCode::OK, "{kinds}");
        let kind = kinds["items"].as_array().unwrap().iter().find(|k| k["kind"] == kind).unwrap().clone();
        let failing = kind["failing"].as_array().unwrap_or(&Vec::new()).clone();
        let why: Vec<String> = failing.iter().map(|r| r["error"].as_str().unwrap().to_owned()).collect();
        (why, kind["last_run"]["done"] == 1)
    };
    let cut_off = || "live.guide_cut_off".to_owned();

    let first = s.source("xmltv", integrations::Role::GuideSource, "first.xml", GUIDE).await;
    let second = s.source("xmltv", integrations::Role::GuideSource, "second.xml", GUIDE).await;
    s.holds("first.xml", "<tv><channel id=\"one\">");
    s.read(live::GUIDE, first).await;
    assert_eq!(said(live::GUIDE).await, (vec![cut_off()], false));
    s.read(live::GUIDE, second).await;
    assert_eq!(said(live::GUIDE).await, (vec![cut_off()], true), "still, with another read after it");

    // Both at once, then only the one not read again.
    std::fs::remove_file(s.dir.path().join("second.xml")).unwrap();
    s.read(live::GUIDE, second).await;
    assert_eq!(said(live::GUIDE).await, (vec!["live.not_found".to_owned(), cut_off()], false));
    s.holds("first.xml", GUIDE);
    s.read(live::GUIDE, first).await;
    assert_eq!(said(live::GUIDE).await, (vec!["live.not_found".to_owned()], true));
    s.live.discard_connection(second).await.unwrap();
    assert_eq!(said(live::GUIDE).await, (vec![], true), "gone with it");

    // A lineup is read with runs of its own kind.
    let lineup = s.source("m3u", integrations::Role::LiveProvider, "list.m3u", LINEUP).await;
    std::fs::remove_file(s.dir.path().join("list.m3u")).unwrap();
    s.read(live::REFRESH, lineup).await;
    s.read(live::GUIDE, first).await;
    assert_eq!(said(live::REFRESH).await, (vec!["live.not_found".to_owned()], false));
    assert_eq!(said(live::GUIDE).await, (vec![], true));

    // A kind that isn't of such sources says it by its last run.
    let (_, kinds) = call(&s, "/api/v1/jobs/kinds", Some(&sam)).await;
    let read = kinds["items"].as_array().unwrap().iter().find(|k| k["kind"] == live::REFRESH).unwrap();
    assert_eq!(read["failing"][0]["connection"], lineup.to_string(), "{read}");
    let work = kinds["items"].as_array().unwrap().iter().find(|k| k["kind"] == KIND).unwrap();
    assert!(work.get("failing").is_none(), "{work}");
    s.jobs.stop();
}

/// Which guide or lineup it was, by its connection's name, for as long as
/// there is one.
#[tokio::test]
async fn a_run_that_read_a_source_names_its_connection() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let runner = s.jobs.clone();
    tokio::spawn(async move { runner.run().await.unwrap() });
    let guide = s.source("xmltv", integrations::Role::GuideSource, "antenna.xml", GUIDE).await;
    let lineup = s.source("m3u", integrations::Role::LiveProvider, "cable.m3u", LINEUP).await;
    std::fs::remove_file(s.dir.path().join("antenna.xml")).unwrap();
    s.read(live::GUIDE, guide).await;
    s.read(live::REFRESH, lineup).await;

    let kind = async |kind: &str| {
        let (_, kinds) = call(&s, "/api/v1/jobs/kinds", Some(&sam)).await;
        kinds["items"].as_array().unwrap().iter().find(|k| k["kind"] == kind).unwrap().clone()
    };
    let guides = kind(live::GUIDE).await;
    assert_eq!(guides["failing"][0]["subject"]["connection"], "antenna.xml", "{guides}");
    assert_eq!(guides["last_run"]["subject"]["connection"], "antenna.xml", "{guides}");
    let named = async |kind: &str| {
        let (_, runs) = call(&s, &format!("/api/v1/jobs/runs?kind={kind}"), Some(&sam)).await;
        runs["items"][0]["subject"].clone()
    };
    let only = |name: &str| json!({ "library": null, "path": null, "connection": name });
    assert_eq!(named(live::GUIDE).await, only("antenna.xml"));
    assert_eq!(named(live::REFRESH).await, only("cable.m3u"));

    // Removed since, there's no name to say.
    s.live.discard_connection(guide).await.unwrap();
    s.live.connections().store().delete(guide).await.unwrap();
    assert_eq!(named(live::GUIDE).await, Value::Null);
    s.jobs.stop();
}

/// Tasks' Update now reads every guide, and of the lineups only those that
/// couldn't be read.
#[tokio::test]
async fn refreshing_the_guides_reads_a_lineup_that_failed_too() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let runner = s.jobs.clone();
    tokio::spawn(async move { runner.run().await.unwrap() });
    let guide = s.source("xmltv", integrations::Role::GuideSource, "guide.xml", GUIDE).await;
    let failed = s.source("m3u", integrations::Role::LiveProvider, "failed.m3u", LINEUP).await;
    let fine = s.source("m3u", integrations::Role::LiveProvider, "fine.m3u", LINEUP).await;
    std::fs::remove_file(s.dir.path().join("failed.m3u")).unwrap();
    s.read(live::REFRESH, failed).await;
    s.read(live::REFRESH, fine).await;
    for kind in [live::GUIDE, live::REFRESH] {
        s.jobs.pause(kind, None).await.unwrap();
    }

    assert_eq!(post(&s, "/api/v1/live/guides/refresh", &sam).await.0, StatusCode::ACCEPTED);
    let mut queued: Vec<(String, String)> =
        s.jobs.list(100).await.unwrap().into_iter().map(|j| (j.kind, j.subject)).collect();
    queued.sort();
    assert_eq!(queued, [(live::GUIDE.to_owned(), guide.to_string()), (live::REFRESH.to_owned(), failed.to_string())]);
    s.jobs.stop();
}

/// Trying a run that couldn't read its source again reads that source, and
/// nothing once it's been read since.
#[tokio::test]
async fn a_source_that_could_not_be_read_is_tried_again_from_its_run() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let runner = s.jobs.clone();
    tokio::spawn(async move { runner.run().await.unwrap() });
    let lineup = s.source("m3u", integrations::Role::LiveProvider, "list.m3u", LINEUP).await;
    std::fs::remove_file(s.dir.path().join("list.m3u")).unwrap();
    s.read(live::REFRESH, lineup).await;
    let (_, runs) = call(&s, "/api/v1/jobs/runs?kind=live.refresh", Some(&sam)).await;
    let run = format!("/api/v1/jobs/runs/{}/retry", runs["items"][0]["id"].as_str().unwrap());

    s.jobs.pause(live::REFRESH, None).await.unwrap();
    let (status, said) = post(&s, &run, &sam).await;
    assert_eq!((status, &said), (StatusCode::ACCEPTED, &json!({ "retried": 1, "not_tried": [] })));
    let queued = s.jobs.list(100).await.unwrap();
    assert_eq!(queued.iter().map(|j| j.subject.clone()).collect::<Vec<_>>(), [lineup.to_string()]);

    s.holds("list.m3u", LINEUP);
    s.jobs.resume(live::REFRESH).await.unwrap();
    s.read(live::REFRESH, lineup).await;
    let (_, said) = post(&s, &run, &sam).await;
    assert_eq!(said, json!({ "retried": 0, "not_tried": [{ "reason": "settled", "files": 1 }] }));
    s.jobs.stop();
}

#[tokio::test]
async fn kinds_stats_and_busy_minutes() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    s.jobs.queue(KIND, "a", Class::New, false).await.unwrap();
    s.jobs.queue(KIND, "bad", Class::New, false).await.unwrap();
    run_until(&s, 2).await;

    let (status, kinds) = call(&s, "/api/v1/jobs/kinds", Some(&sam)).await;
    assert_eq!(status, StatusCode::OK, "{kinds}");
    let work = kinds["items"].as_array().unwrap().iter().find(|k| k["kind"] == KIND).unwrap();
    assert_eq!(work["state"], "idle");
    assert!(work["last_run"]["outcome"].is_string());
    // The daily run is what's worth saying; the check every 5 minutes is
    // its own.
    assert!(work["next"].is_string() && work["next_check"].is_string());

    let (_, queue) = call(&s, "/api/v1/jobs", Some(&sam)).await;
    let coming = queue["coming"].as_array().unwrap();
    assert_eq!(coming.len(), 2);
    assert_eq!(coming.iter().filter(|c| c["check"] == true).count(), 1);

    let (status, stats) = call(&s, "/api/v1/jobs/stats?days=3", Some(&sam)).await;
    assert_eq!(status, StatusCode::OK, "{stats}");
    assert_eq!(stats["days"], 3);
    let work = &stats["items"][0];
    assert_eq!(
        (work["runs"].as_u64(), work["failed_runs"].as_u64(), work["done"].as_u64()),
        (Some(2), Some(1), Some(4))
    );
    assert_eq!(work["days"].as_array().unwrap().len(), 3);
    assert_eq!(work["days"][2]["done"], 4, "today");
    assert!(work["nights"].is_null(), "nothing waits for quiet hours");
    for bad in ["/api/v1/jobs/stats?days=0", "/api/v1/jobs/stats?days=31"] {
        assert_eq!(call(&s, bad, Some(&sam)).await.0, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }

    // Something played for 10 minutes, half an hour ago.
    let now = s.now();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 'provider', 1)",
    )
    .bind(Uuid::from_u128(77))
    .execute(&mut *tx)
    .await
    .unwrap();
    let profile: Uuid = sqlx::query_scalar("SELECT id FROM profiles LIMIT 1").fetch_one(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO history (id, profile_id, work_id, device, device_kind, app, started, played, position, duration,
                              ended, updated, method)
         VALUES (?1, ?2, ?3, 'TV', 'jellyfin', 'Swiftfin', ?4, 600000, 600000, 3600000, ?5, ?5, 'direct')",
    )
    .bind(Uuid::from_u128(1))
    .bind(profile)
    .bind(Uuid::from_u128(77))
    .bind(now - 30 * 60_000)
    .bind(now - 20 * 60_000 - 1)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (status, busy) = call(&s, "/api/v1/jobs/busy", Some(&sam)).await;
    assert_eq!(status, StatusCode::OK, "{busy}");
    let hours = busy["half_hours"].as_array().unwrap();
    assert_eq!(hours.len(), 48);
    let playing: u64 = hours.iter().map(|h| h["playing_minutes"].as_u64().unwrap()).sum();
    // Ten minutes, over as many minutes of the clock as they touch.
    assert!((10..=11).contains(&playing), "{playing}");
    let worked: u64 = hours.iter().map(|h| h["busy_minutes"].as_u64().unwrap()).sum();
    assert_eq!(worked, 1, "the runs went within this minute");
}

/// The items a night's row leaves out of its count say so in the run's own
/// list, by the same rule.
#[tokio::test]
async fn a_runs_items_say_which_a_later_run_of_the_night_named_again() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let (done, failed) = (false, true);
    backlog_run(&s, 1, s.now() - 3 * 3_600_000, &[(1, done), (2, done), (3, failed), (4, failed)]).await;
    backlog_run(&s, 2, s.now() - 3_600_000, &[(2, done), (4, done)]).await;

    let items = async |run: u128| -> Vec<(u128, bool)> {
        let (status, body) = call(&s, &format!("/api/v1/jobs/runs/{}/items", Uuid::from_u128(run)), Some(&sam)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let read = |i: &Value| (i["item"].as_str().unwrap().parse::<Uuid>().unwrap().as_u128(), i["again"] == true);
        body["items"].as_array().unwrap().iter().map(read).collect()
    };
    assert_eq!(items(1).await, [(1, false), (2, true), (3, false), (4, true)]);
    assert_eq!(items(2).await, [(2, false), (4, false)]);
}

/// A run's items a page at a time: those done that no later run of the
/// night named again, or those that failed, each once, to the end.
#[tokio::test]
async fn a_runs_items_are_read_a_page_at_a_time() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    films_location(&s, BACKLOG, 0, "/films").await;
    for n in 1..=4 {
        previewed_file(&s, BACKLOG, 100 + n, &format!("{n}.mkv"), Some("unreadable")).await;
    }
    // 1 to 7 made, of which 3 again later; 101 to 105 not, of which 105 is gone.
    let made = (1..=7).map(|n| (n, false));
    let items: Vec<_> = made.chain((101..=105).map(|n| (n, true))).collect();
    backlog_run(&s, 1, s.now() - 3 * 3_600_000, &items).await;
    backlog_run(&s, 2, s.now() - 3_600_000, &[(3, false)]).await;

    let read = async |query: &str| -> (Vec<Vec<u128>>, Vec<Value>) {
        let (mut pages, mut to_try, mut after) = (Vec::new(), Vec::new(), String::new());
        loop {
            let uri = format!("/api/v1/jobs/runs/{}/items?{query}{after}", Uuid::from_u128(1));
            let (status, page) = call(&s, &uri, Some(&sam)).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            let id = |i: &Value| i["item"].as_str().unwrap().parse::<Uuid>().unwrap().as_u128();
            pages.push(page["items"].as_array().unwrap().iter().map(id).collect());
            to_try.push(page["to_try"].clone());
            let Some(next) = page["next"].as_str() else { return (pages, to_try) };
            after = format!("&after={next}");
        }
    };
    let (made, to_try) = read("failed=false&limit=2").await;
    assert_eq!(made, [vec![1, 2], vec![4, 5], vec![6, 7]]);
    assert_eq!(to_try, [json!(4), json!(4), json!(4)], "of the whole run, but the one gone");
    assert_eq!(read("failed=true&limit=4").await.0, [vec![101, 102, 103, 104], vec![105]]);
    assert_eq!(read("limit=200").await.0[0].len(), 12, "all of them, unless asked");

    let bad = async |query: &str| {
        call(&s, &format!("/api/v1/jobs/runs/{}/items?{query}", Uuid::from_u128(1)), Some(&sam)).await.0
    };
    for query in ["limit=0", "limit=201", "after=zz", "failed=perhaps"] {
        assert_eq!(bad(query).await, StatusCode::BAD_REQUEST, "{query}");
    }
}

/// Trying a run's failures again says how many it couldn't try, and why:
/// this server has no transcoder.
#[tokio::test]
async fn trying_a_runs_failures_again_counts_those_it_couldnt_try() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    films_location(&s, BACKLOG, 0, "/films").await;
    previewed_file(&s, BACKLOG, 1, "1.mkv", Some("unreadable")).await;
    previewed_file(&s, BACKLOG, 2, "2.mkv", None).await;
    let off = Uuid::from_u128(20);
    films_location(&s, off, 1, "/more").await;
    previewed_file(&s, off, 3, "3.mkv", Some("unreadable")).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE libraries SET settings = json_set(settings, '$.background.previews', json('false')) WHERE id = ?1",
    )
    .bind(off)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE files SET video_codec = 'h264', duration = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    // 2 was made since, and 4 is gone.
    backlog_run(&s, 101, s.now(), &[(1, true), (2, true), (3, true), (4, true)]).await;

    let uri = format!("/api/v1/jobs/runs/{}/retry", Uuid::from_u128(101));
    let (status, came_of) = read(send(&s, Method::POST, &uri, Some(&sam), None).await).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{came_of}");
    let not_tried = json!([
        { "reason": "settled", "files": 2 },
        { "reason": "no_transcoder", "files": 1 },
        { "reason": "off", "files": 1 },
    ]);
    assert_eq!(came_of, json!({ "retried": 0, "not_tried": not_tried }));
    let (_, run) = call(&s, &format!("/api/v1/jobs/runs/{}/items", Uuid::from_u128(101)), Some(&sam)).await;
    assert_eq!(run["to_try"], 2, "they can still be tried: {run}");
}

/// Failures only leaves out a run whose failures were all made since, and
/// reads on past them: a page has something to show, and there's a next one
/// only if that has too.
#[tokio::test]
async fn failures_only_reads_past_runs_whose_failures_were_made_since() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let (done, failed) = (false, true);
    let hour = 3_600_000;
    // The oldest run's failure stands; those of the five after it, the same night, were made by the last.
    backlog_run(&s, 1, s.now() - 9 * hour, &[(1, failed)]).await;
    for run in 2..=6 {
        backlog_run(&s, run, s.now() - (9 - i64::try_from(run).unwrap()) * hour, &[(run, failed), (50 + run, done)])
            .await;
    }
    backlog_run(&s, 7, s.now() - 2 * hour, &[(2, done), (3, done), (4, done), (5, done), (6, done), (7, failed)]).await;

    let page = async |after: Option<&str>| {
        let after = after.map(|a| format!("&after={a}")).unwrap_or_default();
        let (status, page) = call(&s, &format!("/api/v1/jobs/runs?failures=true&limit=1{after}"), Some(&sam)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let ids = |i: &Value| i["id"].as_str().unwrap().parse::<Uuid>().unwrap().as_u128();
        let runs: Vec<u128> = page["items"].as_array().unwrap().iter().map(ids).collect();
        (runs, page["next"].as_str().map(str::to_owned))
    };
    let (runs, next) = page(None).await;
    assert_eq!(runs, [7]);
    let (runs, next) = page(Some(&next.expect("another failure is listed"))).await;
    assert_eq!((runs, next), (vec![1], None));

    // Everything still has every run.
    let (_, all) = call(&s, "/api/v1/jobs/runs", Some(&sam)).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 7);
    // And as many are counted as are listed.
    let (_, stats) = call(&s, "/api/v1/jobs/stats", Some(&sam)).await;
    assert_eq!(stats["items"][0]["failed_runs"], 2, "{stats}");
}

/// A backlog asked to run now is still the backlog: the failures counted
/// and what each night made say what the list does.
#[tokio::test]
async fn a_backlog_asked_to_run_now_counts_as_its_list_does() {
    let s = server().await;
    let (sam, _) = household(&s).await;
    let (done, failed) = (false, true);
    let hour = 3_600_000;
    let backlog = BACKLOG.to_string();
    // In quiet hours, then asked to run now, twice: 2 is made again, and 4 can't be, twice.
    previews_run(&s, 1, Class::Idle, &backlog, s.now() - 5 * hour, &[(1, done), (2, done)]).await;
    previews_run(&s, 2, Class::Waiting, &backlog, s.now() - 4 * hour, &[(2, done), (3, done), (4, failed)]).await;
    previews_run(&s, 3, Class::Waiting, &backlog, s.now() - 3 * hour, &[(4, failed), (5, done)]).await;
    // A title someone opened isn't the backlog's.
    let opened = format!("{backlog}/{}", Uuid::from_u128(6));
    previews_run(&s, 4, Class::Waiting, &opened, s.now() - 2 * hour, &[(6, done)]).await;

    let (_, page) = call(&s, "/api/v1/jobs/runs?failures=true", Some(&sam)).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1, "{page}");
    let (_, stats) = call(&s, "/api/v1/jobs/stats", Some(&sam)).await;
    let previews = &stats["items"][0];
    assert_eq!(previews["failed_runs"], 1, "as many are counted as are listed: {previews}");

    let (_, page) = call(&s, "/api/v1/jobs/runs", Some(&sam)).await;
    let runs = page["items"].as_array().unwrap();
    let listed = |of: &str, again: &str| -> u64 {
        let runs = runs.iter().filter(|r| r["job"] == backlog.as_str());
        runs.map(|r| r[of].as_u64().unwrap() - r[again].as_u64().unwrap_or(0)).sum()
    };
    let night = &previews["nights"][6];
    assert_eq!((listed("done", "done_again"), listed("failed", "failed_again")), (4, 1), "{page}");
    assert_eq!((night["done"].as_u64(), night["failed"].as_u64()), (Some(4), Some(1)), "{night}");
}
