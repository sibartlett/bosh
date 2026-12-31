//! Recordings against M3U playlists, streams and an XMLTV guide served
//! locally, the clock moved on by hand: programs matched to works, series
//! rules skipping what the library has, conflicts moved to another airing
//! or missed, a feed failing over mid-recording, the import as a copy,
//! keeping, and what each profile sees.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use catalog::{Catalog, EpisodeGuess, FileFacts, Guess, NewLibrary, NewLocation, NewPart};
use context::{Clock, Context, ManualClock, SystemRandom};
use live::recordings::{
    Asker, Keep, NewRule, Priority, RECORDING_ENDED, RULE_EXISTS, RecordTimings, RecordingChange, RecordingState,
    RecordingView, Recordings, RuleChange, RuleKind, RuleReason,
};
use live::tuning::{Timings, Tuning, Watch};
use live::{Filter, Live, ProviderChange, Seeing};
use live_api::ts::fake::{self, SECOND};
use playback::Client;
use uuid::Uuid;

use crate::common::{Home, connect, serve, until, until_it_writes};
use crate::tuning::{viewer, watch};

/// The clock's start: 2027-01-15 08:00 UTC.
const T0: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

#[derive(Default)]
struct Served {
    lists: Mutex<HashMap<String, String>>,
    guide: Mutex<String>,
    failing: Mutex<Vec<String>>,
    /// The second each feed's clock is at when it's connected to, for those
    /// that have one.
    clocks: Mutex<HashMap<String, u64>>,
    asked: Mutex<HashMap<String, usize>>,
}

type Shared = Arc<Served>;

async fn list(State(s): State<Shared>, Path(name): Path<String>) -> String {
    s.lists.lock().unwrap().get(name.trim_end_matches(".m3u")).cloned().unwrap_or_default()
}

async fn guide(State(s): State<Shared>) -> Response {
    ([("content-type", "application/xml")], s.guide.lock().unwrap().clone()).into_response()
}

async fn stream(State(s): State<Shared>, Path(name): Path<String>) -> Response {
    let key = name.trim_end_matches(".ts").to_owned();
    *s.asked.lock().unwrap().entry(key.clone()).or_default() += 1;
    if s.failing.lock().unwrap().contains(&key) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let clock = s.clocks.lock().unwrap().get(&key).copied();
    let body = futures_util::stream::unfold(0u8, move |n| {
        let s = s.clone();
        let key = key.clone();
        async move {
            if s.failing.lock().unwrap().contains(&key) {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            let sent = clock.map_or_else(|| fake::gop(n, 3), |from| fake::timed((from + u64::from(n)) * SECOND));
            Some((Ok::<_, std::io::Error>(bytes::Bytes::from(sent)), n.wrapping_add(1)))
        }
    });
    ([("content-type", "video/mp2t")], Body::from_stream(body)).into_response()
}

struct Setup {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    live: Live,
    tuning: Tuning,
    catalog: Catalog,
    recordings: Recordings,
    served: Shared,
    base: String,
    shows: Uuid,
    movies: Uuid,
    shows_location: Uuid,
}

/// A program in the guide: channel id, minutes from T0, minutes long,
/// title, then XMLTV's other elements.
struct P<'a>(&'a str, i64, i64, &'a str, &'a str);

fn xmltv_time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap().strftime("%Y%m%d%H%M%S +0000").to_string()
}

async fn setup() -> Setup {
    let served = Shared::default();
    *served.guide.lock().unwrap() = "<?xml version=\"1.0\"?><tv></tv>".into();
    let base = serve(|_| {
        Router::new()
            .route("/{name}", get(list))
            .route("/g/guide.xml", get(guide))
            .route("/s/{name}", get(stream))
            .with_state(served.clone())
    })
    .await;
    let clock = Arc::new(ManualClock::at_unix_secs(u64::try_from(T0 / 1000).unwrap()));
    let context = Context::new(clock.clone(), Arc::new(SystemRandom));
    let home = Home::new(
        context.clone(),
        vec![Arc::new(live_m3u::M3u), Arc::new(live_xmltv::Xmltv), Arc::new(sources_local::Local)],
    )
    .await;
    let Home { dir, db, connections } = home;
    let live = Live::new(context.clone(), db.clone(), connections.clone());
    let timings = Timings {
        tune_wait: Duration::from_secs(3),
        first_bytes: Duration::from_secs(3),
        backoff: Duration::from_millis(5),
        attempts: 2,
        sweep_every: Duration::from_secs(3600),
        retry_every: Duration::from_secs(3600),
        ..Timings::default()
    };
    let tuning = Tuning::new(live.clone(), dir.path().join("cache/live"), None, timings);
    let catalog = Catalog::new(context.clone(), db.clone());
    let recordings = Recordings::new(
        tuning.clone(),
        catalog.clone(),
        None,
        None,
        dir.path().join("recordings"),
        RecordTimings { poll: Duration::from_millis(10), ..RecordTimings::default() },
    );
    let local = sources_local::this_computer(&connections).await.unwrap();
    let library = |name: &str, kind: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        NewLibrary {
            name: name.into(),
            kind: kind.into(),
            language: "en".into(),
            country: "GB".into(),
            locations: vec![NewLocation { connection: local, root: root.to_string_lossy().into_owned() }],
        }
    };
    let shows = catalog.add_library(library("Shows", "shows")).await.unwrap();
    let movies = catalog.add_library(library("Movies", "movies")).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (n, role) in [(1u128, 1), (2, 3), (3, 3)] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(Uuid::from_u128(n))
            .bind(format!("a{n}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, 0)")
            .bind(Uuid::from_u128(100 + n))
            .bind(Uuid::from_u128(n))
            .bind(format!("p{n}"))
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    Setup {
        shows_location: shows.locations[0].id,
        shows: shows.library.id,
        movies: movies.library.id,
        dir,
        clock,
        db,
        live,
        tuning,
        catalog,
        recordings,
        served,
        base,
    }
}

/// The owner (an administrator) and two members.
fn owner() -> Asker {
    Asker { profile: Uuid::from_u128(101), admin: true }
}
fn sam() -> Asker {
    Asker { profile: Uuid::from_u128(102), admin: false }
}
fn kim() -> Asker {
    Asker { profile: Uuid::from_u128(103), admin: false }
}

impl Setup {
    /// A provider serving `entries` (name, guide id), its feeds' addresses
    /// named after its name and theirs, with the guide.
    async fn provider(&self, name: &str, entries: &[(&str, &str)], limit: i64) -> Uuid {
        let mut text = format!("#EXTM3U url-tvg=\"{}/g/guide.xml\"\n", self.base);
        for (feed, id) in entries {
            let key: String = format!("{name}{feed}").chars().filter(char::is_ascii_alphanumeric).collect();
            let _ = writeln!(text, "#EXTINF:-1 tvg-id=\"{id}\" group-title=\"All\",{feed}\n{}/s/{key}.ts", self.base);
        }
        self.served.lists.lock().unwrap().insert(name.into(), text);
        let id = connect(&self.live, "m3u", name, &format!("{}/{name}.m3u", self.base)).await;
        self.live.adopt().await.unwrap();
        self.live.refresh(id).await.unwrap();
        let change = ProviderChange { connection_limit: Some(limit), reserve: Some(0), ..Default::default() };
        self.live.change_provider(id, change).await.unwrap();
        id
    }

    /// Serves `programs` as the guide and reads every guide again.
    async fn guide(&self, programs: &[P<'_>]) {
        let mut xml = String::from("<?xml version=\"1.0\"?><tv>");
        let mut channels: Vec<&str> = programs.iter().map(|p| p.0).collect();
        channels.sort_unstable();
        channels.dedup();
        for c in channels {
            let _ = write!(xml, "<channel id=\"{c}\"><display-name>{c}</display-name></channel>");
        }
        for p in programs {
            let _ = write!(
                xml,
                "<programme start=\"{}\" stop=\"{}\" channel=\"{}\"><title>{}</title>{}</programme>",
                xmltv_time(T0 + p.1 * MINUTE),
                xmltv_time(T0 + (p.1 + p.2) * MINUTE),
                p.0,
                p.3,
                p.4
            );
        }
        xml.push_str("</tv>");
        *self.served.guide.lock().unwrap() = xml;
        for guide in self.live.all_guides().await.unwrap() {
            // The first refresh after it opened reads the copy it opened
            // with; the next fetches it.
            self.live.refresh_guide(guide).await.unwrap();
            self.live.refresh_guide(guide).await.unwrap();
        }
    }

    async fn channel(&self, name: &str) -> Uuid {
        let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
        let page = self.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no channel {name}")).id
    }

    fn rule(kind: RuleKind, channel: Uuid, at: i64, library: Uuid) -> NewRule {
        NewRule {
            kind,
            channel,
            start: T0 + at * MINUTE,
            library,
            only_this_channel: false,
            padding_before: None,
            padding_after: None,
            keep: None,
            keep_latest: None,
            priority: None,
        }
    }

    async fn execute(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn schedule(&self, asker: &Asker) -> Vec<RecordingView> {
        self.recordings.schedule_of(asker, T0 - 600 * MINUTE, T0 + 7 * 1440 * MINUTE).await.unwrap()
    }

    /// An episode in the shows library, as a scan would add it.
    async fn have_episode(&self, show: &str, season: i64, episode: i64) -> Uuid {
        let path = format!("{show}/Season {season:02}/{show} - S{season:02}E{episode:02}.mkv");
        let guess = Guess {
            kind: "episode",
            title: show.into(),
            year: None,
            ids: Vec::new(),
            edition: None,
            episode: Some(EpisodeGuess {
                season: Some(season),
                numbers: vec![episode],
                absolute: false,
                date: None,
                title: None,
                show_folder: show.into(),
                folder: show.into(),
            }),
        };
        let facts = FileFacts { path, size: 1, modified: None, version: None, fingerprint: None };
        self.catalog.add_copy(self.shows_location, vec![NewPart { file: facts, position: 1 }], &guess).await.unwrap()
    }

    /// Moves the clock to `minutes` from T0 and looks recordings over.
    async fn at(&self, minutes: i64) {
        let now = i64::try_from(self.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()).unwrap();
        let to = T0 + minutes * MINUTE;
        if to > now {
            self.clock.advance(Duration::from_millis(u64::try_from(to - now).unwrap()));
        }
        self.recordings.tick().await.unwrap();
    }

    async fn state_of(&self, id: Uuid) -> RecordingState {
        let state: String = sqlx::query_scalar("SELECT state FROM live_recordings WHERE id = ?1")
            .bind(id)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        match state.as_str() {
            "scheduled" => RecordingState::Scheduled,
            "conflict" => RecordingState::Conflict,
            "recording" => RecordingState::Recording,
            "recorded" => RecordingState::Recorded,
            "missed" => RecordingState::Missed,
            "failed" => RecordingState::Failed,
            "canceled" => RecordingState::Canceled,
            _ => RecordingState::Deleted,
        }
    }

    /// Waits until no recording is under way, its stop finished.
    async fn until_stopped(&self) {
        for _ in 0..300 {
            if self.recordings.under_way() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("still under way");
    }

    async fn until_state(&self, id: Uuid, state: RecordingState) {
        for _ in 0..300 {
            if self.state_of(id).await == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never {state:?}, still {:?}", self.state_of(id).await);
    }

    /// Waits until channel `id` is offline: every feed of it didn't play.
    async fn until_offline(&self, id: Uuid) {
        for _ in 0..300 {
            let offline: i64 = sqlx::query_scalar("SELECT offline FROM live_channels WHERE id = ?1")
                .bind(id)
                .fetch_one(self.db.read())
                .await
                .unwrap();
            if offline == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never offline");
    }

    /// The bytes recording `id`, under way, has written so far.
    fn written(&self, id: Uuid) -> u64 {
        let file = self.dir.path().join("recordings/.partial").join(format!("{id}.ts"));
        std::fs::metadata(file).map_or(0, |file| file.len())
    }

    /// Waits until recording `id` has written more than `bytes`. The feed is
    /// a server's: how long its first bytes take isn't known.
    async fn until_written(&self, id: Uuid, bytes: u64) {
        until(&format!("wrote more than {bytes} bytes"), || self.written(id) > bytes).await;
    }

    /// Ends the feed `key`, the only one recording, and waits until its
    /// tuner gives up on it.
    async fn feed_fails(&self, key: &str) {
        self.served.failing.lock().unwrap().push(key.into());
        until("its tuner stopped", || self.tuning.tuners() == 0).await;
    }

    /// Moves the clock on from `minutes`, a minute at a time (8 at most),
    /// until the feed `key` is asked for again: a recording tries again a
    /// minute after it learns its feed failed, which may be after the clock
    /// first moved.
    async fn until_tried_again(&self, key: &str, minutes: i64) {
        let before = self.asked(key);
        for minute in minutes..minutes + 8 {
            self.at(minute).await;
            for _ in 0..50 {
                if self.asked(key) > before {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        panic!("never tried again");
    }

    fn asked(&self, key: &str) -> usize {
        self.served.asked.lock().unwrap().get(key).copied().unwrap_or(0)
    }

    /// Records the scheduled recording `id` through: its start, a while
    /// of bytes, its end.
    async fn record_through(&self, id: Uuid) {
        let (start, stop): (i64, i64) = sqlx::query_as("SELECT start, stop FROM live_recordings WHERE id = ?1")
            .bind(id)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        self.at((start - T0) / MINUTE).await;
        self.until_written(id, 0).await;
        self.at((stop - T0) / MINUTE).await;
        self.until_state(id, RecordingState::Recorded).await;
    }
}

/// What `changes` has told of libraries: those that got a folder, and those
/// whose titles got or lost a copy, each time. A recording's are all told
/// once it has [stopped](Setup::until_stopped), not once it's written.
fn libraries_told(changes: &mut tokio::sync::broadcast::Receiver<RecordingChange>) -> (Vec<Uuid>, Vec<Vec<Uuid>>) {
    let (mut folders, mut copies) = (Vec::new(), Vec::new());
    while let Ok(change) = changes.try_recv() {
        match change {
            RecordingChange::Folder { library } => folders.push(library),
            RecordingChange::Copies { libraries } => copies.push(libraries),
            RecordingChange::Changed { .. } | RecordingChange::Schedule { .. } => {}
        }
    }
    (folders, copies)
}

/// Waits until `changes` tells of recording `id` reaching `state`.
async fn until_told(changes: &mut tokio::sync::broadcast::Receiver<RecordingChange>, id: Uuid, state: RecordingState) {
    let told = async {
        loop {
            match changes.recv().await {
                Ok(RecordingChange::Changed { recording, state: now, .. }) if recording == id && now == state => return,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => panic!("the changes ended"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), told)
        .await
        .unwrap_or_else(|_| panic!("never told {id} is {state:?}"));
}

const EPISODE: &str = "<episode-num system=\"xmltv_ns\">0.1.</episode-num>";

#[tokio::test]
async fn programs_are_matched_to_works_and_unmatched_ones_get_one_when_wanted() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    let episode = s.have_episode("Doctor Who", 1, 2).await;
    s.guide(&[
        P("one.uk", 0, 60, "Doctor Who", EPISODE),
        P("one.uk", 60, 60, "Unknown Show", "<sub-title>Pilot</sub-title>"),
        P("one.uk", 120, 60, "Film Night", "<category>Feature Film</category>"),
    ])
    .await;
    let one = s.channel("One").await;
    let seeing = Seeing { profile: Uuid::from_u128(101), groups: None };
    let page = s.live.guide_for(&seeing, &Filter::default(), None, 10, T0, T0 + 180 * MINUTE).await.unwrap();
    let programs = &page.rows[0].programs;
    assert_eq!(programs[0].work, Some(episode), "S01E02 is the library's episode");
    assert_eq!(programs[1].work, None, "nothing in the catalog is the other");
    assert!(!programs[0].movie && !programs[1].movie, "episodes aren't movies");
    assert!(programs[2].movie, "a feature film is a movie, as its rules count one");

    // Wanted, the unmatched program becomes a work of its own, with the
    // guide's title.
    let rule = s.recordings.add_rule(&owner(), Setup::rule(RuleKind::Program, one, 60, s.shows)).await.unwrap();
    let planned = s.schedule(&owner()).await;
    assert_eq!(planned.len(), 1);
    let work = planned[0].work.expect("a work made for it");
    let title: String =
        sqlx::query_scalar("SELECT title FROM works WHERE id = ?1").bind(work).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(title, "Pilot");
    let want: (String, String) = sqlx::query_as("SELECT state, reason FROM wants WHERE rule_id = ?1")
        .bind(rule.id)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(want, ("wanted".into(), "recording".into()));
}

#[tokio::test]
async fn a_series_rule_records_each_episode_once_and_skips_those_in_the_library() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.have_episode("Doctor Who", 1, 1).await;
    let ep = |n: u32| format!("<episode-num system=\"xmltv_ns\">0.{}.</episode-num>", n - 1);
    let (e1, e2, e3) = (ep(1), ep(2), ep(3));
    s.guide(&[
        P("one.uk", 60, 60, "Doctor Who", &e1),
        P("one.uk", 120, 60, "Doctor Who", &e2),
        P("one.uk", 600, 60, "Doctor Who", &e2),
        P("one.uk", 700, 60, "Doctor Who", &format!("{e3}<new/>")),
        P("one.uk", 800, 60, "Something Else", ""),
    ])
    .await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 120, s.shows)).await.unwrap();
    let planned = s.schedule(&sam()).await;
    let got: Vec<(Option<i64>, i64)> = planned.iter().map(|r| (r.episode, (r.program_start - T0) / MINUTE)).collect();
    assert_eq!(got, vec![(Some(2), 120), (Some(3), 700)], "not S01E01, which the library has; S01E02 once");

    // New episodes only: just the one the guide marks new.
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::New, one, 700, s.shows)).await.unwrap();
    let kims = s.schedule(&kim()).await;
    assert_eq!(kims.iter().map(|r| r.episode).collect::<Vec<_>>(), vec![Some(3)]);
    // Two rules want S01E03: one records it for both.
    assert!(
        kims[0].shares.is_none() || planned.iter().all(|p| Some(p.id) != kims[0].shares),
        "Sam's isn't named to Kim"
    );
}

#[tokio::test]
async fn priority_preview_respects_privacy_and_does_not_change_the_schedule() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Kids", "kids.uk")], 1).await;
    s.guide(&[P("news.uk", 60, 60, "Big Match", ""), P("kids.uk", 75, 30, "Cartoon", "")]).await;
    let news = s.channel("News").await;
    let kids = s.channel("Kids").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 60, s.shows)).await.unwrap();
    let rule = s.recordings.add_rule(&kim(), Setup::rule(RuleKind::Program, kids, 75, s.shows)).await.unwrap();
    let before = s.schedule(&owner()).await;
    let id = before.iter().find(|r| r.rule == Some(rule.id)).unwrap().id;
    let admin = s.recordings.recording_detail(&owner(), id).await.unwrap().priority_preview.unwrap();
    assert!(admin.records);
    assert_eq!(admin.displaced, ["Big Match"]);
    let member = s.recordings.recording_detail(&kim(), id).await.unwrap().priority_preview.unwrap();
    assert!(member.records && member.displaced.is_empty());
    assert_eq!(member.anonymous, 1);
    assert_eq!(s.schedule(&owner()).await, before);
    s.recordings
        .change_rule(&kim(), rule.id, RuleChange { priority: Some(member.priority), ..RuleChange::default() })
        .await
        .unwrap();
    assert_eq!(s.schedule(&sam()).await[0].state, RecordingState::Conflict);
    assert_eq!(s.schedule(&kim()).await[0].state, RecordingState::Scheduled);
}

#[tokio::test]
async fn conflicts_go_by_priority_move_to_another_airing_or_are_missed() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Films", "films.uk"), ("Kids", "kids.uk")], 1).await;
    s.guide(&[
        P("news.uk", 60, 60, "Big Match", ""),
        P("films.uk", 90, 60, "Drama", "<sub-title>Part One</sub-title>"),
        P("films.uk", 400, 60, "Drama", "<sub-title>Part One</sub-title>"),
        P("kids.uk", 60, 30, "Cartoon", "<sub-title>Only Once</sub-title>"),
    ])
    .await;
    let (news, films, kids) = (s.channel("News").await, s.channel("Films").await, s.channel("Kids").await);
    let mut high = Setup::rule(RuleKind::Program, news, 60, s.shows);
    high.priority = Some(Priority::High);
    let big = s.recordings.add_rule(&owner(), high).await.unwrap();
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, films, 90, s.shows)).await.unwrap();
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::Program, kids, 60, s.shows)).await.unwrap();

    let all = s.schedule(&owner()).await;
    let by_title = |t: &str| all.iter().find(|r| r.title == t).unwrap().clone();
    assert_eq!(by_title("Big Match").state, RecordingState::Scheduled);
    let drama = by_title("Drama");
    assert_eq!((drama.state, (drama.program_start - T0) / MINUTE), (RecordingState::Scheduled, 400), "moved");
    assert_eq!(drama.moved_from, Some(T0 + 90 * MINUTE));
    let cartoon = by_title("Cartoon");
    assert_eq!(cartoon.state, RecordingState::Conflict);
    assert_eq!(cartoon.reason.as_deref(), Some("conflict"));
    assert_eq!(cartoon.conflicts[0].recording, Some(by_title("Big Match").id), "an administrator sees which");

    let shortage = cartoon.shortage.as_ref().unwrap();
    assert_eq!((shortage.at, shortage.required, shortage.available), (T0 + 60 * MINUTE, 2, 1));
    assert!(cartoon.priority_preview.is_none());
    let detail = s.recordings.recording_detail(&kim(), cartoon.id).await.unwrap();
    let preview = detail.priority_preview.unwrap();
    assert_eq!(preview.priority, Priority::High);
    assert!(!preview.records, "the earlier rule wins the tie");
    assert!(preview.displaced.is_empty());
    assert!(s.recordings.recording_detail(&sam(), cartoon.id).await.is_err());

    // Kim sees "another recording", not the owner's.
    let kims = s.schedule(&kim()).await;
    assert_eq!(kims.len(), 1);
    assert_eq!(kims[0].conflicts.len(), 1);
    assert_eq!((kims[0].conflicts[0].recording, kims[0].conflicts[0].title.as_deref()), (None, None));
    assert!(!kims[0].conflicts[0].yours);

    // Lowering the owner's priority hands Kim the connection: on a tie,
    // the one that starts first keeps it, and both start at once, so the
    // earlier rule wins; at lowest it's Kim's.
    let change = RuleChange { priority: Some(Priority::Lowest), ..RuleChange::default() };
    s.recordings.change_rule(&owner(), big.id, change).await.unwrap();
    let all = s.schedule(&owner()).await;
    let state_of = |t: &str| all.iter().find(|r| r.title == t).unwrap().state;
    assert_eq!(state_of("Cartoon"), RecordingState::Scheduled);
    assert_eq!(state_of("Big Match"), RecordingState::Conflict);

    // Its airing passes without it: missed, with the reason, and its want.
    let big_id = all.iter().find(|r| r.title == "Big Match").unwrap().id;
    s.at(130).await;
    assert_eq!(s.state_of(big_id).await, RecordingState::Missed);
    let listed = s.recordings.recordings(&owner()).await.unwrap();
    let missed = listed.iter().find(|r| r.id == big_id).unwrap();
    assert_eq!(missed.reason.as_deref(), Some("conflict"));
    let want: String = sqlx::query_scalar("SELECT state FROM wants WHERE rule_id = ?1")
        .bind(big.id)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(want, "missed");
    s.recordings.pause_all().await;
}

#[tokio::test]
async fn a_recording_fails_over_mid_way_and_is_imported_as_a_copy() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.provider("b", &[("News", "news.uk")], 1).await;
    s.guide(&[P("news.uk", 10, 30, "Evening News", "<category>News</category>")]).await;
    let news = s.channel("News").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    let generations = || [owner(), sam(), kim()].map(|asker| s.recordings.generation(&asker).seen);
    let [owners, sams, kims] = generations();
    let all = s.recordings.generation(&owner()).all;
    let mut changes = s.recordings.changes();

    s.at(10).await;
    s.until_written(id, 0).await;
    assert!(s.asked("aNews") > 0, "the first provider's feed first");
    // Its feed fails: the tuner moves to the other provider's.
    s.served.failing.lock().unwrap().push("aNews".into());
    for _ in 0..200 {
        if s.asked("bNews") > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(s.asked("bNews") > 0, "failed over");
    s.until_written(id, s.written(id)).await;
    s.at(40).await;
    s.until_state(id, RecordingState::Recorded).await;

    // The recordings' folder is one of the library's now, with a title in it.
    s.until_stopped().await;
    assert_eq!(libraries_told(&mut changes), (vec![s.shows], vec![vec![s.shows]]));

    let done = s.recordings.recording(&sam(), id).await.unwrap();
    assert!(!done.incomplete, "the tuner wrote on without a gap");
    assert!(done.size.unwrap() > 0);
    let copy = done.copy.unwrap();
    let (origin, work): (String, Uuid) = sqlx::query_as("SELECT origin, work_id FROM copies WHERE id = ?1")
        .bind(copy)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(origin, "recorded");
    assert_eq!(Some(work), done.work);
    let path: String = sqlx::query_scalar(
        "SELECT l.root || '/' || f.path FROM copy_parts p JOIN files f ON f.id = p.file_id
         JOIN locations l ON l.id = f.location_id WHERE p.copy_id = ?1",
    )
    .bind(copy)
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert!(path.starts_with(&s.dir.path().join("recordings").to_string_lossy().into_owned()), "{path}");
    assert!(path.ends_with(".ts"), "{path}");
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
    let want: String = sqlx::query_scalar("SELECT state FROM wants WHERE work_id = ?1")
        .bind(work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(want, "met");
    assert!(s.catalog.has_copy_in(work, s.shows).await.unwrap());
    // Recorded: the lists of finished recordings Sam and an administrator
    // read are out of date, Kim's not. They're told just after the state is
    // written, so wait for it.
    for _ in 0..200 {
        let [o, s_, _] = generations();
        if o > owners && s_ > sams && s.recordings.works_changed_after(all).is_some_and(|w| !w.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let [owners_now, sams_now, kims_now] = generations();
    assert!(owners_now > owners && sams_now > sams, "moved on for those who see it");
    assert_eq!(kims_now, kims, "another member's stays");
    // Its work is told, for lists that hold it whoever's they are.
    assert_eq!(s.recordings.works_changed_after(all), Some(vec![work]));
    assert_eq!(s.recordings.works_changed_after(s.recordings.generation(&owner()).all), Some(Vec::new()));

    // Deleting it takes its file and copy, and it isn't recorded again.
    let all = s.recordings.generation(&owner()).all;
    s.recordings.remove_recording(&sam(), id).await.unwrap();
    assert_eq!(s.recordings.works_changed_after(all), Some(vec![work]), "its work told");
    assert!(std::fs::metadata(&path).is_err());
    assert!(!s.catalog.has_copy_in(work, s.shows).await.unwrap());
    assert!(s.recordings.recording(&sam(), id).await.is_err());
    let [owners_then, sams_then, kims_then] = generations();
    assert!(owners_then > owners_now && sams_then > sams_now, "deleted: moved on again");
    assert_eq!(kims_then, kims);
}

#[tokio::test]
async fn a_recording_under_way_goes_on_as_who_watches_its_channel_is_signed_out() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Kids", "kids.uk")], 1).await;
    s.guide(&[P("news.uk", 10, 30, "Evening News", "<category>News</category>")]).await;
    let news = s.channel("News").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    s.at(10).await;
    s.until_written(id, 0).await;
    // Sam watches it too, on two devices.
    let [signed_out, stays] = [71, 72].map(Uuid::from_u128);
    for (device, sign_in) in [(1, signed_out), (2, stays)] {
        let client = Client { sign_in: Some(sign_in), ..Client::default() };
        let watch = Watch { client, ..watch(&viewer(2, false, "Sam"), news, device) };
        s.tuning.watch(watch).await.unwrap();
    }
    assert_eq!(s.tuning.sign_ins(), HashSet::from([signed_out, stays]));
    for (over, left) in [(signed_out, HashSet::from([stays])), (stays, HashSet::new())] {
        assert_eq!(s.tuning.end_signed_out(&HashSet::from([over])), 1);
        assert_eq!(s.tuning.sign_ins(), left);
        // Written on, by the one tuner.
        s.until_written(id, s.written(id)).await;
    }
    assert_eq!(s.asked("aNews"), 1);
    s.at(40).await;
    s.until_state(id, RecordingState::Recorded).await;
    assert!(!s.recordings.recording(&sam(), id).await.unwrap().incomplete);
}

#[tokio::test]
async fn a_recording_whose_every_feed_fails_tries_again_and_is_marked_incomplete() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.guide(&[P("news.uk", 10, 30, "Evening News", "<category>News</category>")]).await;
    let news = s.channel("News").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    s.at(10).await;
    s.until_written(id, 0).await;
    s.feed_fails("aNews").await;
    // A minute on, it tries again, and the feed plays once more.
    s.served.failing.lock().unwrap().clear();
    s.until_tried_again("aNews", 12).await;
    s.until_written(id, s.written(id)).await;
    s.at(40).await;
    s.until_state(id, RecordingState::Recorded).await;
    assert!(s.recordings.recording(&sam(), id).await.unwrap().incomplete);
}

#[tokio::test]
async fn a_recordings_times_run_on_whatever_its_feeds_clock_does() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.guide(&[P("news.uk", 10, 30, "Evening News", "<category>News</category>")]).await;
    let news = s.channel("News").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    let clock = |at: u64| s.served.clocks.lock().unwrap().insert("aNews".into(), at);
    clock(50_000);
    s.at(10).await;
    s.until_written(id, 4_000).await;
    // Its only feed fails, and when it's back its clock has started again.
    s.feed_fails("aNews").await;
    clock(3);
    s.served.failing.lock().unwrap().clear();
    let written = s.written(id);
    s.until_tried_again("aNews", 12).await;
    s.until_written(id, written + 4_000).await;
    // The server stops, and takes it up again on another clock.
    s.recordings.pause_all().await;
    s.feed_fails("aNews").await;
    clock(80_000);
    s.served.failing.lock().unwrap().clear();
    let written = s.written(id);
    s.at(25).await;
    s.until_written(id, written + 4_000).await;
    s.at(40).await;
    s.until_state(id, RecordingState::Recorded).await;
    s.until_stopped().await;

    let files = walk(&s.dir.path().join("recordings"));
    let [file] = &files[..] else { panic!("{files:?}") };
    let steps = fake::steps(&std::fs::read(file).unwrap());
    assert!(steps.len() > 12, "{steps:?}");
    // Each time it's another tuner's stream, which starts a frame on.
    let (seconds, joins): (Vec<i64>, Vec<i64>) = steps.iter().partition(|step| **step == SECOND as i64);
    assert_eq!((seconds.len() + 2, joins), (steps.len(), vec![SECOND as i64 / 25; 2]));
}

#[tokio::test]
async fn a_rule_keeps_its_latest_or_what_its_profile_has_not_watched() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 1).await;
    let ep = |n: u32| format!("<episode-num system=\"xmltv_ns\">0.{}.</episode-num>", n - 1);
    let (e1, e2, e3) = (ep(1), ep(2), ep(3));
    s.guide(&[P("one.uk", 10, 10, "Quiz", &e1), P("one.uk", 30, 10, "Quiz", &e2), P("one.uk", 50, 10, "Quiz", &e3)])
        .await;
    let one = s.channel("One").await;
    let mut rule = Setup::rule(RuleKind::Series, one, 10, s.shows);
    rule.keep = Some(Keep::Latest);
    rule.keep_latest = Some(2);
    let rule = s.recordings.add_rule(&sam(), rule).await.unwrap();
    let planned: Vec<Uuid> = s.schedule(&sam()).await.iter().map(|r| r.id).collect();
    assert_eq!(planned.len(), 3);
    // Keeping runs once a recording's import is written, so its deletes
    // are waited for as they're told.
    let (mut changes, mut told) = (s.recordings.changes(), s.recordings.changes());
    for &id in &planned {
        s.record_through(id).await;
    }
    // The first went once the third came.
    until_told(&mut changes, planned[0], RecordingState::Deleted).await;
    s.until_stopped().await;
    let (folders, copies) = libraries_told(&mut told);
    assert_eq!(folders, [s.shows], "the first added the folder, for all three");
    assert_eq!(copies, vec![vec![s.shows]; 4], "three came, and one went");
    assert_eq!(s.state_of(planned[0]).await, RecordingState::Deleted);
    assert_eq!(s.state_of(planned[1]).await, RecordingState::Recorded);
    let kept = s.recordings.recordings(&sam()).await.unwrap();
    assert_eq!(kept.iter().filter(|r| r.state == RecordingState::Recorded).count(), 2);

    // Until watched: Sam watches the second, and it goes.
    let change = RuleChange { keep: Some(Keep::Watched), ..RuleChange::default() };
    s.recordings.change_rule(&sam(), rule.id, change).await.unwrap();
    let work = s.recordings.recording(&sam(), planned[1]).await.unwrap().work.unwrap();
    s.catalog.mark_watched(sam().profile, work, catalog::Mark::Watched).await.unwrap();
    s.at(70).await;
    s.at(80).await;
    s.clock.advance(Duration::from_secs(600));
    s.recordings.tick().await.unwrap();
    assert_eq!(s.state_of(planned[1]).await, RecordingState::Deleted);
    assert_eq!(s.state_of(planned[2]).await, RecordingState::Recorded);
}

/// The match of a recorded copy, chosen by hand, can move it to another work
/// than the one it was recorded as.
#[tokio::test]
async fn a_deleted_recording_is_told_to_the_library_its_copy_was_in() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 1).await;
    s.guide(&[P("one.uk", 10, 10, "Quiz", ""), P("one.uk", 30, 10, "Harbor", "")]).await;
    let one = s.channel("One").await;
    for start in [10, 30] {
        s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, start, s.shows)).await.unwrap();
    }
    let planned: Vec<Uuid> = s.schedule(&sam()).await.iter().map(|r| r.id).collect();
    s.record_through(planned[0]).await;
    // Harbor isn't in a library yet.
    let harbor = s.recordings.recording(&sam(), planned[1]).await.unwrap().work.unwrap();
    assert!(!s.catalog.has_copy_in(harbor, s.shows).await.unwrap());
    s.execute(
        "UPDATE live_recordings SET work_id = (SELECT work_id FROM live_recordings WHERE title = 'Harbor') WHERE title = 'Quiz'",
    )
    .await;
    assert_eq!(s.recordings.recording(&sam(), planned[0]).await.unwrap().work, Some(harbor));
    s.until_stopped().await;
    let mut changes = s.recordings.changes();
    s.recordings.remove_recording(&sam(), planned[0]).await.unwrap();
    assert_eq!(libraries_told(&mut changes), (vec![], vec![vec![s.shows]]));
}

/// A rule told to keep fewer is changed, though what goes can't yet: it
/// goes at a later round.
#[tokio::test]
async fn what_a_changed_rule_no_longer_keeps_goes_later_where_it_cant_now() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 1).await;
    let ep = |n: u32| format!("<episode-num system=\"xmltv_ns\">0.{}.</episode-num>", n - 1);
    let (e1, e2) = (ep(1), ep(2));
    s.guide(&[P("one.uk", 10, 10, "Quiz", &e1), P("one.uk", 30, 10, "Quiz", &e2)]).await;
    let one = s.channel("One").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    let planned: Vec<Uuid> = s.schedule(&sam()).await.iter().map(|r| r.id).collect();
    for &id in &planned {
        s.record_through(id).await;
    }
    s.execute(
        "CREATE TRIGGER refuse_deleting BEFORE UPDATE OF state ON live_recordings WHEN new.state = 'deleted'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    let change = RuleChange { keep: Some(Keep::Latest), keep_latest: Some(1), ..RuleChange::default() };
    let changed = s.recordings.change_rule(&sam(), rule.id, change).await.unwrap();
    assert_eq!((changed.keep, changed.keep_latest), (Keep::Latest, Some(1)));
    assert_eq!(s.state_of(planned[0]).await, RecordingState::Recorded, "refused");
    s.clock.advance(Duration::from_secs(600));
    s.recordings.tick().await.expect("the round goes on");
    s.execute("DROP TRIGGER refuse_deleting").await;
    s.clock.advance(Duration::from_secs(600));
    s.recordings.tick().await.unwrap();
    assert_eq!(s.state_of(planned[0]).await, RecordingState::Deleted);
    assert_eq!(s.state_of(planned[1]).await, RecordingState::Recorded);
}

#[tokio::test]
async fn members_see_and_change_only_their_own_rules_and_recordings() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 60, 60, "Film Night", "<category>Movie</category><date>1995</date>")]).await;
    let one = s.channel("One").await;
    // A movie goes into a movies library, not a shows one.
    let wrong = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 60, s.shows)).await;
    assert!(matches!(wrong, Err(live::LiveError::Invalid { field: "library", .. })));
    let series = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 60, s.movies)).await;
    assert!(matches!(series, Err(live::LiveError::Invalid { field: "kind", .. })));
    let sams = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 60, s.movies)).await.unwrap();

    assert_eq!(s.recordings.rules(&sam()).await.unwrap().len(), 1);
    assert!(s.recordings.rules(&kim()).await.unwrap().is_empty(), "Kim sees none of Sam's");
    assert_eq!(s.recordings.rules(&owner()).await.unwrap().len(), 1, "an administrator sees everyone's");
    assert!(s.schedule(&kim()).await.is_empty());
    assert_eq!(s.schedule(&owner()).await.len(), 1);
    let id = s.schedule(&sam()).await[0].id;
    assert!(matches!(s.recordings.recording(&kim(), id).await, Err(live::LiveError::NotFound(_))));
    assert!(matches!(s.recordings.remove_recording(&kim(), id).await, Err(live::LiveError::NotFound(_))));
    assert!(matches!(s.recordings.remove_rule(&kim(), sams.id).await, Err(live::LiveError::NotFound(_))));
    let change = RuleChange { priority: Some(Priority::High), ..RuleChange::default() };
    assert!(s.recordings.change_rule(&kim(), sams.id, change.clone()).await.is_err());
    assert_eq!(s.recordings.change_rule(&owner(), sams.id, change).await.unwrap().priority, Priority::High);

    // Taking it off the schedule keeps it off; removing the rule takes the
    // rest.
    s.recordings.remove_recording(&sam(), id).await.unwrap();
    assert!(s.schedule(&sam()).await.is_empty());
    s.recordings.remove_rule(&sam(), sams.id).await.unwrap();
    assert!(s.recordings.rules(&owner()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_skipped_or_stopped_recording_is_put_back_until_its_program_ends() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 60, 60, "Film Night", "<category>Movie</category><date>1995</date>")]).await;
    let one = s.channel("One").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 60, s.movies)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    let not_skipped = |r: Result<Option<RecordingView>, live::LiveError>| {
        matches!(r, Err(live::LiveError::Invalid { field: "id", why: "liveTv.invalid.notSkipped" }))
    };

    // Still scheduled, there's nothing to put back.
    assert!(not_skipped(s.recordings.restore_recording(&sam(), id).await));

    // Skipped, then put back: on the schedule again, the skip forgotten.
    s.recordings.remove_recording(&sam(), id).await.unwrap();
    assert!(s.schedule(&sam()).await.is_empty());
    let kims = s.recordings.restore_recording(&kim(), id).await;
    assert!(matches!(kims, Err(live::LiveError::NotFound(_))), "not Kim's to put back");
    let mut changes = s.recordings.changes();
    let back = s.recordings.restore_recording(&sam(), id).await.unwrap().expect("put back");
    assert_eq!(
        (back.state, back.rule, back.program_start),
        (RecordingState::Scheduled, Some(rule.id), T0 + 60 * MINUTE)
    );
    assert_eq!(s.schedule(&sam()).await.iter().map(|r| r.id).collect::<Vec<_>>(), [back.id]);
    assert!(matches!(s.recordings.recording(&sam(), id).await, Err(live::LiveError::NotFound(_))));
    until_told(&mut changes, id, RecordingState::Deleted).await;

    // Stopped under way, then put back: it records what's left.
    s.at(70).await;
    s.until_state(back.id, RecordingState::Recording).await;
    s.recordings.remove_recording(&sam(), back.id).await.unwrap();
    s.until_state(back.id, RecordingState::Canceled).await;
    s.until_stopped().await;
    let again = s.recordings.restore_recording(&sam(), back.id).await.unwrap().expect("put back");
    s.at(71).await;
    s.until_state(again.id, RecordingState::Recording).await;

    // Stopped again, once its program has ended it stays stopped.
    s.recordings.remove_recording(&sam(), again.id).await.unwrap();
    s.until_state(again.id, RecordingState::Canceled).await;
    s.at(121).await;
    // Its stop finished first: until then, that's what's said.
    s.until_stopped().await;
    assert!(not_skipped(s.recordings.restore_recording(&sam(), again.id).await));
}

#[tokio::test]
async fn settings_say_whether_the_recordings_folder_was_set() {
    let s = setup().await;
    let default = s.dir.path().join("recordings").to_string_lossy().into_owned();
    let settings = s.live.settings().await.unwrap();
    assert_eq!((settings.recordings_folder.as_str(), settings.recordings_folder_set), (default.as_str(), false));

    let set = s.dir.path().join("elsewhere").to_string_lossy().into_owned();
    let change = live::SettingsChange { recordings_folder: Some(set.clone()), ..live::SettingsChange::default() };
    let changed = s.live.set_settings(change).await.unwrap();
    assert_eq!((changed.recordings_folder.as_str(), changed.recordings_folder_set), (set.as_str(), true));
    let read = s.live.settings().await.unwrap();
    assert_eq!((read.recordings_folder.as_str(), read.recordings_folder_set), (set.as_str(), true));

    // Another setting changed leaves it set; emptied, it's the default.
    let change = live::SettingsChange { days_ahead: Some(3), ..live::SettingsChange::default() };
    assert!(s.live.set_settings(change).await.unwrap().recordings_folder_set);
    let change = live::SettingsChange { recordings_folder: Some(String::new()), ..live::SettingsChange::default() };
    let emptied = s.live.set_settings(change).await.unwrap();
    assert_eq!((emptied.recordings_folder.as_str(), emptied.recordings_folder_set), (default.as_str(), false));
    assert!(!s.live.settings().await.unwrap().recordings_folder_set);
}

/// Whether `result` is the refusal of a rule the profile has already.
fn exists<T: std::fmt::Debug>(result: Result<T, live::LiveError>) -> bool {
    matches!(result, Err(live::LiveError::Invalid { why: RULE_EXISTS, .. }))
}

#[tokio::test]
async fn a_recording_deleted_while_it_is_imported_stays_deleted() {
    deleted_while_imported(false).await;
}

#[tokio::test]
async fn a_recording_deleted_while_it_is_imported_leaves_no_work_the_import_made() {
    deleted_while_imported(true).await;
}

/// A recording deleted as the import writes it recorded; its work gone
/// before then where `work_gone`, so the import makes it again.
async fn deleted_while_imported(work_gone: bool) {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.guide(&[P("news.uk", 10, 30, "Evening News", "<category>News</category>")]).await;
    let news = s.channel("News").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    let works = || async { sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM works").fetch_one(s.db.read()).await };
    if work_gone {
        // Each work without children, as a show's refresh might prune them.
        while works().await.unwrap() > 0 {
            let mut tx = s.db.write().await.unwrap();
            sqlx::query(
                "DELETE FROM works WHERE NOT EXISTS (SELECT 1 FROM works c WHERE c.parent_id = works.id)
                   AND NOT EXISTS (SELECT 1 FROM works c WHERE c.root_id = works.id AND c.id != works.id)",
            )
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
    }
    s.at(10).await;
    s.until_written(id, 0).await;

    // Its airing ends, and the import moves its file into the library's
    // folder, then waits to write it recorded with its copy: the delete
    // comes then.
    let held = s.recordings.hold_final_writes().await;
    s.at(40).await;
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    for _ in 0..300 {
        if !walk(&library).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(walk(&library).len(), 1, "its file moved");
    assert_eq!(s.state_of(id).await, RecordingState::Recording);
    let mut changes = s.recordings.changes();
    s.recordings.remove_recording(&sam(), id).await.unwrap();
    assert_eq!(s.state_of(id).await, RecordingState::Canceled, "written at once");
    drop(held);

    // The import's write finds it canceled: nothing of it stays.
    until_told(&mut changes, id, RecordingState::Canceled).await;
    s.until_stopped().await;
    assert_eq!(s.state_of(id).await, RecordingState::Canceled);
    let copies: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM copies").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(copies, 0, "no copy of it");
    let left: Vec<_> = walk(&library);
    assert!(left.is_empty(), "its file went: {left:?}");
    assert!(std::fs::read_dir(&library).map_or(true, |mut d| d.next().is_none()), "and its show's folders");
    let wants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM wants WHERE rule_id = ?1")
        .bind(rule.id)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(wants, 0, "its want dropped");
    if work_gone {
        assert_eq!(works().await.unwrap(), 0, "nor the work the import made for it");
    }
    // And its rule doesn't record it again.
    s.recordings.schedule().await.unwrap();
    assert!(s.schedule(&sam()).await.is_empty());
}

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[tokio::test]
async fn a_recording_follows_its_work_when_the_catalog_merges_or_prunes_it() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[
        P("one.uk", 10, 20, "Film Night", "<category>Movie</category><date>1995</date>"),
        P("one.uk", 60, 60, "Unknown Show", "<sub-title>Pilot</sub-title>"),
    ])
    .await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 10, s.movies)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    s.record_through(id).await;
    let made = s.recordings.recording(&sam(), id).await.unwrap().work.unwrap();

    // The movie a scan found, with TMDB's id; matching the recording's
    // work to the same id merges it there.
    let location: Uuid = sqlx::query_scalar("SELECT id FROM locations WHERE library_id = ?1")
        .bind(s.movies)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let guess = Guess {
        kind: "movie",
        title: "A Night of Film".into(),
        year: Some(1996),
        ids: vec![("tmdb", "949".into())],
        edition: None,
        episode: None,
    };
    let facts = FileFacts {
        path: "A Night of Film (1996)/A Night of Film (1996).mkv".into(),
        size: 1,
        modified: None,
        version: None,
        fingerprint: None,
    };
    s.catalog.add_copy(location, vec![NewPart { file: facts, position: 1 }], &guess).await.unwrap();
    let scanned: Uuid = sqlx::query_scalar("SELECT work_id FROM work_ids WHERE provider = 'tmdb' AND value = '949'")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let waiting = s.catalog.unmatched_works(s.movies, "movie", i64::MAX, None, 100).await.unwrap();
    let unmatched = waiting.into_iter().find(|w| w.id == made).expect("the recording's work waits for a match");
    let found = catalog::Metadata {
        ids: vec![("tmdb".into(), "949".into())],
        title: "Film Night".into(),
        year: Some(1995),
        ..catalog::Metadata::default()
    };
    let written = s.catalog.write_match(&unmatched, "tmdb", &found).await.unwrap();
    assert_eq!(written, catalog::Written::Merged { into: scanned });
    assert_eq!(s.recordings.recording(&sam(), id).await.unwrap().work, Some(scanned), "followed the merge");

    // A work pruned, with nothing left of it to follow: none.
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, 60, s.shows)).await.unwrap();
    let pilot = s.schedule(&sam()).await.into_iter().find(|r| r.title == "Unknown Show").unwrap();
    let work = pilot.work.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(work).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM works WHERE id = ?1").bind(work).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.recordings.recording(&sam(), pilot.id).await.unwrap().work, None, "cleared");
}

#[tokio::test]
async fn a_rule_whose_library_went_says_so_until_it_is_given_another() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 60, 60, "Doctor Who", EPISODE)]).await;
    let one = s.channel("One").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 60, s.shows)).await.unwrap();
    assert_eq!(rule.reason, None);
    assert_eq!(s.schedule(&sam()).await.len(), 1);

    assert!(s.catalog.remove_library(s.shows, &|_, _| catalog::Named::default()).await.unwrap());
    s.recordings.schedule().await.unwrap();
    let rules = s.recordings.rules(&sam()).await.unwrap();
    assert_eq!(rules[0].reason, Some(RuleReason::LibraryGone), "says why it records nothing");
    assert!(s.schedule(&sam()).await.is_empty(), "and records nothing");

    // Given another library, it records again.
    let local = sources_local::this_computer(s.live.connections()).await.unwrap();
    let root = s.dir.path().join("Shows 2");
    std::fs::create_dir_all(&root).unwrap();
    let other = s
        .catalog
        .add_library(NewLibrary {
            name: "Shows 2".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "GB".into(),
            locations: vec![NewLocation { connection: local, root: root.to_string_lossy().into_owned() }],
        })
        .await
        .unwrap();
    let change = RuleChange { library: Some(other.library.id), ..RuleChange::default() };
    let changed = s.recordings.change_rule(&sam(), rule.id, change).await.unwrap();
    assert_eq!(changed.reason, None);
    assert_eq!(s.schedule(&sam()).await.len(), 1);
}

#[tokio::test]
async fn a_one_offs_rule_whose_library_went_still_says_which_kind_it_records_into() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[
        P("one.uk", 60, 60, "Doctor Who", EPISODE),
        P("one.uk", 120, 60, "Film Night", "<category>Movie</category><date>1995</date>"),
    ])
    .await;
    let one = s.channel("One").await;
    for (start, library, movie) in [(60, s.shows, false), (120, s.movies, true)] {
        let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, start, library)).await.unwrap();
        assert_eq!(rule.movie, movie);
    }
    for library in [s.shows, s.movies] {
        assert!(s.catalog.remove_library(library, &|_, _| catalog::Named::default()).await.unwrap());
    }
    let rules = s.recordings.rules(&sam()).await.unwrap();
    let said: Vec<_> = rules.iter().map(|r| (r.title.as_str(), r.movie, r.reason)).collect();
    let gone = Some(RuleReason::LibraryGone);
    assert_eq!(said, [("Doctor Who", false, gone), ("Film Night", true, gone)]);
}

#[tokio::test]
async fn a_profile_has_one_rule_a_program_or_series() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("one.uk", 60, 60, "Doctor Who", EPISODE),
        P("two.uk", 300, 60, "Doctor Who", EPISODE),
        P("one.uk", 120, 60, "Film Night", "<category>Movie</category><date>1995</date>"),
        P("two.uk", 400, 60, "Film Night", "<category>Movie</category><date>1995</date>"),
    ])
    .await;
    let (one, two) = (s.channel("One").await, s.channel("Two").await);

    // A series once on any channel; on one channel it's another rule.
    let any = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 60, s.shows)).await.unwrap();
    assert!(exists(s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, two, 300, s.shows)).await));
    let mut only = Setup::rule(RuleKind::Series, one, 60, s.shows);
    only.only_this_channel = true;
    let only = s.recordings.add_rule(&sam(), only).await.unwrap();
    // Changed onto the other, it's refused, and stays as it was.
    let change = RuleChange { only_this_channel: Some(false), ..RuleChange::default() };
    assert!(exists(s.recordings.change_rule(&sam(), only.id, change).await));
    assert_eq!(s.recordings.rule(&sam(), only.id).await.unwrap().channel, Some(one));
    // New episodes only are another rule; another profile has its own.
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::New, one, 60, s.shows)).await.unwrap();
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::Series, one, 60, s.shows)).await.unwrap();

    // A program or movie once, from any of its airings, whatever its kind.
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 120, s.movies)).await.unwrap();
    assert!(exists(s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, two, 400, s.movies)).await));
    assert!(exists(s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, 120, s.movies)).await));
    assert_eq!(s.recordings.rules(&sam()).await.unwrap().len(), 4);

    // Removed, it can be made again.
    s.recordings.remove_rule(&sam(), any.id).await.unwrap();
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, two, 300, s.shows)).await.unwrap();

    // Made again in place of another: refused, the other stays; made, the
    // other is gone. Only the profile's own is replaced.
    let film = s.recordings.rules(&sam()).await.unwrap().into_iter().find(|r| r.kind == RuleKind::Movie).unwrap();
    let mut bad = Setup::rule(RuleKind::Movie, two, 400, s.movies);
    bad.padding_before = Some(1_000_000);
    assert!(s.recordings.add_rule_replacing(&sam(), bad, &[film.id]).await.is_err());
    let off_guide = Setup::rule(RuleKind::Movie, two, 999, s.movies);
    assert!(s.recordings.add_rule_replacing(&sam(), off_guide, &[film.id]).await.is_err());
    assert!(s.recordings.rule(&sam(), film.id).await.is_ok(), "refused, it stays");
    let kims = s.recordings.rules(&kim()).await.unwrap()[0].id;
    let again = Setup::rule(RuleKind::Movie, two, 400, s.movies);
    let made = s.recordings.add_rule_replacing(&sam(), again, &[film.id, kims]).await.unwrap();
    assert!(matches!(s.recordings.rule(&sam(), film.id).await, Err(live::LiveError::NotFound(_))));
    assert!(s.recordings.rule(&kim(), kims).await.is_ok(), "not Sam's to replace");
    assert_eq!(s.recordings.rule(&sam(), made.id).await.unwrap().kind, RuleKind::Movie);
}

/// Whether a stop was refused because its recording has ended.
fn ended<T>(r: &Result<T, live::LiveError>) -> bool {
    matches!(r, Err(live::LiveError::Invalid { field: "id", why: RECORDING_ENDED }))
}

/// Waits until the import, held before its last write, has moved a file
/// under `library`.
async fn until_moved(library: &std::path::Path) {
    until("its file moved", || !walk(library).is_empty()).await;
}

#[tokio::test]
async fn a_recording_that_ended_before_its_stop_stays_whole() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 10, 30, "Doctor Who", EPISODE)]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    s.at(10).await;
    s.until_written(id, 0).await;

    // Its airing ends, and what's left is to write it recorded: it's still
    // listed as recording when the stop comes.
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    let held = s.recordings.hold_final_writes().await;
    s.at(40).await;
    until_moved(&library).await;
    assert_eq!(s.state_of(id).await, RecordingState::Recording);
    assert!(ended(&s.recordings.stop_recording(&sam(), id).await));
    drop(held);
    s.until_state(id, RecordingState::Recorded).await;
    s.until_stopped().await;

    // Nor does a stop that comes once it's recorded delete it.
    assert!(ended(&s.recordings.stop_recording(&sam(), id).await));
    let kept = s.recordings.recording(&sam(), id).await.unwrap();
    assert_eq!(kept.state, RecordingState::Recorded);
    assert!(kept.copy.is_some(), "its copy stays");
    assert_eq!(walk(&library).len(), 1, "and its file");

    // Deleted on purpose, it goes.
    s.recordings.remove_recording(&sam(), id).await.unwrap();
    assert_eq!(s.state_of(id).await, RecordingState::Deleted);
    assert!(walk(&library).is_empty());
}

#[tokio::test]
async fn a_recording_that_ended_before_its_airing_did_isnt_stopped() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 10, 60, "Doctor Who", &format!("{EPISODE}<new/>"))]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::New, one, 10, s.shows)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    let kims = s.schedule(&kim()).await[0].id;
    s.at(10).await;
    s.until_written(id, 0).await;

    // Its feed fails and its channel goes, so it ends with what it has, half
    // an hour before its airing does.
    let held = s.recordings.hold_final_writes().await;
    s.execute("DELETE FROM live_channels").await;
    s.feed_fails("aOne").await;
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    for minute in 12..40 {
        s.at(minute).await;
        if !walk(&library).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    until_moved(&library).await;
    assert_eq!(s.state_of(id).await, RecordingState::Recording);
    assert!(ended(&s.recordings.stop_recording(&sam(), id).await));
    // Nor is one that shares it, still scheduled till it's recorded with it.
    assert_eq!(s.state_of(kims).await, RecordingState::Scheduled);
    assert!(ended(&s.recordings.stop_recording(&kim(), kims).await));
    drop(held);
    s.until_state(id, RecordingState::Recorded).await;
    s.until_state(kims, RecordingState::Recorded).await;
    assert_eq!(walk(&library).len(), 1, "what it has is kept");
}

#[tokio::test]
async fn a_stop_before_the_end_stops_and_again_changes_nothing() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 10, 30, "Doctor Who", EPISODE), P("one.uk", 60, 30, "Film Night", "")]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, 60, s.shows)).await.unwrap();
    let ids: Vec<Uuid> = s.schedule(&sam()).await.iter().map(|r| r.id).collect();
    let [now, later] = ids[..] else { panic!("{ids:?}") };

    // One still to come is skipped.
    s.recordings.stop_recording(&sam(), later).await.unwrap();
    assert_eq!(s.state_of(later).await, RecordingState::Canceled);

    // One under way stops, and what it wrote goes; stopped by another device
    // too, it can still be put back.
    s.at(10).await;
    s.until_written(now, 0).await;
    assert!(s.recordings.stop_recording(&sam(), now).await.unwrap().is_none(), "a series' rule stays");
    s.until_stopped().await;
    assert_eq!(s.state_of(now).await, RecordingState::Canceled);
    assert_eq!(s.written(now), 0);
    s.recordings.stop_recording(&sam(), now).await.unwrap();
    assert!(s.recordings.restore_recording(&sam(), now).await.unwrap().is_some());

    // One missed has nothing to stop.
    let missed = s.schedule(&sam()).await[0].id;
    s.execute("UPDATE live_recordings SET state = 'missed' WHERE state = 'scheduled'").await;
    assert!(ended(&s.recordings.stop_recording(&sam(), missed).await));
}

#[tokio::test]
async fn a_one_offs_rule_goes_with_its_stop_or_not_at_all() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("one.uk", 10, 30, "Doctor Who", EPISODE),
        P("two.uk", 10, 90, "News", ""),
        P("one.uk", 100, 90, "Film Night", "<category>Movie</category>"),
    ])
    .await;
    let (one, two) = (s.channel("One").await, s.channel("Two").await);
    let who = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, one, 10, s.shows)).await.unwrap().id;
    let news = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, two, 10, s.shows)).await.unwrap().id;
    let film = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 100, s.movies)).await.unwrap().id;
    let schedule = s.schedule(&sam()).await;
    let of = |rule: Uuid| schedule.iter().find(|r| r.rule == Some(rule)).unwrap().id;
    let (who_airs, news_airs, film_airs) = (of(who), of(news), of(film));
    let kept = async |rule: Uuid| s.recordings.rule(&sam(), rule).await.is_ok();

    // Its rule can't go: nor does the recording, to come or under way.
    s.at(10).await;
    s.until_written(who_airs, 0).await;
    s.until_written(news_airs, 0).await;
    s.execute("CREATE TRIGGER kept BEFORE DELETE ON live_rules BEGIN SELECT RAISE(ABORT, 'kept'); END").await;
    assert!(s.recordings.stop_recording(&sam(), news_airs).await.is_err());
    assert!(s.recordings.stop_recording(&sam(), film_airs).await.is_err());
    assert_eq!(s.state_of(news_airs).await, RecordingState::Recording);
    assert_eq!(s.state_of(film_airs).await, RecordingState::Scheduled);
    s.execute("DROP TRIGGER kept").await;

    // Under way, both go at once, and what else is recorded stays. Sent
    // again, it changes nothing. What went is answered, once.
    for went in [Some(news), None] {
        let rule = s.recordings.stop_recording(&sam(), news_airs).await.unwrap();
        assert_eq!(rule.map(|rule| rule.id), went);
        assert_eq!(s.state_of(news_airs).await, RecordingState::Canceled);
        assert!(!kept(news).await);
    }
    assert!(kept(who).await && kept(film).await);

    // A movie's still to come, the same; and made again, it's scheduled.
    for went in [Some(film), None] {
        let rule = s.recordings.stop_recording(&sam(), film_airs).await.unwrap();
        assert_eq!(rule.map(|rule| (rule.id, rule.library)), went.map(|film| (film, s.movies)));
        assert!(!kept(film).await);
        assert!(!s.schedule(&sam()).await.iter().any(|r| r.title == "Film Night"));
    }
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 100, s.movies)).await.unwrap();
    assert!(s.schedule(&sam()).await.iter().any(|r| r.title == "Film Night" && r.state == RecordingState::Scheduled));

    // One that ends as its stop comes is kept whole, with its rule.
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    let held = s.recordings.hold_final_writes().await;
    s.at(41).await;
    until_moved(&library).await;
    assert!(ended(&s.recordings.stop_recording(&sam(), who_airs).await));
    drop(held);
    s.until_state(who_airs, RecordingState::Recorded).await;
    assert!(kept(who).await);
    assert_eq!(s.recordings.recording(&sam(), who_airs).await.unwrap().rule, Some(who));
}

#[tokio::test]
async fn a_shared_recording_deleted_while_it_is_imported_is_kept_for_those_sharing_it() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 10, 30, "Doctor Who", &format!("{EPISODE}<new/>"))]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::New, one, 10, s.shows)).await.unwrap();
    let sams = s.schedule(&sam()).await[0].id;
    let kims = s.schedule(&kim()).await[0].id;
    let shares: Option<Uuid> = sqlx::query_scalar("SELECT shares FROM live_recordings WHERE id = ?1")
        .bind(kims)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(shares, Some(sams), "Kim's shares Sam's");
    s.at(10).await;
    s.until_written(sams, 0).await;

    let held = s.recordings.hold_final_writes().await;
    s.at(40).await;
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    for _ in 0..300 {
        if !walk(&library).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.recordings.remove_recording(&sam(), sams).await.unwrap();
    drop(held);

    s.until_state(kims, RecordingState::Recorded).await;
    s.until_stopped().await;
    assert_eq!(s.state_of(sams).await, RecordingState::Canceled, "Sam's stays deleted");
    let kept = s.recordings.recording(&kim(), kims).await.unwrap();
    assert!(kept.copy.is_some(), "Kim's has the copy");
    assert_eq!(walk(&library).len(), 1, "and the file");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recordings_sharing_a_copy_deleted_at_once_take_the_copy_and_its_file() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 2).await;
    s.guide(&[P("one.uk", 10, 30, "Doctor Who", &format!("{EPISODE}<new/>"))]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, one, 10, s.shows)).await.unwrap();
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::New, one, 10, s.shows)).await.unwrap();
    let sams = s.schedule(&sam()).await[0].id;
    let kims = s.schedule(&kim()).await[0].id;
    s.record_through(sams).await;
    s.until_state(kims, RecordingState::Recorded).await;
    let library = s.dir.path().join("recordings").join(s.shows.to_string());
    assert_eq!(walk(&library).len(), 1, "one file for both");

    let (sam, kim) = (sam(), kim());
    let (a, b) = tokio::join!(s.recordings.remove_recording(&sam, sams), s.recordings.remove_recording(&kim, kims));
    a.unwrap();
    b.unwrap();
    let copies: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM copies").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(copies, 0, "the copy went with the last of them");
    assert!(walk(&library).is_empty(), "and its file");
}

#[tokio::test]
async fn the_rule_a_new_one_would_be_refused_for_is_found_from_any_airing() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("one.uk", 120, 60, "Film Night", "<category>Movie</category><date>1995</date>"),
        P("two.uk", 400, 60, "Film Night", "<category>Movie</category><date>1995</date>"),
        P("one.uk", 60, 60, "Doctor Who", EPISODE),
    ])
    .await;
    let (one, two) = (s.channel("One").await, s.channel("Two").await);
    let movie = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 120, s.movies)).await.unwrap();
    let like = |kind, at, only| s.recordings.rule_like(sam().profile, kind, at, only);
    assert_eq!(like(RuleKind::Program, (two, T0 + 400 * MINUTE), false).await.unwrap(), Some(movie.id));
    assert_eq!(
        s.recordings.rule_like(kim().profile, RuleKind::Movie, (one, T0 + 120 * MINUTE), false).await.unwrap(),
        None
    );
    let mut only = Setup::rule(RuleKind::Series, one, 60, s.shows);
    only.only_this_channel = true;
    let series = s.recordings.add_rule(&sam(), only).await.unwrap();
    assert_eq!(like(RuleKind::Series, (one, T0 + 60 * MINUTE), true).await.unwrap(), Some(series.id));
    assert_eq!(like(RuleKind::Series, (one, T0 + 60 * MINUTE), false).await.unwrap(), None);
    assert_eq!(like(RuleKind::Series, (one, T0 + 61 * MINUTE), true).await.unwrap(), None, "no such airing");
}

#[tokio::test]
async fn the_program_on_air_is_held_a_while_and_read_again_when_a_guide_is() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.guide(&[P("news.uk", 0, 30, "Morning", ""), P("news.uk", 30, 30, "Midday", "")]).await;
    let news = s.channel("News").await;
    let on = || async { s.tuning.now_on(news).await.map(|n| n.title) };
    assert_eq!(on().await.as_deref(), Some("Morning"));

    // Held: what changes beneath it isn't read again while it's on...
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE live_programs SET title = 'Changed' WHERE title IN ('Morning', 'Midday')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.clock.advance(Duration::from_secs(30));
    assert_eq!(on().await.as_deref(), Some("Morning"), "held");
    // ...but it's read again within a minute.
    s.clock.advance(Duration::from_secs(31));
    assert_eq!(on().await.as_deref(), Some("Changed"));

    // A guide read is seen at once, and the next program once it starts.
    s.guide(&[P("news.uk", 0, 30, "Morning", ""), P("news.uk", 30, 30, "Lunch", "")]).await;
    assert_eq!(on().await.as_deref(), Some("Morning"));
    s.clock.advance(Duration::from_secs(29 * 60));
    assert_eq!(on().await.as_deref(), Some("Lunch"));

    // Past the guide, nothing is on.
    s.clock.advance(Duration::from_secs(30 * 60));
    assert_eq!(on().await, None);
}

#[tokio::test]
async fn a_recordings_feed_that_stops_playing_leaves_later_airings_and_other_providers_scheduled() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    s.provider("b", &[("Films", "films.uk")], 1).await;
    let episode = |n: u8| format!("<episode-num system=\"xmltv_ns\">0.{n}.</episode-num>");
    s.guide(&[
        P("news.uk", 10, 30, "Show", &episode(0)),
        P("news.uk", 120, 30, "Show", &episode(1)),
        P("films.uk", 20, 30, "Film", ""),
    ])
    .await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, news, 10, s.shows)).await.unwrap();
    s.at(10).await;
    let start_of = |r: &RecordingView| (r.program_start - T0) / MINUTE;
    let id = s.schedule(&sam()).await.iter().find(|r| start_of(r) == 10).unwrap().id;
    s.until_written(id, 0).await;

    // Its one connection's feed stops playing: tried again, it isn't
    // there, so the channel is offline.
    s.feed_fails("aNews").await;
    s.until_tried_again("aNews", 11).await;
    s.until_offline(news).await;

    // A recording on another provider meanwhile isn't kept from it, and
    // the next episode, hours on, is still to be recorded: its feed is
    // tried again then.
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::Program, films, 20, s.shows)).await.unwrap();
    let all = s.schedule(&owner()).await;
    let film = all.iter().find(|r| r.title == "Film").unwrap();
    assert_eq!((film.state, film.reason.as_deref()), (RecordingState::Scheduled, None));
    let next = all.iter().find(|r| start_of(r) == 120).unwrap();
    assert_eq!((next.state, next.reason.as_deref()), (RecordingState::Scheduled, None));
    s.recordings.pause_all().await;
}

/// A rule saved is made, though the schedule can't be worked out just
/// after: what it records comes at the next round.
#[tokio::test]
async fn a_rule_is_made_though_the_schedule_fails_after_it() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("news.uk", 10, 30, "Big Match", "<sub-title>Final</sub-title>"),
        P("two.uk", 300, 30, "Small Match", "<sub-title>Final</sub-title>"),
    ])
    .await;
    let (news, two) = (s.channel("News").await, s.channel("Two").await);
    s.execute(
        "CREATE TRIGGER refuse_recording BEFORE INSERT ON live_recordings BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    let made = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    let brought = s.recordings.add_new_rule(&sam(), Setup::rule(RuleKind::Program, two, 300, s.shows)).await.unwrap();
    let brought = brought.save().await.unwrap();
    // Tried at the next tick, then again soon after, not in 5 minutes.
    assert!(s.recordings.tick().await.is_err(), "refused still");
    s.execute("DROP TRIGGER refuse_recording").await;
    s.recordings.tick().await.unwrap();
    assert!(s.schedule(&sam()).await.is_empty(), "not at every tick");
    s.clock.advance(Duration::from_secs(10));
    s.recordings.tick().await.unwrap();
    let mut rules: Vec<_> = s.schedule(&sam()).await.into_iter().filter_map(|r| r.rule).collect();
    rules.sort();
    let mut expected = vec![made.id, brought];
    expected.sort();
    assert_eq!(rules, expected);
}

/// So is a change saved to one, a rule removed, and a recording skipped.
#[tokio::test]
async fn whats_saved_is_done_though_the_schedule_fails_after_it() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("news.uk", 100, 30, "Big Match", "<sub-title>Final</sub-title>"),
        P("two.uk", 300, 30, "Small Match", "<sub-title>Final</sub-title>"),
        P("two.uk", 500, 30, "Late Match", "<sub-title>Final</sub-title>"),
    ])
    .await;
    let (news, two) = (s.channel("News").await, s.channel("Two").await);
    let big = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 100, s.shows)).await.unwrap();
    let small = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, two, 300, s.shows)).await.unwrap();
    let skipped = s.schedule(&sam()).await.into_iter().find(|r| r.rule == Some(big.id)).unwrap().id;
    // One more to schedule, which can't be: every plan fails.
    s.execute(
        "CREATE TRIGGER refuse_recording BEFORE INSERT ON live_recordings BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    let late = s.recordings.add_new_rule(&sam(), Setup::rule(RuleKind::Program, two, 500, s.shows)).await.unwrap();
    late.save().await.unwrap();
    assert!(s.recordings.schedule().await.is_err());

    let change = RuleChange { priority: Some(Priority::High), ..RuleChange::default() };
    assert_eq!(s.recordings.change_rule(&sam(), small.id, change).await.unwrap().priority, Priority::High);
    s.recordings.remove_rule(&sam(), small.id).await.unwrap();
    s.recordings.remove_recording(&sam(), skipped).await.unwrap();
    // Asked again, it would be deleted for good.
    s.execute("DROP TRIGGER refuse_recording").await;
    assert!(s.recordings.restore_recording(&sam(), skipped).await.unwrap().is_some(), "a skip can be undone");
}

/// `change`, with nothing that can be read from when it's written on.
async fn unreadable_once_saved<T>(s: &Setup, change: impl Future<Output = T>) -> T {
    let held = s.db.write().await.unwrap();
    let mut change = std::pin::pin!(change);
    until_it_writes(&s.db, change.as_mut()).await;
    s.db.read().close().await;
    drop(held);
    change.await
}

/// What's saved is done, though nothing can be read after it either.
#[tokio::test]
async fn whats_saved_is_done_though_it_cant_be_read_after() {
    // Each on a server of its own: once its reads fail, they stay so.
    let start = async || {
        let s = setup().await;
        s.provider("a", &[("News", "news.uk")], 2).await;
        s.guide(&[P("news.uk", 10, 90, "Big Match", EPISODE), P("news.uk", 200, 30, "Small Match", "")]).await;
        let news = s.channel("News").await;
        let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, news, 10, s.shows)).await.unwrap();
        let airs = s.schedule(&sam()).await[0].id;
        (s, news, rule.id, airs)
    };
    let state = async |s: &Setup, id: Uuid| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query_scalar::<_, String>("SELECT state FROM live_recordings WHERE id = ?1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap()
    };

    // Skipped before it starts.
    let (s, _, _, airs) = start().await;
    let mut changes = s.recordings.changes();
    unreadable_once_saved(&s, s.recordings.stop_recording(&sam(), airs)).await.unwrap();
    assert_eq!(state(&s, airs).await, "canceled");
    // The schedule's lists are told.
    until_told(&mut changes, airs, RecordingState::Canceled).await;

    // Stopped under way, and paused by a server that stopped: its file goes.
    for paused in [false, true] {
        let (s, _, _, airs) = start().await;
        s.at(10).await;
        s.until_written(airs, 0).await;
        if paused {
            s.recordings.pause_all().await;
        }
        let mut changes = s.recordings.changes();
        unreadable_once_saved(&s, s.recordings.stop_recording(&sam(), airs)).await.unwrap();
        assert_eq!(state(&s, airs).await, "canceled");
        until("its task has let go", || s.recordings.under_way() == 0).await;
        assert_eq!(s.written(airs), 0, "what it wrote goes");
        until_told(&mut changes, airs, RecordingState::Canceled).await;
    }

    // A rule changed, and one made.
    let (s, _, rule, _) = start().await;
    let change = RuleChange { priority: Some(Priority::High), ..RuleChange::default() };
    let changed = unreadable_once_saved(&s, s.recordings.change_rule(&sam(), rule, change)).await.unwrap();
    assert_eq!((changed.id, changed.priority), (rule, Priority::High));
    let (s, news, ..) = start().await;
    let new = Setup::rule(RuleKind::Program, news, 200, s.shows);
    let made = unreadable_once_saved(&s, s.recordings.add_rule(&sam(), new)).await.unwrap();
    assert_eq!((made.title.as_str(), made.kind), ("Small Match", RuleKind::Program));
}

/// A change says only what it changes, and the rest stays as another left it
/// just before.
#[tokio::test]
async fn a_change_to_a_rule_keeps_what_another_changed_meanwhile() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 2).await;
    s.guide(&[P("news.uk", 100, 30, "Big Match", EPISODE)]).await;
    let news = s.channel("News").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Series, news, 100, s.shows)).await.unwrap().id;
    // `change`, written just after another's `sql` is.
    let after = async |sql: &'static str, change: RuleChange| {
        let mut other = s.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *other).await.unwrap();
        let asker = sam();
        let mut changing = std::pin::pin!(s.recordings.change_rule(&asker, rule, change));
        until_it_writes(&s.db, changing.as_mut()).await;
        other.commit().await.unwrap();
        changing.await
    };
    let high = RuleChange { priority: Some(Priority::High), ..RuleChange::default() };
    let changed = after("UPDATE live_rules SET keep = 'latest', keep_count = 5, padding_after = 60000", high).await;
    let changed = changed.unwrap();
    assert_eq!((changed.keep, changed.keep_latest), (Keep::Latest, Some(5)));
    assert_eq!((changed.priority, changed.padding_after), (Priority::High, 60));

    // Another kept them all since: the latest three is a choice of its own,
    // made whole or not at all.
    let whole = RuleChange { keep: Some(Keep::Latest), keep_latest: Some(3), ..RuleChange::default() };
    let changed = after("UPDATE live_rules SET keep = 'all', keep_count = NULL", whole).await.unwrap();
    assert_eq!((changed.keep, changed.keep_latest), (Keep::Latest, Some(3)));
    let half = RuleChange { keep: Some(Keep::Latest), ..RuleChange::default() };
    let refused = after("UPDATE live_rules SET keep = 'all', keep_count = NULL", half).await;
    assert!(matches!(refused, Err(live::LiveError::Invalid { field: "keep_latest", .. })), "{refused:?}");
}

#[tokio::test]
async fn a_spent_one_program_rule_takes_up_a_repeat() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Two", "two.uk")], 2).await;
    s.guide(&[
        P("news.uk", 10, 30, "Big Match", "<sub-title>Final</sub-title>"),
        P("two.uk", 300, 30, "Big Match", "<sub-title>Final</sub-title>"),
        P("news.uk", 400, 30, "Big Match", "<sub-title>Final</sub-title>"),
    ])
    .await;
    let (news, two) = (s.channel("News").await, s.channel("Two").await);
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    // One recording for the program, whatever its airings.
    let first = s.schedule(&sam()).await;
    assert_eq!(first.len(), 1);
    // A rule while it's still to record is refused.
    let again = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, two, 300, s.shows)).await;
    assert!(matches!(again, Err(live::LiveError::Invalid { why: RULE_EXISTS, .. })), "{again:?}");
    s.record_through(first[0].id).await;
    assert!(s.schedule(&sam()).await.iter().all(|r| r.state != RecordingState::Scheduled), "spent");
    assert!(s.recordings.spent(rule.id).await.unwrap());

    // A rule brought from elsewhere doesn't take it up.
    let brought = s.recordings.add_new_rule(&sam(), Setup::rule(RuleKind::Program, two, 300, s.shows)).await;
    let brought = brought.map(|rule| rule.id());
    assert!(matches!(brought, Err(live::LiveError::Invalid { why: RULE_EXISTS, .. })), "{brought:?}");
    // Asked for again from the repeat, the spent rule takes it up, as
    // it's asked for.
    let mut repeat = Setup::rule(RuleKind::Program, two, 300, s.shows);
    repeat.priority = Some(Priority::High);
    let picked = s.recordings.add_rule(&sam(), repeat).await.unwrap();
    assert_eq!((picked.id, picked.priority), (rule.id, Priority::High));
    assert!(!s.recordings.spent(rule.id).await.unwrap());
    let to_come: Vec<_> =
        s.schedule(&sam()).await.into_iter().filter(|r| r.state == RecordingState::Scheduled).collect();
    assert_eq!(to_come.len(), 1, "one recording again, of the airing asked for");
    assert_eq!((to_come[0].channel, to_come[0].program_start), (two, T0 + 300 * MINUTE));
    // Recorded, it stays spent: the later airing isn't recorded as well.
    s.record_through(to_come[0].id).await;
    s.at(301 + 30).await;
    assert!(s.schedule(&sam()).await.iter().all(|r| r.state != RecordingState::Scheduled));
    // Another profile's rule is its own.
    s.recordings.add_rule(&kim(), Setup::rule(RuleKind::Program, news, 400, s.shows)).await.unwrap();
    s.recordings.pause_all().await;
}

#[tokio::test]
async fn a_spent_movie_rule_is_not_taken_up() {
    let s = setup().await;
    s.provider("a", &[("One", "one.uk")], 1).await;
    let film = "<category>Movie</category><date>1995</date>";
    s.guide(&[P("one.uk", 10, 30, "Film Night", film), P("one.uk", 300, 30, "Film Night", film)]).await;
    let one = s.channel("One").await;
    s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 10, s.movies)).await.unwrap();
    let id = s.schedule(&sam()).await[0].id;
    s.record_through(id).await;
    // The library has it: a repeat isn't recorded again, so it's refused.
    let again = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Movie, one, 300, s.movies)).await;
    assert!(matches!(again, Err(live::LiveError::Invalid { why: RULE_EXISTS, .. })), "{again:?}");
    s.recordings.pause_all().await;
}

#[tokio::test]
async fn a_profile_has_at_most_so_many_rules_but_a_spent_one_is_still_taken_up() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")], 1).await;
    let final_ = "<sub-title>Final</sub-title>";
    s.guide(&[
        P("news.uk", 10, 30, "Big Match", final_),
        P("news.uk", 300, 30, "Big Match", final_),
        P("news.uk", 400, 30, "Quiz", ""),
    ])
    .await;
    let news = s.channel("News").await;
    let rule = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 10, s.shows)).await.unwrap();
    s.record_through(s.schedule(&sam()).await[0].id).await;
    // Sam has as many as there can be.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
         INSERT INTO live_rules (id, profile_id, library_id, kind, title, rule_key, created)
         SELECT randomblob(16), ?1, ?3, 'series', 'Show ' || i, 'show ' || i, 0 FROM n",
    )
    .bind(sam().profile)
    .bind(i64::try_from(live::recordings::RULES_AT_MOST - 1).unwrap())
    .bind(s.shows)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let more = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 400, s.shows)).await;
    assert!(matches!(more, Err(live::LiveError::Invalid { why: "liveTv.invalid.tooManyRules", .. })), "{more:?}");
    // Taking one up adds none.
    let picked = s.recordings.add_rule(&sam(), Setup::rule(RuleKind::Program, news, 300, s.shows)).await.unwrap();
    assert_eq!(picked.id, rule.id);
    s.recordings.pause_all().await;
}
